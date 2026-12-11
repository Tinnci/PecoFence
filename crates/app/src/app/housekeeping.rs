//! Periodic housekeeping and plugin panel event delivery.

use super::{App, TIMER_PLUGIN_RETRY};
use pecofence_core::ContainerId;
use pecofence_platform::shell;
use pecofence_platform::window;
use std::time::{Duration, Instant};

impl App {
    pub(super) fn housekeeping(&mut self) {
        if !self.mutations_allowed() {
            return;
        }
        self.check_cut_clipboard();
        if self.state.is_dirty() && self.state.persistence_issue.is_none() {
            self.request_save();
        }
        // While the special desktop items are shown, re-read them once a minute as well: a
        // change in Windows' own "Desktop icon settings" leaves no folder event behind, and the
        // shell notification channel may be unavailable.
        let special_items_shown = self.state.config.settings.hide_real_icons && !self.no_hide_icons;
        if (self.desktop_unavailable && shell::desktop_available()) || special_items_shown {
            let report = self.sync_desktop_if_available("housekeeping");
            if report.changed() {
                self.refresh_all();
                self.schedule_save();
                self.push_workspace_summary();
            }
        }
        // Rules with an idle-days condition depend on the clock, not on desktop events: while
        // automatic filing is on, re-run the rules on the first tick and then hourly.
        let idle_rules_due = {
            let rules = &self.state.config.rules;
            rules.keep_updated
                && rules.has_idle_rules()
                && !self.desktop_unavailable
                && self
                    .idle_rules_checked
                    .is_none_or(|t| t.elapsed() >= Duration::from_secs(3600))
        };
        if idle_rules_due {
            self.idle_rules_checked = Some(Instant::now());
            let entries = shell::enumerate_desktop();
            let moved = self.state.apply_idle_rules(&entries);
            if moved > 0 {
                tracing::info!(moved, "idle-days rules re-applied");
                self.refresh_all();
                self.schedule_save();
            }
        }
        let changed_dpi: Vec<ContainerId> = self
            .fences
            .iter()
            .filter_map(|(&id, window)| window.check_dpi().then_some(id))
            .collect();
        // Ordinary housekeeping must preserve a tabbed window's shared geometry.
        for id in changed_dpi {
            self.apply_column_snap(id);
        }
        // Startup hide that kept failing: converge to the same end state as apply_settings
        // (setting reflects reality, user is told) instead of silently showing the toggle on.
        if self.state.config.settings.hide_real_icons {
            let gave_up = self
                .anchor
                .borrow()
                .as_ref()
                .is_some_and(|a| a.hide_desktop_icons_gave_up());
            if gave_up {
                if let Some(a) = self.anchor.borrow_mut().as_mut() {
                    a.cancel_pending_hide();
                }
                tracing::warn!(
                    "hiding desktop icons kept failing after startup; turning the setting off"
                );
                self.state.config.settings.hide_real_icons = false;
                self.settings_mutated();
                self.desktop_icons_setting_changed();
                if let Some(t) = &self.tray {
                    t.show_info(
                        "PecoFence",
                        pecofence_core::i18n::text("无法隐藏桌面图标，请稍后再试。"),
                        true,
                    );
                }
            }
        }
    }

    pub(super) fn process_panel_events(&mut self) {
        for (key, update) in self.panel_manager.borrow_mut().poll() {
            self.pending_panel_updates
                .entry(key)
                .or_default()
                .merge(update);
        }
        if self.pending_panel_updates.is_empty() {
            return;
        }
        // First-party events (monitor snapshots, open requests) are handled here, outside any
        // panel borrow, and may add context updates that the pass below then applies.
        let mut events = Vec::new();
        for update in self.pending_panel_updates.values_mut() {
            update.commands.retain(|command| match command {
                pecofence_plugin_api::HostCommand::AppEvent { topic, json } => {
                    events.push((topic.clone(), json.clone()));
                    false
                }
                _ => true,
            });
        }
        for (topic, json) in events {
            self.ci_app_event(&topic, &json);
        }
        let mut borrowed_view = false;
        self.pending_panel_updates.retain(|key, update| {
            let mut retry = false;
            for window in self.fences.values() {
                let applied = match window.try_panel() {
                    Err(_) => None,
                    Ok(None) => Some(false),
                    Ok(Some(panel)) => panel.try_apply_panel_update(*key, update),
                };
                match applied {
                    Some(true) => return false,
                    Some(false) => {}
                    None => retry = true,
                }
            }
            borrowed_view |= retry;
            retry
        });
        if borrowed_view {
            window::set_timer(self.control.hwnd(), TIMER_PLUGIN_RETRY, 50);
        }
    }
}
