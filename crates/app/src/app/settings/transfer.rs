//! Workspace config adoption, reconciliation, import, export, and backup restore.

use crate::app::App;
use pecofence_platform::shell;
use std::path::Path;

impl App {
    /// Replaces the configuration wholesale (import / backup) and rebuilds everything.
    fn adopt_config(&mut self, mut cfg: pecofence_core::Config, what: &str) -> Result<(), String> {
        self.end_peek_now();
        let old_settings = self.state.config.settings.clone();
        if !self.state.config.layouts.is_empty() {
            cfg.snapshots.push(pecofence_core::Snapshot {
                id: uuid::Uuid::new_v4(),
                name: pecofence_core::i18n::format("{0}前", &[what.to_string()]),
                ts: pecofence_core::now_unix(),
                layouts: self.state.config.layouts.clone(),
                appearance: Some(pecofence_core::WorkspaceAppearance::capture(
                    &self.state.config.settings,
                )),
            });
            while cfg.snapshots.len() > pecofence_core::MAX_SNAPSHOTS {
                cfg.snapshots.remove(0);
            }
        }
        self.state.replace_config(cfg)?;
        self.reconcile_adopted_workspace(old_settings);
        self.settings_commit(&pecofence_core::i18n::format("已{0}", &[what.to_string()]));
        Ok(())
    }

    /// Reset, import and recovery reconcile through one path. Capture prior settings
    /// before replacing the document, rather than temporarily restoring an old root.
    pub(super) fn reconcile_adopted_workspace(&mut self, old_settings: pecofence_core::Settings) {
        self.end_peek_now();
        if let Some(desk) = shell::user_desktop() {
            self.state.migrate_desktop_path(&desk);
        }
        // What the file (plus the desktop-path migration) wants the settings to be.
        let new_settings = self.state.config.settings.clone();
        self.sync_desktop_if_available("config adopted");
        if self.state.save_allowed {
            self.state.ensure_layout();
            self.sync_layout_windows(false);
            self.refresh_all();
        }
        // Re-apply the settings through the diff path so the anchor / Run-key side effects
        // (hide_real_icons, quick_hide.enabled, show_desktop, autostart) and the ctx.behavior
        // cells update exactly as if the user had changed them on the page.
        self.apply_settings_from(old_settings, new_settings, true);
        self.apply_desktop_icons_hidden(self.state.config.settings.hide_real_icons);
        // apply_settings only refreshes on a visual / icon diff; a wholesale swap (per-fence
        // tint, layouts) needs these regardless.
        self.sync_peek_hotkey();
        self.sync_ci_hotkey();
        self.apply_icon_variant();
        self.refresh_visuals(true);
        self.push_settings_state();
    }

    /// Layout/appearance edits do not re-run routing or rewrite startup integrations.
    pub(super) fn reconcile_layout_presentation(&mut self, old_settings: pecofence_core::Settings) {
        self.end_peek_now();
        let new_settings = self.state.config.settings.clone();
        self.apply_settings_from(old_settings, new_settings, false);
        if self.state.save_allowed {
            self.state.ensure_layout();
            self.sync_layout_windows(false);
            self.refresh_all();
        }
        self.refresh_portals();
        self.refresh_visuals(true);
        self.push_settings_state();
    }

    pub(super) fn export_config(&mut self) -> Result<bool, String> {
        let owner = self.settings.as_ref().and_then(|h| h.hwnd());
        let name = format!(
            "pecofence-{}.json",
            pecofence_core::config_store::today_yyyy_mm_dd()
        );
        let path = pecofence_platform::filedialog::save_json(
            owner,
            pecofence_core::i18n::text("导出 PecoFence 配置"),
            &name,
        )
        .map_err(|e| e.to_string())?;
        let Some(path) = path else {
            return Ok(false);
        };
        pecofence_core::ConfigStore::export_to(&self.state.config, &path)
            .map_err(|e| e.to_string())?;
        self.settings_toast(&pecofence_core::i18n::format(
            "已导出到 {0}",
            &[format!("{}", path.display())],
        ));
        Ok(true)
    }

    pub(super) fn import_config(&mut self) -> Result<bool, String> {
        let owner = self.settings.as_ref().and_then(|h| h.hwnd());
        let path = pecofence_platform::filedialog::open_json(
            owner,
            pecofence_core::i18n::text("导入 PecoFence 配置"),
        )
        .map_err(|e| e.to_string())?;
        let Some(path) = path else {
            return Ok(false);
        };
        self.restore_from_file(&path, pecofence_core::i18n::text("导入配置"))?;
        Ok(true)
    }

    pub(super) fn restore_from_file(&mut self, path: &Path, what: &str) -> Result<(), String> {
        let cfg = pecofence_core::ConfigStore::parse_file(path)?;
        self.adopt_config(cfg, what)
    }
}
