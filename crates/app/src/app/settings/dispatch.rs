//! Settings protocol admission and typed `SettingsCommand` execution.

use super::SettingsDispatchGuard;
use crate::app::App;
use pecofence_core::persistence::Closing;
use pecofence_core::settings_protocol::{Action, Admission, Rejection, Request, SettingsCommand};
use pecofence_platform::shell;

impl App {
    pub(in crate::app) fn on_settings_request(&mut self, request: Request) {
        let old_language = pecofence_core::i18n::language();
        let result = match self.settings_session.admit(
            &request,
            self.state.document_stamp(),
            self.mutations_allowed(),
        ) {
            Admission::Replay(receipt) => {
                if let Some(host) = &self.settings {
                    host.decision(receipt);
                }
                self.push_settings_state();
                return;
            }
            Admission::Reject(reason) => Err(reason),
            Admission::Apply => {
                let _dispatch = SettingsDispatchGuard::new(self.settings_dispatching.clone());
                self.apply_settings_command(request.command.clone())
            }
        };
        let (rejected, cancelled) = match result {
            Ok(cancelled) => (None, cancelled),
            Err(reason) => (Some(reason), false),
        };
        let receipt =
            self.settings_session
                .record(request, self.state.document_stamp(), rejected, cancelled);
        if let Some(host) = &self.settings {
            host.decision(receipt);
        }
        self.push_settings_state();
        if old_language != pecofence_core::i18n::language()
            && let Some(host) = &self.settings
        {
            host.update_language();
        }
    }

    /// The same typed use cases serve native controls and opt-in test intents.
    /// Success means the command was applied, not that a deferred write already committed.
    pub(in crate::app) fn apply_settings_command(
        &mut self,
        command: SettingsCommand,
    ) -> Result<bool, Rejection> {
        if self.persistence.closing() != Closing::Open
            && !matches!(
                &command,
                SettingsCommand::Action {
                    action: Action::CancelClose
                }
            )
        {
            return Err(Rejection::ReadOnly);
        }
        if !self.state.save_allowed && !command.permitted_read_only() {
            return Err(Rejection::ReadOnly);
        }
        match command {
            SettingsCommand::SetSetting { change } => {
                if matches!(
                    change,
                    pecofence_core::settings_protocol::SettingChange::Autostart(_)
                ) && pecofence_platform::process::is_packaged()
                {
                    // Windows owns the MSIX startup task. A handoff to Windows
                    // Settings is not proof that the requested switch changed.
                    self.shell_port
                        .open(std::path::Path::new("ms-settings:startupapps"), None, None)
                        .map_err(|e| Rejection::Backend(e.to_string()))?;
                    return Err(Rejection::Backend(
                        pecofence_core::i18n::text(
                            "MSIX 启动由 Windows 管理，请在“启动应用”中更改。",
                        )
                        .into(),
                    ));
                }
                let mut candidate = self.state.config.clone();
                change
                    .apply(&mut candidate.settings)
                    .map_err(Rejection::Invalid)?;
                candidate.validate().map_err(Rejection::Invalid)?;
                let expected = candidate.settings.clone();
                self.apply_settings(candidate.settings);
                if self.state.config.settings != expected {
                    return Err(Rejection::Backend("setting could not be applied".into()));
                }
            }
            SettingsCommand::SetContent {
                content_id,
                container_id,
                change,
            } => {
                self.apply_content_change(content_id, container_id, change)
                    .map_err(Rejection::Invalid)?;
            }
            SettingsCommand::SetContainer {
                content_id,
                container_id,
                change,
            } => {
                self.apply_container_change(content_id, container_id, change)
                    .map_err(Rejection::Invalid)?;
            }
            SettingsCommand::Rule { change } => {
                if change
                    .apply(&mut self.state.config)
                    .map_err(Rejection::Invalid)?
                {
                    self.state.mark_dirty();
                    self.schedule_save();
                }
            }
            SettingsCommand::Action { action } => {
                action.validate().map_err(Rejection::Invalid)?;
                match action {
                    Action::ApplyDefaultPreset { operation, .. } => {
                        let old = self.state.config.settings.clone();
                        self.state
                            .apply_default_preset(
                                operation,
                                self.ctx.behavior.text_scale.get(),
                                self.ctx.chrome.label_line_h(),
                            )
                            .map_err(Rejection::Invalid)?;
                        self.reconcile_layout_presentation(old);
                        self.settings_commit(pecofence_core::i18n::text(
                            "已应用默认模板，原有内容已保留。",
                        ));
                    }
                    Action::RetrySave => self.request_save(),
                    Action::CancelClose => {
                        if !matches!(
                            self.persistence.closing(),
                            Closing::Waiting | Closing::Failed
                        ) {
                            return Err(Rejection::Invalid(
                                "application is not waiting to close".into(),
                            ));
                        }
                        self.cancel_document_close();
                    }
                    Action::ApplyRules => {
                        let entries = shell::enumerate_desktop();
                        let moved = self.state.apply_rules_all(&entries);
                        self.refresh_all();
                        self.schedule_save();
                        self.settings_toast(&pecofence_core::i18n::format(
                            "已按规则整理 {0} 个项目",
                            &[moved.to_string()],
                        ));
                    }
                    Action::AddTemplate { template } => self.add_template(
                        pecofence_core::rules::Template::parse(&template)
                            .ok_or_else(|| Rejection::Invalid("unknown template".into()))?,
                    ),
                    Action::OpenConfigFolder => {
                        let path = self.state.config_path();
                        let directory = path.parent().ok_or_else(|| {
                            Rejection::Invalid("workspace has no parent directory".into())
                        })?;
                        std::process::Command::new("explorer.exe")
                            .arg(directory)
                            .spawn()
                            .map_err(|e| Rejection::Backend(e.to_string()))?;
                    }
                    Action::SaveSnapshot { name } => {
                        self.state.save_snapshot(&name);
                        self.settings_commit(pecofence_core::i18n::text("已保存快照"));
                    }
                    Action::RestoreSnapshot { id } => {
                        let old_settings = self.state.config.settings.clone();
                        if !self
                            .state
                            .restore_snapshot_with_backup(id, pecofence_core::i18n::text("恢复前"))
                        {
                            return Err(Rejection::Invalid("snapshot not found".into()));
                        }
                        self.reconcile_layout_presentation(old_settings);
                        self.settings_commit(pecofence_core::i18n::text("已恢复快照"));
                    }
                    Action::DeleteSnapshot { id } => {
                        if !self.state.delete_snapshot(id) {
                            return Err(Rejection::Invalid("snapshot not found".into()));
                        }
                        self.schedule_save();
                    }
                    Action::SwapMonitors { first, second } => {
                        let monitors = self.monitor_labels();
                        if !monitors.iter().any(|(id, _)| id == &first)
                            || !monitors.iter().any(|(id, _)| id == &second)
                        {
                            return Err(Rejection::Invalid("monitor not found".into()));
                        }
                        self.swap_monitors(&first, &second);
                    }
                    Action::ExportConfig => {
                        if !self.state.save_allowed && self.state.recovered_from.is_none() {
                            return Err(Rejection::ReadOnly);
                        }
                        return self
                            .export_config()
                            .map(|completed| !completed)
                            .map_err(Rejection::Backend);
                    }
                    Action::NewWorkspace { .. } => {
                        let old = self.state.config.settings.clone();
                        self.state.reset_workspace().map_err(Rejection::Invalid)?;
                        self.state.reflow_initial_defaults(
                            self.ctx.behavior.text_scale.get(),
                            self.ctx.chrome.label_line_h(),
                        );
                        self.reconcile_adopted_workspace(old);
                        self.settings_commit(pecofence_core::i18n::text("已保存新工作区。"));
                    }
                    Action::AcceptRecovery { .. } => {
                        let old = self.state.config.settings.clone();
                        self.state.accept_recovery().map_err(Rejection::Invalid)?;
                        self.reconcile_adopted_workspace(old);
                        self.settings_commit(pecofence_core::i18n::text("已保存恢复的工作区。"));
                    }
                    Action::ImportConfig { .. } => {
                        return self
                            .import_config()
                            .map(|completed| !completed)
                            .map_err(Rejection::Backend);
                    }
                    Action::RestoreBackup { path, .. } => {
                        if !self.state.backup_files().contains(&path) {
                            return Err(Rejection::Invalid(
                                "backup is not in this workspace".into(),
                            ));
                        }
                        self.restore_from_file(&path, pecofence_core::i18n::text("恢复备份"))
                            .map_err(Rejection::Backend)?;
                    }
                    Action::RepairIcons => self
                        .set_desktop_icons_hidden(false)
                        .map_err(Rejection::Backend)?,
                    Action::HideDesktopIcons => self
                        .set_desktop_icons_hidden(true)
                        .map_err(Rejection::Backend)?,
                }
            }
        }
        Ok(false)
    }
}
