//! The application: owns state, fence windows, tray, watchers; drains the command queue.
mod desktop_commands;
mod fence_commands;
mod panel_commands;

use crate::anchor::AnchorCell;
use crate::commands::{Command, CommandQueue, DesktopCmd, SettingsCmd};
use crate::fence_window::{FenceContext, FenceWindow};
use crate::state::AppState;
use pecofence_core::persistence::{Closing, SaveCoordinator, Writer};
use pecofence_core::{ContainerId, ContentId, ItemId, PeekHotkey};
use pecofence_platform::shell_notify::ShellChangeWatch;
use pecofence_platform::theme as systheme;
use pecofence_platform::tray::{self, TrayIcon};
use pecofence_platform::watcher::{DirWatcher, FsEvent};
use pecofence_platform::window::{self, Window, WindowClass};
use pecofence_render::ThemeMode;
use pecofence_settings_ui::SettingsHost;
use peek::PeekOverlay;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

mod ci_entry;
mod control_window;
mod dnd;
mod fence_options;
mod fences;
pub(crate) mod fileops;
mod holiday_updates;
mod housekeeping;
mod items;
mod menus;
mod motion;
mod panel_manager;
mod peek;
mod portals;
mod save_loop;
mod settings;
mod startup;
mod suggestions;
mod sync;
mod tabs;
#[cfg(feature = "test-script")]
mod testscript;
mod visuals;
mod wallpaper_refresh;

use control_window::{TIMER_DESKTOP_ID, TIMER_WALLPAPER_POLL};
use fences::work_areas;
use panel_manager::{PanelManager, TIMER_PANEL_WAKE};
use portals::TIMER_PORTALS;
use save_loop::{TIMER_EXIT_WATCHDOG, TIMER_PERSISTENCE};
use wallpaper_refresh::BackdropCache;

const TIMER_SAVE: usize = 40;
const TIMER_FS: usize = 41;
/// Folder-change coalescing window: the first event of a batch is handled this soon.
const FS_DEBOUNCE_MS: u64 = 60;
/// Minimum spacing between batches while changes keep streaming in (large copies).
const FS_STORM_MS: u64 = 400;
const TIMER_HOUSEKEEPING: usize = 42;
const TIMER_ICONS: usize = 43;
const TIMER_WALLPAPER: usize = 44;
const TIMER_WORKAREA: usize = 45;
const TIMER_CMD_RETRY: usize = 46;
/// The frame message arrived while the App was borrowed (modal loop); retry shortly.
const TIMER_FRAME_RETRY: usize = 47;
/// Retry panel delivery after a modal loop temporarily borrows the App.
const TIMER_PLUGIN_RETRY: usize = 56;
/// Opt-in timed exit enters the same save/close gate as the tray's Quit action.
const TIMER_EXIT: usize = 54;
/// A modal/native handler still owns AppCell; defer WinUI exit until it unwinds.
pub(crate) const TIMER_REACTOR_EXIT: usize = 55;
const SPI_SETDESKWALLPAPER: usize = 0x0014;
const SPI_SETWORKAREA: usize = 0x002F;
const TRAY_ID: u32 = 1;

/// How long a fence-menu "新建" keeps its claim on the next desktop item (plan §5.8).
const PENDING_CREATION_SECS: u64 = 15;

/// Frame cadence of one animation run (from the first requested frame to the frame nothing
/// moves any more), for the "animation run stuttered" diagnostics.
#[derive(Default, Clone, Copy)]
struct FrameRun {
    started: Option<Instant>,
    frames: u32,
    max_gap: Duration,
    max_frame: Duration,
}

/// Runtime-only: a desktop path we expect to appear shortly (created from a fence's "新建" menu,
/// or moved out of a folder portal) goes straight into `fence`, bypassing the rules.
struct PendingRoute {
    fence: ContentId,
    path: PathBuf,
    since: Instant,
    /// Open the inline rename popup once it lands ("新建").
    rename: bool,
}

pub struct App {
    shell_port: Arc<dyn pecofence_core::ports::ShellPort>,
    clipboard_port: Arc<dyn pecofence_core::ports::ClipboardPort>,
    state: AppState,
    writer: Writer,
    _holiday_updates: holiday_updates::Updater,
    persistence: SaveCoordinator,
    save_notice: Option<(pecofence_core::settings_protocol::DocumentStamp, String)>,
    portal_reader: pecofence_platform::portal_reader::PortalReader,
    ctx: Rc<FenceContext>,
    fences: HashMap<ContainerId, FenceWindow>,
    /// Physical panel mounts follow active containers; logical provider instances do not.
    panel_mounts: HashMap<u128, ContainerId>,
    /// Windows of deleted / merged fences, kept alive while they fade out; dropped (destroyed)
    /// on `Command::Desktop(DesktopCmd::FadeOutDone)`.
    dying: Vec<FenceWindow>,
    /// `--test-script` state while a script runs.
    #[cfg(feature = "test-script")]
    test: Option<testscript::TestScript>,
    anchor: AnchorCell,
    control: Window,
    queue: CommandQueue,
    tray: Option<TrayIcon>,
    _watchers: Vec<DirWatcher>,
    /// Shell change notifications for the Recycle Bin and the desktop namespace, which no
    /// folder watcher sees (`None` when the shell refused the registration).
    _shell_watch: Option<ShellChangeWatch>,
    /// One watcher per folder-portal fence on the folder it currently shows (kept in sync by
    /// `ensure_portal_watchers`; navigating swaps the watcher).
    portal_watchers: HashMap<ContentId, (PathBuf, DirWatcher)>,
    fs_pending: Arc<Mutex<Vec<FsEvent>>>,
    /// Finished shell file operations from the worker threads (see `fileops.rs`).
    fileops_done: fileops::FileOpResults,
    settings: Option<SettingsHost>,
    settings_session: pecofence_core::settings_protocol::SettingsSession,
    /// Coalesce projections until a typed command's decision has been delivered.
    settings_dispatching: Rc<Cell<bool>>,
    reactor_context: crate::reactor_host::ReactorBridge,
    _menu_renderer: tray::MenuRendererGuard,
    theme_mode: ThemeMode,
    /// The user's accent palette at the last visual refresh (None = built-in default look).
    accent: Option<systheme::AccentPalette>,
    wallpaper_override: Option<String>,
    pending_routes: Vec<PendingRoute>,
    /// Previous frame's timestamp while an animation runs (frame-gap diagnostics).
    frame_prev: Option<Instant>,
    /// Cadence statistics of the animation run in progress.
    frame_run: FrameRun,
    /// `--no-hide-icons`: keep Explorer's icons visible this run without persisting the choice.
    no_hide_icons: bool,
    launch_portable: bool,
    launch_config_dir: Option<std::path::PathBuf>,
    /// `--light` / `--dark`: pin the theme this run.
    theme_override: Option<ThemeMode>,
    peek_class: WindowClass,
    /// Dimmer windows while a Peek is active.
    peek: Option<PeekOverlay>,
    /// When the last Peek began to end, and when the tray icon last acted: a click on the icon
    /// that itself ended the Peek (focus left for the taskbar) must not start a new one, and a
    /// double click or the shell's doubled Enter counts once.
    peek_ended_at: Option<Instant>,
    tray_activated_at: Option<Instant>,
    /// The desktop folder could not be read at the last sync (removable / network drive).
    desktop_unavailable: bool,
    /// Last run of the rules that depend on the clock ("闲置天数"); see `housekeeping`.
    idle_rules_checked: Option<Instant>,
    /// Fingerprint of the snapshot the current backdrops were built from.
    wallpaper_sig: Option<String>,
    wallpaper_cache: BackdropCache,
    /// The hotkey currently registered (None = registration failed or Peek disabled).
    peek_hotkey: Option<PeekHotkey>,
    /// The combination the last `sync_peek_hotkey` tried to register (the user's choice), so a
    /// persisting conflict does not re-toast on every settings apply.
    peek_hotkey_wanted: Option<PeekHotkey>,
    /// Snapshot from the hidden CI monitor: tray counts, capsule and failure notices read it.
    ci_snapshot: spm_contracts::CiWatchSnapshot,
    /// Failures already announced, so each build notifies once.
    ci_failures: pecofence_plugin_spm::ci_watch::entry::FailureTransitions,
    /// Where the last failure notice points, for a click on that balloon.
    ci_last_failure: Option<String>,
    /// Virtual-key code of the registered CI hotkey, when registration succeeded.
    ci_hotkey: Option<u32>,
    /// Items put on the clipboard with 剪切 (drawn dimmed) and the clipboard sequence number at
    /// that moment: any later clipboard change (Explorer pasted, something else was copied)
    /// clears the dimming.
    cut_items: HashSet<ItemId>,
    cut_clip_seq: u32,
    /// Composition root for built-in panel providers and their instance lifetimes.
    panel_manager: Rc<RefCell<PanelManager>>,
    /// Updates waiting for a window temporarily borrowed by a native modal handler.
    pending_panel_updates:
        HashMap<pecofence_plugin_api::InstanceKey, pecofence_plugin_api::PanelUpdate>,
}

pub type AppCell = Rc<RefCell<Option<App>>>;

/// Recent slow command sample recorded by `process_commands()`.
#[derive(Clone, Copy, Debug)]
pub(in crate::app) struct SlowCommandSample {
    pub command: &'static str,
    pub exec_ms: f64,
    pub queue_wait_ms: f64,
}

const SLOW_COMMAND_RING_CAP: usize = 10;

thread_local! {
    static SLOW_COMMANDS: RefCell<std::collections::VecDeque<SlowCommandSample>> =
        const { RefCell::new(std::collections::VecDeque::new()) };
}

fn record_slow_command(sample: SlowCommandSample) {
    SLOW_COMMANDS.with(|ring| {
        let mut ring = ring.borrow_mut();
        if ring.len() >= SLOW_COMMAND_RING_CAP {
            ring.pop_front();
        }
        ring.push_back(sample);
    });
}

pub(in crate::app) fn recent_slow_commands_snapshot() -> Vec<SlowCommandSample> {
    SLOW_COMMANDS.with(|ring| ring.borrow().iter().copied().collect())
}

/// Commands that run a modal Win32 menu loop (`TrackPopupMenuEx`) whose wall time
/// reflects human dwell time rather than a UI stall.
fn is_modal_command(name: &'static str) -> bool {
    matches!(name, "FenceMenu" | "HeaderMenu" | "ItemMenu")
}

/// Static variant name of a command.
fn command_name(cmd: &Command) -> &'static str {
    use crate::commands::{FenceCmd, PanelCmd};
    match cmd {
        Command::Fence(c) => match c {
            FenceCmd::FenceBoundsChanged { .. } => "FenceBoundsChanged",
            FenceCmd::FenceRollFinished { .. } => "FenceRollFinished",
            FenceCmd::ToggleRollUp(_) => "ToggleRollUp",
            FenceCmd::CommitExpanded(_) => "CommitExpanded",
            FenceCmd::LaunchItem(_) => "LaunchItem",
            FenceCmd::LaunchDrop { .. } => "LaunchDrop",
            FenceCmd::MoveItems { .. } => "MoveItems",
            FenceCmd::ReorderItems { .. } => "ReorderItems",
            FenceCmd::DropIntoFolder { .. } => "DropIntoFolder",
            FenceCmd::PortalEnter { .. } => "PortalEnter",
            FenceCmd::PortalUp(_) => "PortalUp",
            FenceCmd::MergeHint { .. } => "MergeHint",
            FenceCmd::MergeFence { .. } => "MergeFence",
            FenceCmd::SetColumnWidths { .. } => "SetColumnWidths",
            FenceCmd::SwitchTab { .. } => "SwitchTab",
            FenceCmd::DetachTab { .. } => "DetachTab",
            FenceCmd::CancelDetach { .. } => "CancelDetach",
            FenceCmd::ReorderTab { .. } => "ReorderTab",
            FenceCmd::MoveItemsToInbox { .. } => "MoveItemsToInbox",
            FenceCmd::ExternalDrop { .. } => "ExternalDrop",
            FenceCmd::ExternalUrlDrop { .. } => "ExternalUrlDrop",
            FenceCmd::HeaderMenu { .. } => "HeaderMenu",
            FenceCmd::ClipboardVerb { .. } => "ClipboardVerb",
            FenceCmd::Paste { .. } => "Paste",
            FenceCmd::NewFolder { .. } => "NewFolder",
            FenceCmd::StepIconSize { .. } => "StepIconSize",
            FenceCmd::ItemProperties { .. } => "ItemProperties",
            FenceCmd::RefreshFence(_) => "RefreshFence",
            FenceCmd::FenceMenu { .. } => "FenceMenu",
            FenceCmd::ItemMenu { .. } => "ItemMenu",
            FenceCmd::RenameFence { .. } => "RenameFence",
            FenceCmd::RenameItem { .. } => "RenameItem",
            FenceCmd::RenameItemCommit { .. } => "RenameItemCommit",
            FenceCmd::EndItemRename { .. } => "EndItemRename",
            FenceCmd::DeleteItems { .. } => "DeleteItems",
            #[cfg(feature = "test-script")]
            FenceCmd::DeleteFence(_) => "DeleteFence",
            FenceCmd::NewFence { .. } => "NewFence",
            FenceCmd::NewFenceRect(_) => "NewFenceRect",
            FenceCmd::RaiseFence(_) => "RaiseFence",
            FenceCmd::SortColumn { .. } => "SortColumn",
            FenceCmd::CloseFence(_) => "CloseFence",
            FenceCmd::ToggleMaximize(_) => "ToggleMaximize",
        },
        Command::Panel(c) => match c {
            PanelCmd::AppEvent { .. } => "AppEvent",
            PanelCmd::ConfigChanged { .. } => "ConfigChanged",
            PanelCmd::WakeChanged { .. } => "WakeChanged",
            PanelCmd::TextRequested { .. } => "TextRequested",
            PanelCmd::TextCommit { .. } => "TextCommit",
        },
        Command::Settings(c) => match c {
            SettingsCmd::OpenSettings => "OpenSettings",
            SettingsCmd::SettingsRequest { .. } => "SettingsRequest",
            SettingsCmd::SettingsClosed { .. } => "SettingsClosed",
        },
        Command::Desktop(c) => match c {
            DesktopCmd::DragOutFinished => "DragOutFinished",
            DesktopCmd::DeviceLost => "DeviceLost",
            DesktopCmd::TogglePeek => "TogglePeek",
            DesktopCmd::EndPeek => "EndPeek",
            DesktopCmd::ApplyRulesNow => "ApplyRulesNow",
            DesktopCmd::ShellAction(_) => "ShellAction",
            DesktopCmd::RedrawAll => "RedrawAll",
            DesktopCmd::Quit => "Quit",
            DesktopCmd::FadeOutDone(_) => "FadeOutDone",
        },
    }
}

impl App {
    fn exit_reactor(&self) {
        // Fault injection is available only to isolated debug UI tests.
        #[cfg(debug_assertions)]
        if pecofence_core::brand::var_os("PECOFENCE_UI_TEST_WINDOWS").is_some()
            && pecofence_core::brand::var_os("PECOFENCE_TEST_STALL_REACTOR_EXIT").is_some()
            && pecofence_core::brand::var("PECOFENCE_INSTANCE")
                .is_ok_and(|name| !name.trim().is_empty())
        {
            tracing::warn!("exit.test_stalled_dispatch");
            return;
        }
        tracing::info!("exit.dispatch_queued");
        if let Err(error) = self.reactor_context.exit() {
            tracing::error!(%error, "WinUI dispatcher exit could not be queued");
            // Fault fallback only. Normal exit runs through the queued WinUI
            // callback after this AppCell borrow is released.
            window::post_quit(0);
        }
    }

    fn schedule_save(&self) {
        if self.mutations_allowed() {
            window::set_timer(self.control.hwnd(), TIMER_SAVE, 800);
        }
    }

    /// Drains and executes queued commands within an 8 ms budget so the Win32
    /// message pump stays responsive for diagnostics and user input.
    pub fn process_commands(&mut self) {
        const COMMAND_BUDGET: Duration = Duration::from_millis(8);
        self.queue.clear_pending();
        self.check_cut_clipboard();
        self.drain_fileops();
        let batch_started = Instant::now();
        while let Some((cmd, wait)) = self.queue.pop_timed() {
            // A command that blocks the UI thread for more than a compositor frame delays
            // the first frame of any animation it started (time-based tweens then appear
            // to jump ahead): name it.
            let name = command_name(&cmd);
            let modal = is_modal_command(name);
            let started = Instant::now();
            self.handle(cmd);
            let spent = started.elapsed();
            let exec_ms = spent.as_secs_f64() * 1000.0;
            let queue_wait_ms = wait.as_secs_f64() * 1000.0;
            let stall_exec_ms = if modal { 0.0 } else { exec_ms };
            if stall_exec_ms >= 8.0 || queue_wait_ms >= 50.0 {
                record_slow_command(SlowCommandSample {
                    command: name,
                    exec_ms: stall_exec_ms,
                    queue_wait_ms,
                });
            }
            if modal {
                if queue_wait_ms >= 50.0 {
                    tracing::debug!(
                        menu_dwell_ms = %format_args!("{exec_ms:.1}"),
                        queue_wait_ms = %format_args!("{queue_wait_ms:.1}"),
                        command = name,
                        "slow command"
                    );
                }
            } else if exec_ms >= 100.0 {
                tracing::warn!(
                    ms = %format_args!("{exec_ms:.1}"),
                    queue_wait_ms = %format_args!("{queue_wait_ms:.1}"),
                    command = name,
                    "slow command"
                );
            } else if exec_ms >= 25.0 {
                tracing::info!(
                    ms = %format_args!("{exec_ms:.1}"),
                    queue_wait_ms = %format_args!("{queue_wait_ms:.1}"),
                    command = name,
                    "slow command"
                );
            } else if exec_ms >= 8.0 || queue_wait_ms >= 50.0 {
                tracing::debug!(
                    ms = %format_args!("{exec_ms:.1}"),
                    queue_wait_ms = %format_args!("{queue_wait_ms:.1}"),
                    command = name,
                    "slow command"
                );
            }
            if batch_started.elapsed() >= COMMAND_BUDGET && !self.queue.is_empty() {
                self.queue.request_wake();
                break;
            }
        }
    }

    fn handle(&mut self, cmd: Command) {
        if !self.mutations_allowed()
            && !matches!(
                &cmd,
                Command::Settings(SettingsCmd::OpenSettings)
                    | Command::Settings(SettingsCmd::SettingsRequest { .. })
                    | Command::Settings(SettingsCmd::SettingsClosed { .. })
                    | Command::Desktop(DesktopCmd::Quit)
                    | Command::Desktop(DesktopCmd::FadeOutDone(_))
                    | Command::Desktop(DesktopCmd::RedrawAll)
            )
        {
            return;
        }
        match cmd {
            Command::Fence(cmd) => self.handle_fence(cmd),
            Command::Panel(cmd) => self.handle_panel(cmd),
            Command::Settings(cmd) => self.handle_settings(cmd),
            Command::Desktop(cmd) => self.handle_desktop(cmd),
        }
    }

    pub fn shutdown(&mut self) {
        // Disconnect before control HWND destruction; never join a blocked OS read.
        self.portal_reader.close();
        self.state.portals.close();
        window::kill_timer(self.control.hwnd(), TIMER_PORTALS);
        self.end_peek_now();
        // Normal Quit drained through its primary receipt. Forced OS termination cannot promise it.
        let unsaved =
            self.writer_busy_or_dirty() && self.persistence.closing() != Closing::Discarded;
        if unsaved {
            tracing::error!(
                "shutdown with unresolved document persistence; forced termination is best effort"
            );
        }
        crate::lifecycle::note_unsaved(unsaved || self.persistence.closing() == Closing::Discarded);
        self.writer.close();
        window::kill_timer(self.control.hwnd(), TIMER_PERSISTENCE);
        window::kill_timer(self.control.hwnd(), TIMER_EXIT);
        window::kill_timer(self.control.hwnd(), TIMER_REACTOR_EXIT);
        window::kill_timer(self.control.hwnd(), TIMER_EXIT_WATCHDOG);
        window::kill_timer(self.control.hwnd(), TIMER_PLUGIN_RETRY);
        window::kill_timer(self.control.hwnd(), TIMER_PANEL_WAKE);
        self.fences.clear();
        self.dying.clear();
        self.panel_manager.borrow_mut().shutdown();
        if let Some(a) = self.anchor.borrow_mut().as_mut() {
            a.restore_desktop_icons();
        }
        self.tray = None;
    }
}

#[cfg(test)]
mod timer_tests {
    use super::*;

    #[test]
    fn independent_workers_have_distinct_timer_ids() {
        let timers = [
            TIMER_PLUGIN_RETRY,
            TIMER_PANEL_WAKE,
            TIMER_PORTALS,
            TIMER_PERSISTENCE,
            TIMER_EXIT,
            TIMER_REACTOR_EXIT,
            TIMER_EXIT_WATCHDOG,
        ];
        let distinct: std::collections::HashSet<_> = timers.into_iter().collect();
        assert_eq!(distinct.len(), timers.len());
    }

    #[test]
    fn modal_commands_are_recognized() {
        assert!(is_modal_command("FenceMenu"));
        assert!(is_modal_command("HeaderMenu"));
        assert!(is_modal_command("ItemMenu"));
        assert!(!is_modal_command("RefreshFence"));
        assert!(!is_modal_command("LaunchItem"));
        assert!(!is_modal_command("Quit"));
    }
}
