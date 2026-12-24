//! UI-thread command queue: window handlers push commands and poke the control window; the
//! `App` drains them outside any handler, so no `RefCell` is ever borrowed re-entrantly.

use pecofence_core::{ContainerId, ContentId, ItemId};
use pecofence_platform::window::Window;
use pecofence_platform::{HWND, RECT, msg};
use pecofence_plugin_api::InstanceKey;
use pecofence_shell_contract::ShellCommand;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const WM_APP_COMMAND: u32 = msg::WM_APP + 1;
pub const WM_APP_FS_CHANGED: u32 = msg::WM_APP + 2;
pub const WM_APP_TRAY: u32 = msg::WM_APP + 3;
/// The wallpaper registry key changed (worker thread → UI thread).
pub const WM_APP_WALLPAPER: u32 = msg::WM_APP + 6;
/// Posted by the compositor frame clock (`FrameClock`) when a fence asked for a frame.
pub const WM_APP_FRAME: u32 = msg::WM_APP + 7;
/// Posted to a fence window (from the compositor's callback thread) when its whole-window
/// fade finished; wparam = the fade generation it belongs to.
pub const WM_APP_FADE_DONE: u32 = msg::WM_APP + 8;
/// Posted to a fence window when a tab-switch cross-fade finished; wparam = generation.
pub const WM_APP_TAB_SWAP_DONE: u32 = msg::WM_APP + 9;
/// Sent to a fence window by the desktop anchor: wparam 1 = show (fade in), 0 = hide (fade
/// out, then `ShowWindow(SW_HIDE)`). The fence manages its shadow itself; returns 1.
pub const WM_APP_SET_VISIBLE: u32 = msg::WM_APP + 10;
/// Posted to the control window after Peek's background focus handoff completes. `wparam` is
/// the dimmer HWND, so a stale completion from an earlier Peek can be ignored.
pub const WM_APP_PEEK_FOCUSED: u32 = msg::WM_APP + 11;
/// Posted by the shell (`SHChangeNotifyRegister`) when the Recycle Bin's contents or the
/// desktop namespace changed; `wparam`/`lparam` carry the notification to release.
pub const WM_APP_SHELL_CHANGED: u32 = msg::WM_APP + 12;
/// Posted by the async plugin transport. Payload stays in the generation-guarded kernel queue.
pub const WM_APP_PLUGIN_EVENT: u32 = msg::WM_APP + 13;
/// Re-enter normal Quit on the hidden control HWND after a managed upgrade or
/// after committing an open panel editor through its provider commands.
pub const WM_APP_UPDATE_QUIT: u32 = pecofence_shell_contract::WM_APP_QUIT_REQUEST;
const _: () = assert!(WM_APP_UPDATE_QUIT == msg::WM_APP + 14);
/// Fence-local wake for deferred plugin capture release; carries no input event.
pub const WM_APP_PLUGIN_CAPTURE_RELEASE: u32 = msg::WM_APP + 15;

/// What a file drop does with the dropped paths (Explorer's Move / Copy / Create shortcut, the
/// effect the drop target reported).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransferMode {
    Move,
    Copy,
    /// Create `.lnk` shortcuts to the paths at the destination; the originals stay.
    Link,
}

#[derive(Debug)]
pub enum Command {
    Fence(FenceCmd),
    Panel(PanelCmd),
    Settings(SettingsCmd),
    Desktop(DesktopCmd),
}

#[derive(Debug)]
pub enum FenceCmd {
    /// A fence window finished a move/resize; persist its geometry.
    FenceBoundsChanged {
        fence: ContainerId,
        rect: RECT,
    },
    /// A roll tween settled; persist geometry without treating it as a grid resize.
    FenceRollFinished {
        fence: ContainerId,
        rect: RECT,
    },
    ToggleRollUp(ContainerId),
    /// A hover-peeked fence was double-clicked: keep it expanded.
    CommitExpanded(ContainerId),
    LaunchItem(ItemId),
    /// Files were dropped on a program (or a shortcut to one) and handed to the shell to open
    /// with it; `opened` is false when the shell declined them or failed to start it.
    LaunchDrop {
        item: ItemId,
        name: String,
        opened: bool,
    },
    /// Move `items` into `to` (internal drag or menu).
    MoveItems {
        items: Vec<ItemId>,
        to: ContentId,
    },
    /// Internal drag dropped inside its own fence (手动 sort): place `items` before display
    /// index `index`.
    ReorderItems {
        fence: ContentId,
        items: Vec<ItemId>,
        index: usize,
    },
    /// Files dropped onto a folder item shown inside `fence` (Explorer moves them into the
    /// folder; Ctrl = copy, Alt / Ctrl+Shift = shortcut).
    DropIntoFolder {
        paths: Vec<PathBuf>,
        folder: PathBuf,
        fence: ContentId,
        mode: TransferMode,
    },
    /// Folder portal: open a subfolder inside the portal / go one level up.
    PortalEnter {
        fence: ContentId,
        path: PathBuf,
    },
    PortalUp(ContentId),
    /// A fence window is being dragged over `target`'s title (null = none): highlight it and,
    /// on a tabbed target, open the insertion gap at pointer screen `x`.
    MergeHint {
        target: HWND,
        x: i32,
    },
    /// A fence window was dropped on another fence's title at pointer screen `x`: merge it
    /// there as a tab, inserted at the slot under the pointer.
    MergeFence {
        fence: ContainerId,
        into: HWND,
        x: i32,
    },
    /// Details header divider dragged: persist the (修改日期, 类型, 大小) widths.
    SetColumnWidths {
        fence: ContentId,
        widths: [f32; 3],
    },
    /// Tab header clicked in `host`'s window.
    SwitchTab {
        host: ContainerId,
        tab: ContentId,
    },
    /// A tab header was dragged out of its window (or the menu asked): split it into its own
    /// fence near (x, y). `from_drag` = torn off by dragging; the new window follows the pointer.
    DetachTab {
        tab: ContentId,
        x: i32,
        y: i32,
        from_drag: bool,
    },
    /// Esc / right button: apply the gesture's structural inverse, preserving content edits.
    CancelDetach {
        change: Box<pecofence_core::TabDetach>,
    },
    /// Tab header dragged along the strip (or menu 左移 / 右移): place it at index `to`.
    ReorderTab {
        host: ContainerId,
        tab: ContentId,
        to: usize,
    },
    /// Internal drag dropped on the bare desktop: back to the inbox.
    MoveItemsToInbox {
        items: Vec<ItemId>,
    },
    /// Files dropped from Explorer onto a fence with the effect the drop reported (Explorer's
    /// modifier table: Ctrl copy, Alt / Ctrl+Shift shortcut, otherwise move).
    ExternalDrop {
        paths: Vec<PathBuf>,
        to: ContentId,
        mode: TransferMode,
    },
    /// A link dragged from a browser onto a fence: create an Internet Shortcut (.url) like
    /// Explorer does, and file it into `to`.
    ExternalUrlDrop {
        url: String,
        name: Option<String>,
        to: ContentId,
    },
    /// Right-click on the Details header: column visibility menu at screen coordinates.
    HeaderMenu {
        fence: ContentId,
        x: i32,
        y: i32,
    },
    /// Ctrl+C / Ctrl+X: the shell's copy / cut verb on the selection (cut items draw dimmed).
    ClipboardVerb {
        fence: ContentId,
        items: Vec<ItemId>,
        cut: bool,
    },
    /// Ctrl+V / menu 粘贴: the clipboard's files land in `fence` (its folder for a portal).
    Paste {
        fence: ContentId,
    },
    /// Ctrl+Shift+N: 新建文件夹 in `fence`.
    NewFolder {
        fence: ContentId,
    },
    /// Ctrl+wheel over the item area: step the active tab's icon size (Explorer/Fences habit).
    StepIconSize {
        fence: ContentId,
        larger: bool,
    },
    /// Alt+Enter / menu: open the shell Properties sheet for the selection.
    ItemProperties {
        fence: ContentId,
        items: Vec<ItemId>,
    },
    /// F5: re-read this fence's contents (desktop or portal folder) and its icons.
    RefreshFence(ContentId),
    /// Context menu on a fence's title/background at screen coordinates.
    FenceMenu {
        fence: ContentId,
        x: i32,
        y: i32,
    },
    /// Context menu on an item at screen coordinates.
    ItemMenu {
        fence: ContentId,
        items: Vec<ItemId>,
        x: i32,
        y: i32,
    },
    RenameFence {
        fence: ContentId,
        title: String,
    },
    /// F2 / menu on a single selected item: open the inline rename popup.
    RenameItem {
        fence: ContentId,
        item: ItemId,
    },
    /// The rename popup committed a new display name for an item (file gets renamed).
    RenameItemCommit {
        item: ItemId,
        name: String,
    },
    /// Close the open inline rename popup (the view scrolled under it): commit or cancel.
    EndItemRename {
        commit: bool,
    },
    /// Delete key: hand the selection to the shell's `delete` verb (Recycle Bin, confirmations).
    /// `permanent` = Shift held (Explorer's Shift+Delete skips the Recycle Bin).
    DeleteItems {
        fence: ContentId,
        items: Vec<ItemId>,
        permanent: bool,
    },
    #[cfg(feature = "test-script")]
    DeleteFence(ContentId),
    NewFence {
        x: i32,
        y: i32,
    },
    /// The user drew a marquee on the empty desktop: offer a fence with these screen bounds.
    NewFenceRect(RECT),
    /// The user clicked a fence: bring it above the other fences.
    RaiseFence(HWND),
    /// Details-view header click: sort by that column (again = reverse).
    SortColumn {
        fence: ContentId,
        sort: pecofence_core::SortMode,
    },
    /// Title-bar caption buttons of a fence window.
    CloseFence(pecofence_core::ContainerId),
    ToggleMaximize(pecofence_core::ContainerId),
}

#[derive(Debug)]
pub enum PanelCmd {
    AppEvent {
        topic: String,
        json: String,
    },
    ConfigChanged {
        key: InstanceKey,
        bytes: Arc<[u8]>,
    },
    /// A panel changed its content in response to input; re-read its wake interval
    /// so animations started by a click get their next frame.
    WakeChanged {
        key: InstanceKey,
    },
    TextRequested {
        key: InstanceKey,
        action: u64,
        initial: String,
        multiline: bool,
        style: Option<pecofence_plugin_api::TextInputStyle>,
    },
    TextCommit {
        key: InstanceKey,
        action: u64,
        text: String,
    },
}

#[derive(Debug)]
pub enum SettingsCmd {
    OpenSettings,
    /// Message from one native Settings activation, not an HWND that can be reused.
    SettingsRequest {
        source: uuid::Uuid,
        request: Box<pecofence_core::settings_protocol::Request>,
    },
    SettingsClosed {
        source: uuid::Uuid,
    },
}

#[derive(Debug)]
pub enum DesktopCmd {
    /// An OLE drag out of a fence ended with a Move/Copy performed by a foreign target: resync
    /// the desktop right away instead of waiting for the watcher.
    DragOutFinished,
    /// A composition surface reported `DXGI_ERROR_DEVICE_REMOVED`: rebuild the render stack.
    DeviceLost,
    /// Peek hotkey: float all fences above the current windows (again = end).
    TogglePeek,
    EndPeek,
    ApplyRulesNow,
    /// One of the allowlisted Windows 11 Explorer menu actions.
    ShellAction(ShellCommand),
    RedrawAll,
    Quit,
    /// A retired fence window (deleted / merged) finished fading out: destroy it now.
    FadeOutDone(HWND),
}

#[derive(Clone)]
pub struct CommandQueue {
    queue: Rc<RefCell<VecDeque<(Command, Instant)>>>,
    control: Rc<RefCell<Option<HWND>>>,
    pending: Rc<AtomicBool>,
}

impl CommandQueue {
    pub fn new() -> Self {
        Self {
            queue: Rc::new(RefCell::new(VecDeque::new())),
            control: Rc::new(RefCell::new(None)),
            pending: Rc::new(AtomicBool::new(false)),
        }
    }

    pub fn attach(&self, control: &Window) {
        *self.control.borrow_mut() = Some(control.hwnd());
    }

    pub fn push(&self, cmd: Command) {
        self.queue.borrow_mut().push_back((cmd, Instant::now()));
        self.request_wake();
    }

    /// Posts one `WM_APP_COMMAND` if no wake is already pending.
    pub fn request_wake(&self) {
        if let Some(h) = *self.control.borrow()
            && !self.pending.swap(true, Ordering::AcqRel)
        {
            // SAFETY-free: PostMessage through the platform wrapper.
            pecofence_platform::window::post_message(h, WM_APP_COMMAND, 0, 0);
        }
    }

    pub fn clear_pending(&self) {
        self.pending.store(false, Ordering::Release);
    }

    pub fn is_empty(&self) -> bool {
        self.queue.borrow().is_empty()
    }

    pub fn pop_timed(&self) -> Option<(Command, Duration)> {
        self.queue
            .borrow_mut()
            .pop_front()
            .map(|(cmd, enqueued)| (cmd, enqueued.elapsed()))
    }

    pub fn drain(&self) -> Vec<Command> {
        self.queue
            .borrow_mut()
            .drain(..)
            .map(|(cmd, _)| cmd)
            .collect()
    }
}
