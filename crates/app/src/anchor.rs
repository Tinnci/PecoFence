//! Desktop z-order anchoring and "Show desktop" survival (plan §5.1, §5.2).

use crate::commands::WM_APP_SET_VISIBLE;
use pecofence_platform::desktop::{self, Generation, IconHost};
use pecofence_platform::window::{
    self, ClassOptions, MessageHandler, Window, WindowBuilder, WindowClass, style,
};
use pecofence_platform::winevent::{self, WinEventHook};
use pecofence_platform::{HWND, POINT, RECT, Result, msg, rawinput, shell_icons};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Instant;

mod quick_hide;
mod zorder;

pub const FENCE_CLASS: &str = "PecoFence.Fence";
pub const SENTINEL_CLASS: &str = "PecoFence.Sentinel";

const TIMER_ANCHOR_CHECK: usize = 10;
const TIMER_RETRY: usize = 11;
const TIMER_QUICKHIDE: usize = 13;
const QUICKHIDE_DELAY_MS: u32 = 300;

const RETRY_DELAYS_MS: [u32; 6] = [50, 150, 350, 750, 1500, 1200];
/// Retries of a failed "hide desktop icons" request (logon: Explorer's desktop not ready yet),
/// one per TIMER_ANCHOR_CHECK tick (~30 s at the 2 s cadence) before giving up.
const HIDE_ICONS_MAX_ATTEMPTS: u32 = 15;

thread_local! {
    static ANCHORING: Cell<bool> = const { Cell::new(false) };
}

/// Shows / hides a fence through its own window (`WM_APP_SET_VISIBLE`): the fence fades and
/// shows / hides its shadow itself. A window that does not answer (not ours, or gone) gets the
/// plain `ShowWindow` for itself and its shadow.
fn set_fence_visible(fence: HWND, shadow: Option<HWND>, show: bool, entrance: bool) {
    if window::send_message(fence, WM_APP_SET_VISIBLE, show as usize, entrance as isize) == 1 {
        return;
    }
    for h in std::iter::once(fence).chain(shadow) {
        if show {
            desktop::show_no_activate(h);
        } else {
            desktop::hide_window(h);
        }
    }
}

/// True while this module is repositioning windows; fence handlers let z-order changes through
/// only in that case.
pub fn is_anchoring() -> bool {
    ANCHORING.with(|a| a.get())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ZMode {
    /// Insert every fence directly above the icon host (default).
    InsertAboveHost,
    /// Push every fence to HWND_BOTTOM.
    HwndBottom,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShowDesktopBehavior {
    /// Keep fences visible on top of the raised desktop (Stardock default).
    KeepVisible,
    /// Let Win+D hide fences together with everything else.
    HideWithDesktop,
}

pub type AnchorCell = Rc<RefCell<Option<DesktopAnchor>>>;

/// Double-click-on-empty-desktop quick hide (plan §5.4).
#[derive(Default)]
struct QuickHide {
    fences_hidden: bool,
    sink_registered: bool,
    /// First click candidate: when and where.
    pending_click: Option<(Instant, POINT)>,
    /// Double-click confirmed; the toggle fires after a short delay unless a drag starts.
    pending_toggle: Option<POINT>,
    /// Left button went down on the bare desktop here (marquee candidate).
    marquee_origin: Option<POINT>,
}

/// Smallest marquee (device pixels, either axis) that counts as "draw a fence here".
const MARQUEE_MIN_PX: i32 = 48;

/// Real desktop icon visibility management (plan §5.3).
struct DesktopIcons {
    we_hid_them: bool,
    marker: PathBuf,
    /// A hide was requested (setting on) but has not succeeded yet; retried from ensure_anchored.
    pending: bool,
    pending_attempts: u32,
}

/// The crash-recovery marker written while PecoFence hides the desktop icons; the watchdog
/// restores the icons when the app dies with the marker present.
pub fn icon_marker_path() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("PecoFence");
    // A second (test) instance keeps its own marker so it never adopts the main one's.
    let marker = match pecofence_core::brand::var("PECOFENCE_INSTANCE") {
        Ok(n) if !n.trim().is_empty() => format!("icons-hidden.{}.marker", n.trim()),
        _ => "icons-hidden.marker".to_string(),
    };
    let current = base.join(&marker);
    let legacy = base
        .with_file_name(pecofence_core::brand::LEGACY_DATA_DIR)
        .join(&marker);
    if !current.exists() && legacy.exists() {
        legacy
    } else {
        current
    }
}

impl DesktopIcons {
    pub(super) fn new() -> Self {
        let marker = icon_marker_path();
        Self {
            we_hid_them: false,
            marker,
            pending: false,
            pending_attempts: 0,
        }
    }
}

pub struct DesktopAnchor {
    pub generation: Generation,
    pub mode: ZMode,
    pub behavior: ShowDesktopBehavior,
    host: Option<IconHost>,
    sentinel: Window,
    fences: Vec<(HWND, Option<HWND>)>,
    show_desktop_active: bool,
    /// True while Explorer has raised the desktop host into the topmost band (Win11 24H2 Show
    /// Desktop / bottom-right Peek click) and we temporarily promoted fences to `WS_EX_TOPMOST`
    /// to stay visible above it.
    show_desktop_topmost: bool,
    retry_step: usize,
    _hook: Option<WinEventHook>,
    _minimize_hook: Option<WinEventHook>,
    quick: QuickHide,
    icons: DesktopIcons,
    pub quick_hide_enabled: bool,
    /// Called with the screen rectangle when the user draws a marquee on the empty desktop.
    pub on_marquee: Option<Box<dyn Fn(RECT)>>,
    /// Fence windows (as raw handles) that stay visible during quick hide.
    quick_hide_excluded: std::collections::HashSet<isize>,
    /// Peek in progress: fences are topmost and anchoring is suspended.
    peeking: bool,
    /// Called when another application takes the foreground during a peek.
    pub on_peek_interrupted: Option<Box<dyn Fn()>>,
    /// Foreground transitions also signal virtual-desktop switches before registry writes.
    pub on_foreground_changed: Option<Box<dyn Fn()>>,
}

impl DesktopAnchor {
    /// Creates the anchor state, its sentinel window and the foreground hook. Returns the shared
    /// cell so window handlers can reach it.
    pub fn create(
        mode: ZMode,
        behavior: ShowDesktopBehavior,
        quick_hide_enabled: bool,
        sentinel_class: &WindowClass,
    ) -> Result<AnchorCell> {
        let cell: AnchorCell = Rc::new(RefCell::new(None));
        let generation = desktop::detect_generation();
        tracing::info!(
            ?generation,
            build = desktop::os_build(),
            "desktop generation"
        );

        let handler: MessageHandler = {
            // The anchor owns its window and hook. Callbacks must not keep the
            // owner alive after startup fails or the application retires.
            let cell = Rc::downgrade(&cell);
            Box::new(move |_hwnd, message, wparam, _lparam| match message {
                msg::WM_MOUSEACTIVATE => Some(msg::MA_NOACTIVATE),
                msg::WM_TIMER => {
                    if let Some(cell) = cell.upgrade()
                        && let Ok(mut guard) = cell.try_borrow_mut()
                        && let Some(anchor) = guard.as_mut()
                    {
                        anchor.on_timer(wparam);
                    }
                    Some(0)
                }
                msg::WM_INPUT => {
                    if let Some(cell) = cell.upgrade()
                        && let Ok(mut guard) = cell.try_borrow_mut()
                        && let Some(anchor) = guard.as_mut()
                    {
                        anchor.on_raw_input(_lparam);
                    }
                    // Per docs, WM_INPUT must still reach DefWindowProc for cleanup.
                    None
                }
                msg::WM_DESTROY => Some(0),
                _ => None,
            })
        };
        let sentinel = WindowBuilder::new(sentinel_class)
            .title("PecoFence sentinel")
            .style(style::POPUP)
            .ex_style(style::EX_NOACTIVATE | style::EX_TOOLWINDOW)
            .bounds(0, 0, 0, 0)
            .create(handler)?;
        let _ = pecofence_platform::dwm::set_excluded_from_peek(sentinel.hwnd(), true);
        sentinel.show_no_activate();

        let hook = {
            let cell = Rc::downgrade(&cell);
            WinEventHook::install(
                winevent::SYSTEM_FOREGROUND,
                winevent::SYSTEM_FOREGROUND,
                Box::new(move |_event, hwnd| {
                    if let Some(cell) = cell.upgrade()
                        && let Ok(mut guard) = cell.try_borrow_mut()
                        && let Some(anchor) = guard.as_mut()
                    {
                        anchor.on_foreground(hwnd);
                    }
                }),
            )
        };
        let hook = match hook {
            Ok(h) => Some(h),
            Err(e) => {
                tracing::error!(error = %e, "SetWinEventHook failed; show-desktop detection disabled");
                None
            }
        };

        let minimize_hook = {
            let cell = Rc::downgrade(&cell);
            WinEventHook::install(
                winevent::SYSTEM_MINIMIZESTART,
                winevent::SYSTEM_MINIMIZEEND,
                Box::new(move |_event, _hwnd| {
                    if let Some(cell) = cell.upgrade()
                        && let Ok(mut guard) = cell.try_borrow_mut()
                        && let Some(anchor) = guard.as_mut()
                    {
                        anchor.on_minimize_event();
                    }
                }),
            )
            .ok()
        };

        let anchor = DesktopAnchor {
            generation,
            mode,
            behavior,
            host: None,
            sentinel,
            fences: Vec::new(),
            show_desktop_active: false,
            show_desktop_topmost: false,
            retry_step: 0,
            _hook: hook,
            _minimize_hook: minimize_hook,
            quick: QuickHide::default(),
            icons: DesktopIcons::new(),
            quick_hide_enabled,
            on_marquee: None,
            quick_hide_excluded: std::collections::HashSet::new(),
            peeking: false,
            on_peek_interrupted: None,
            on_foreground_changed: None,
        };
        anchor
            .sentinel
            .set_coalescable_timer(TIMER_ANCHOR_CHECK, 2000, 1000);
        *cell.borrow_mut() = Some(anchor);
        Ok(cell)
    }

    pub fn register_fence(&mut self, hwnd: HWND, shadow: Option<HWND>) {
        if !self.fences.iter().any(|(h, _)| *h == hwnd) {
            self.fences.push((hwnd, shadow));
        }
    }

    pub fn unregister_fence(&mut self, hwnd: HWND) {
        self.fences.retain(|(h, _)| *h != hwnd);
    }

    /// Puts `hwnd` above the other fences (clicked / newly created), keeping all of them just
    /// above the icon host.
    pub fn raise_fence(&mut self, hwnd: HWND) {
        let Some(pos) = self.fences.iter().position(|(h, _)| *h == hwnd) else {
            return;
        };
        if pos + 1 == self.fences.len() {
            return;
        }
        let entry = self.fences.remove(pos);
        self.fences.push(entry);
        self.reanchor("raise fence");
    }

    pub(super) fn all_windows(&self) -> Vec<HWND> {
        let mut v: Vec<HWND> = Vec::with_capacity(self.fences.len() * 2 + 1);
        for (f, s) in &self.fences {
            v.push(*f);
            if let Some(s) = s {
                v.push(*s);
            }
        }
        v.push(self.sentinel.hwnd());
        v
    }

    pub(super) fn on_timer(&mut self, id: usize) {
        match id {
            TIMER_ANCHOR_CHECK => {
                if self.behavior == ShowDesktopBehavior::HideWithDesktop && self.show_desktop_active
                {
                    return;
                }
                if self.show_desktop_topmost {
                    let fg = desktop::foreground_window();
                    let cls = desktop::class_name(desktop::root_ancestor(fg));
                    if !self.is_desktop_window(fg) && cls != "Shell_TrayWnd" && !cls.is_empty() {
                        self.clear_show_desktop_topmost("periodic check");
                    }
                }
                self.ensure_anchored("periodic check");
            }
            TIMER_RETRY => {
                self.sentinel.kill_timer(TIMER_RETRY);
                self.ensure_anchored("retry");
                self.retry_step += 1;
                if self.retry_step < RETRY_DELAYS_MS.len() {
                    self.sentinel
                        .set_timer(TIMER_RETRY, RETRY_DELAYS_MS[self.retry_step]);
                }
            }
            TIMER_QUICKHIDE => {
                self.sentinel.kill_timer(TIMER_QUICKHIDE);
                if let Some(origin) = self.quick.pending_toggle.take() {
                    let moved = self.quick_hide_drag_started(origin);
                    let still_down = window::key_down(msg::VK_LBUTTON);
                    if moved || still_down {
                        tracing::debug!("quick hide cancelled (drag/marquee started)");
                    } else {
                        self.toggle_fences_hidden();
                    }
                }
            }
            _ => {}
        }
    }

    pub fn zorder_report(&self, all_visible: bool) -> String {
        desktop::describe_zorder(&self.all_windows(), all_visible)
    }

    pub fn diagnose_snapshot(&self) -> serde_json::Value {
        let ours = self.all_windows();
        let windows = desktop::top_level_windows();
        let desktop_raised = self.desktop_is_raised_over_us();
        let anchored = if let Some(h) = self.host {
            if self.show_desktop_topmost {
                !desktop_raised
            } else if let Some(host_index) = windows.iter().position(|&w| w == h.host) {
                let mut remaining = ours.len();
                let mut ok = false;
                for &cursor in windows[..host_index].iter().rev() {
                    if ours.contains(&cursor) {
                        remaining -= 1;
                        if remaining == 0 {
                            ok = true;
                            break;
                        }
                    } else if desktop::has_visible_surface(cursor) {
                        break;
                    }
                }
                ok
            } else {
                false
            }
        } else {
            false
        };
        let zorder = windows
            .iter()
            .enumerate()
            .filter_map(|(i, &h)| {
                let cls = desktop::class_name(h);
                let tagged = ours.contains(&h);
                let is_shell = cls == "Progman" || (cls == "WorkerW" && desktop::is_visible(h));
                if tagged || is_shell {
                    Some(format!(
                        "{i:4} {:>18} {:#x} vis={} cloak={} iconic={}{}",
                        cls,
                        h.0 as usize,
                        desktop::is_visible(h) as u8,
                        desktop::is_cloaked(h) as u8,
                        desktop::is_iconic(h) as u8,
                        if tagged { "  <== ours" } else { "" }
                    ))
                } else {
                    None
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        let fences: Vec<serde_json::Value> = self
            .fences
            .iter()
            .map(|(f, shadow)| {
                let rect = window::window_rect(*f);
                serde_json::json!({
                    "hwnd": format!("0x{:x}", f.0 as usize),
                    "shadowHwnd": shadow.map(|s| format!("0x{:x}", s.0 as usize)),
                    "visible": desktop::is_visible(*f),
                    "iconic": desktop::is_iconic(*f),
                    "cloaked": desktop::is_cloaked(*f),
                    "topmost": desktop::is_topmost(*f),
                    "rect": [rect.left, rect.top, rect.right, rect.bottom],
                })
            })
            .collect();
        serde_json::json!({
            "generation": format!("{:?}", self.generation),
            "osBuild": desktop::os_build(),
            "behavior": format!("{:?}", self.behavior),
            "peeking": self.peeking,
            "showDesktopActive": self.show_desktop_active,
            "showDesktopTopmost": self.show_desktop_topmost,
            "anchored": anchored,
            "desktopRaised": desktop_raised,
            "host": self.host.map(|h| serde_json::json!({
                "hwnd": format!("0x{:x}", h.host.0 as usize),
                "kind": format!("{:?}", h.kind),
                "topmost": desktop::is_topmost(h.host),
            })),
            "fenceCount": self.fences.len(),
            "fences": fences,
            "zorder": zorder,
        })
    }
}

/// Registers the sentinel window class.
pub fn register_sentinel_class() -> Result<WindowClass> {
    WindowClass::register(SENTINEL_CLASS, ClassOptions::default())
}

impl Drop for DesktopAnchor {
    fn drop(&mut self) {
        self.restore_desktop_icons();
        self.set_raw_input_sink(false);
    }
}
