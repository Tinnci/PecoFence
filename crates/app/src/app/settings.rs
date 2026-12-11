//! Native Settings application boundary: window lifecycle, owned projections,
//! and wiring to protocol dispatch, config transfer, and settings diff application.

mod apply;
mod dispatch;
mod transfer;

use super::App;
use super::visuals::tray_icon_image;
use crate::commands::{Command, SettingsCmd};
use pecofence_core::persistence::Closing;
use pecofence_platform::monitors;
use pecofence_render::ThemeMode;
use pecofence_settings_ui::{
    MonitorChoice, SettingsEvent, SettingsHost, SettingsView, SnapshotChoice,
};
use std::cell::Cell;
use std::rc::Rc;

/// Keep the publication gate balanced even if a command unwinds.
struct SettingsDispatchGuard {
    flag: Rc<Cell<bool>>,
    previous: bool,
}

impl SettingsDispatchGuard {
    fn new(flag: Rc<Cell<bool>>) -> Self {
        let previous = flag.replace(true);
        Self { flag, previous }
    }
}

impl Drop for SettingsDispatchGuard {
    fn drop(&mut self) {
        self.flag.set(self.previous);
    }
}

impl App {
    pub(super) fn open_settings(&mut self) {
        if let Some(h) = &self.settings
            && h.is_alive()
        {
            h.activate();
            return;
        }
        // Component retirement may have run inside a modal message pump before the
        // queued SettingsClosed command is drained. Retire that activation now;
        // its late close/request events cannot affect the replacement.
        self.settings = None;
        self.settings_session.close();
        let queue = self.queue.clone();
        let on_event: Rc<dyn Fn(SettingsEvent)> = Rc::new(move |event| match event {
            SettingsEvent::Request { source, request } => {
                queue.push(Command::Settings(SettingsCmd::SettingsRequest {
                    source,
                    request,
                }));
            }
            SettingsEvent::Closed { source } => {
                queue.push(Command::Settings(SettingsCmd::SettingsClosed { source }));
            }
        });
        match SettingsHost::open(
            |input| self.reactor_context.open_settings(input),
            self.theme_mode,
            self.ctx.theme.borrow().is_liquid_glass(),
            on_event,
        ) {
            Ok(mut host) => {
                // Caption icon: the same drawn fence glyph as the tray, at 16/32 DIP.
                let scale = host
                    .hwnd()
                    .map(|hwnd| monitors::dpi_for_window(hwnd).max(96) as f32 / 96.0)
                    .unwrap_or(1.0);
                let accent = self.ctx.theme.borrow().accent_rgb8();
                let dark = self.theme_mode == ThemeMode::Dark;
                let small = (16.0 * scale).round() as i32;
                let big = (32.0 * scale).round() as i32;
                host.set_icons(
                    (small, tray_icon_image(small, accent, dark)),
                    (big, tray_icon_image(big, accent, dark)),
                );
                self.settings_session.open(host.source());
                self.settings = Some(host);
                self.push_settings_state();
                tracing::info!("settings: native controls ready");
            }
            Err(e) => {
                tracing::error!(error = %e, "settings window failed");
                if let Some(t) = &self.tray {
                    t.show_info(
                        "PecoFence",
                        &pecofence_core::i18n::format("无法打开设置窗口：{0}", &[e.to_string()]),
                        true,
                    );
                }
            }
        }
    }

    fn settings_view(&self) -> SettingsView {
        let fences = self.state.fences();
        let contents = fences.iter().map(|f| self.content_options(f)).collect();
        let mem_mb = pecofence_platform::memstats::MemoryStats::current()
            .ok()
            .map(|m| m.private_working_set as f64 / (1024.0 * 1024.0));
        let snapshots = self
            .state
            .config
            .snapshots
            .iter()
            .map(|s| SnapshotChoice {
                id: s.id,
                name: s.name.clone(),
                date: pecofence_platform::fileinfo::format_local_datetime(s.ts),
                content_count: s.layouts.iter().map(|l| l.contents.len()).sum(),
            })
            .collect();
        let monitors = self
            .monitor_labels()
            .into_iter()
            .map(|(id, label)| MonitorChoice { id, label })
            .collect();
        SettingsView {
            ci_hotkey_status: self.ci_hotkey_status(),
            stamp: self.state.document_stamp(),
            settings: self.state.config.settings.clone(),
            writable: self.mutations_allowed(),
            saving: self.persistence.busy(),
            closing: self.persistence.closing() != Closing::Open,
            dirty: self.state.is_dirty(),
            committed_revision: self.state.committed_revision(),
            save_issue: self.state.persistence_issue.clone(),
            load_issue: self.state.load_issue.clone(),
            recovered_from: self.state.recovered_from.clone(),
            desktop_icons_hidden: Some(pecofence_platform::shell_icons::desktop_icons_hidden()),
            rules: self.state.config.rules.clone(),
            contents,
            snapshots,
            backups: self.state.backup_files(),
            monitors,
            version: env!("PECOFENCE_DISPLAY_VERSION"),
            config_path: self.state.config_path().to_path_buf(),
            memory_mb: mem_mb,
            item_count: self.state.workspace_item_count(),
        }
    }

    pub(super) fn push_settings_state(&self) {
        if self.settings_dispatching.get() {
            return;
        }
        if let (Some(host), Some(client)) = (&self.settings, self.settings_session.client()) {
            host.update(client, self.settings_view());
        }
    }

    /// File watcher/navigation updates must not rebuild controls while the user is
    /// editing a name or has a select popup open.
    pub(super) fn push_workspace_summary(&self) {
        if self.settings_dispatching.get() {
            return;
        }
        if let Some(h) = &self.settings {
            h.summary(
                self.state.document_stamp(),
                self.state.workspace_item_count(),
            );
        }
    }

    /// Call after mutating `self.state.config.settings` anywhere other than apply_settings:
    /// records a document revision and keeps the read-only projection in sync.
    pub(super) fn settings_mutated(&mut self) {
        self.state.mark_dirty();
        self.schedule_save();
        self.push_settings_state();
    }

    pub(super) fn settings_toast(&self, text: &str) {
        if let Some(h) = &self.settings {
            h.notify(text, false);
        }
    }

    /// A queued write is not a saved workspace. Report the actual primary commit.
    fn settings_commit(&mut self, success: &str) {
        if !self.state.is_dirty() && self.state.committed_revision().is_some() {
            self.settings_toast(success);
        } else {
            self.save_notice = Some((self.state.document_stamp(), success.to_string()));
            self.request_save();
        }
        self.push_settings_state();
    }

    pub(super) fn settings_error(&self, text: &str) {
        if let Some(h) = &self.settings {
            h.notify(text, true);
        }
    }

    pub(super) fn handle_settings(&mut self, cmd: SettingsCmd) {
        match cmd {
            SettingsCmd::OpenSettings => self.open_settings(),
            SettingsCmd::OpenOptionsForFence(fence) => self.open_fence_options(fence),
            SettingsCmd::SettingsClosed { source } => {
                if self.settings.as_ref().is_some_and(|h| h.source() == source) {
                    self.settings = None;
                    self.settings_session.close();
                }
            }
            SettingsCmd::SettingsRequest { source, request } => {
                if self
                    .settings
                    .as_ref()
                    .is_some_and(|host| host.source() == source && host.is_alive())
                {
                    self.on_settings_request(*request);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::SettingsDispatchGuard;
    use std::cell::Cell;
    use std::rc::Rc;

    #[test]
    fn dispatch_gate_restores_outer_scope() {
        let flag = Rc::new(Cell::new(false));
        {
            let _outer = SettingsDispatchGuard::new(flag.clone());
            assert!(flag.get());
            {
                let _inner = SettingsDispatchGuard::new(flag.clone());
                assert!(flag.get());
            }
            assert!(flag.get());
        }
        assert!(!flag.get());
    }

    #[test]
    fn dispatch_gate_resets_during_unwind() {
        let flag = Rc::new(Cell::new(false));
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _dispatch = SettingsDispatchGuard::new(flag.clone());
            panic!("synthetic command failure");
        }));
        assert!(result.is_err());
        assert!(!flag.get());
    }
}
