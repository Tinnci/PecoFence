//! Host service adapters (`RenderService`, `ThemeService`, `NavigationService`, `ClipboardService`) and `ThemeHost`.

use super::PanelManager;
use crate::fence_window::PanelHandle;
use pecofence_core::PanelSpec;
use pecofence_plugin_api::*;
use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

pub(super) struct HostRender {
    pub(super) pending: Arc<Mutex<HashSet<MountKey>>>,
    pub(super) wake_pending: Arc<AtomicBool>,
    pub(super) notify_hwnd: isize,
    /// DirectWrite formats for [`RenderService::measure`] (diagram labels).
    pub(super) formats: RefCell<pecofence_render::TextFormatCache>,
}
impl RenderService for HostRender {
    fn measure(&self, text: &TextSpec, width: f32) -> Result<TextMetrics> {
        self.formats
            .try_borrow_mut()
            .map_err(|_| Error::Backend("text measurement re-entered".into()))?
            .measure(text, width)
    }
    fn invalidate(&self, mount: MountKey, _rect: Option<RectDip>) -> Result<()> {
        self.pending
            .lock()
            .map_err(|_| Error::Backend("render invalidation mutex poisoned".into()))?
            .insert(mount);
        if !self.wake_pending.swap(true, Ordering::AcqRel) {
            pecofence_platform::window::post_message(
                pecofence_platform::HWND(self.notify_hwnd as *mut core::ffi::c_void),
                crate::commands::WM_APP_PLUGIN_EVENT,
                0,
                0,
            );
        }
        Ok(())
    }
}

/// Shared state behind [`HostTheme`]: the live [`ThemeSnapshot`] derived from
/// the fence window's [`pecofence_render::Theme`] plus the epoch that advances
/// whenever the derived tokens change.
pub(crate) struct ThemeHost {
    epoch: AtomicU64,
    animations: AtomicBool,
    current: Mutex<Arc<ThemeSnapshot>>,
}

impl ThemeHost {
    pub(super) fn new() -> Self {
        Self {
            epoch: AtomicU64::new(1),
            animations: AtomicBool::new(true),
            current: Mutex::new(Arc::new(theme_snapshot_for(
                &pecofence_render::Theme::dark(),
                1,
                true,
            ))),
        }
    }

    pub(crate) fn set_animations(&self, enabled: bool) {
        self.animations.store(enabled, Ordering::Relaxed);
    }

    pub(crate) fn epoch(&self) -> u64 {
        self.epoch.load(Ordering::Acquire)
    }

    pub(crate) fn snapshot(&self) -> Arc<ThemeSnapshot> {
        Arc::clone(&self.current.lock().expect("theme mutex"))
    }

    /// Re-derive the snapshot from the fence window's live `Theme`. The epoch
    /// (and therefore the published revision) advances only when the derived
    /// tokens actually change, so per-frame syncs stay free. Token comparison
    /// deliberately ignores the revision field: it is bookkeeping, not a token.
    #[cfg(test)]
    pub(crate) fn sync(&self, theme: &pecofence_render::Theme) {
        self.sync_with_paper(theme, pecofence_plugin_api::PaperEnvironment::default());
    }

    pub(crate) fn sync_with_paper(
        &self,
        theme: &pecofence_render::Theme,
        paper: pecofence_plugin_api::PaperEnvironment,
    ) {
        let mut candidate = theme_snapshot_for(theme, 0, self.animations.load(Ordering::Relaxed));
        candidate.paper = paper;
        let mut guard = self.current.lock().expect("theme mutex");
        if !same_tokens(&guard, &candidate) {
            let revision = self.epoch.fetch_add(1, Ordering::AcqRel) + 1;
            let mut next = candidate;
            next.revision = revision;
            *guard = Arc::new(next);
        }
    }
}

pub(in crate::app) struct PanelHostBridge(pub(in crate::app) Rc<RefCell<PanelManager>>);

impl crate::fence_window::FencePanelHost for PanelHostBridge {
    fn open_panel(&self, spec: &PanelSpec) -> Result<PanelHandle> {
        self.0.borrow_mut().open_panel(spec)
    }

    fn sync_theme(
        &self,
        theme: &pecofence_render::Theme,
        paper: pecofence_plugin_api::PaperEnvironment,
    ) -> crate::fence_window::SyncedTheme {
        let host = Arc::clone(self.0.borrow().theme_host());
        host.sync_with_paper(theme, paper);
        crate::fence_window::SyncedTheme {
            snapshot: host.snapshot(),
            epoch: host.epoch(),
        }
    }
}

/// Resolve provider roles from the same live material/foreground as file content.
/// A mode-only palette loses per-fence readability and system accent changes.
pub(super) fn theme_snapshot_for(
    theme: &pecofence_render::Theme,
    revision: u64,
    animations: bool,
) -> ThemeSnapshot {
    use pecofence_render::ThemeMode;
    let mut snapshot = ThemeSnapshot::dark();
    if theme.mode == ThemeMode::Light {
        snapshot.danger = [0.863, 0.148, 0.148, 1.0];
        snapshot.warning = [0.918, 0.345, 0.043, 1.0];
        snapshot.success = [0.086, 0.639, 0.29, 1.0];
    }
    let rgba = |c: pecofence_render::ColorF| [c.r, c.g, c.b, c.a];
    snapshot.revision = revision;
    snapshot.high_contrast = theme.is_high_contrast();
    snapshot.animations = animations;
    snapshot.text_primary = rgba(theme.text_primary);
    snapshot.text_secondary = rgba(theme.text_secondary);
    snapshot.surface_panel = rgba(theme.solid_fill);
    snapshot.surface_subtle = rgba(theme.subtle_hover);
    snapshot.control_hover = rgba(theme.subtle_hover);
    snapshot.control_pressed = rgba(theme.subtle_pressed);
    snapshot.focus_stroke = rgba(theme.focus_outer);
    snapshot.stroke = rgba(theme.stroke);
    snapshot.accent = rgba(theme.accent);
    snapshot.info = snapshot.accent;
    snapshot.unknown = snapshot.text_secondary;
    if theme.is_high_contrast() {
        snapshot.accent = snapshot.text_primary;
        snapshot.info = snapshot.text_primary;
        snapshot.danger = snapshot.text_primary;
        snapshot.warning = snapshot.text_primary;
        snapshot.success = snapshot.text_primary;
    }
    snapshot
}

/// Token equality excluding the revision bookkeeping field.
fn same_tokens(a: &ThemeSnapshot, b: &ThemeSnapshot) -> bool {
    a.paper == b.paper
        && a.high_contrast == b.high_contrast
        && a.animations == b.animations
        && a.text_primary == b.text_primary
        && a.text_secondary == b.text_secondary
        && a.surface_panel == b.surface_panel
        && a.surface_subtle == b.surface_subtle
        && a.control_hover == b.control_hover
        && a.control_pressed == b.control_pressed
        && a.focus_stroke == b.focus_stroke
        && a.stroke == b.stroke
        && a.accent == b.accent
        && a.danger == b.danger
        && a.warning == b.warning
        && a.success == b.success
        && a.unknown == b.unknown
        && a.info == b.info
}

pub(super) struct HostTheme {
    pub(super) host: Arc<ThemeHost>,
}
impl ThemeService for HostTheme {
    fn snapshot(&self) -> Result<Arc<ThemeSnapshot>> {
        Ok(self.host.snapshot())
    }
}

pub(super) struct HostNavigation {
    pub(super) next_token: AtomicU64,
}
impl NavigationService for HostNavigation {
    fn open(&self, scope: &ScopeHandle, target: ExternalTarget) -> Result<Token> {
        scope.check()?;
        pecofence_plugin_api::check_https_uri(&target.https_uri)?;
        pecofence_platform::shell::shell_execute(
            std::path::Path::new(&target.https_uri),
            None,
            None,
        )
        .map_err(|error| Error::Backend(error.to_string()))?;
        Ok(Token(self.next_token.fetch_add(1, Ordering::Relaxed)))
    }
}

pub(super) struct HostClipboard {
    pub(super) next_token: AtomicU64,
}
impl ClipboardService for HostClipboard {
    fn write_text(&self, scope: &ScopeHandle, text: String) -> Result<Token> {
        scope.check()?;
        pecofence_platform::clipboard::set_text(&text)
            .map_err(|error| Error::Backend(error.to_string()))?;
        Ok(Token(self.next_token.fetch_add(1, Ordering::Relaxed)))
    }
}
