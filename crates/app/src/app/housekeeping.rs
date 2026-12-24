//! Periodic housekeeping and plugin panel event delivery.

use super::{App, TIMER_PLUGIN_RETRY};
use pecofence_core::ContainerId;
use pecofence_platform::os::memstats::{MemoryStats, SystemMemoryStats};
use pecofence_platform::shell;
use pecofence_platform::window;
use std::cell::Cell;
use std::time::{Duration, Instant};

const MEMORY_HEARTBEAT_INTERVAL: Duration = Duration::from_secs(60);
const MEMORY_COMMIT_WARN_PERCENT: f64 = 85.0;
const MEMORY_LOAD_WARN_PERCENT: u32 = 90;

thread_local! {
    static LAST_MEMORY_HEARTBEAT: Cell<Option<Instant>> = const { Cell::new(None) };
}

fn heartbeat_due(last: Option<Instant>, now: Instant) -> bool {
    last.is_none_or(|prev| now.saturating_duration_since(prev) >= MEMORY_HEARTBEAT_INTERVAL)
}

fn fmt_mb(v: Option<f64>) -> String {
    match v {
        Some(n) => format!("{n:.1}"),
        None => "n/a".to_string(),
    }
}

fn memory_pressure_high(sys: &SystemMemoryStats) -> bool {
    sys.memory_load_percent >= MEMORY_LOAD_WARN_PERCENT
        || sys
            .commit_percent()
            .is_some_and(|pct| pct >= MEMORY_COMMIT_WARN_PERCENT)
}

fn maybe_log_memory_heartbeat() {
    let now = Instant::now();
    let due = LAST_MEMORY_HEARTBEAT.with(|slot| {
        if heartbeat_due(slot.get(), now) {
            slot.set(Some(now));
            true
        } else {
            false
        }
    });
    if !due {
        return;
    }

    let proc_mem = MemoryStats::current().ok();
    let sys_mem = SystemMemoryStats::current();
    if proc_mem.is_none() && sys_mem.is_none() {
        return;
    }

    const MB: f64 = 1024.0 * 1024.0;
    let private_ws_mb = proc_mem.map(|m| m.private_working_set as f64 / MB);
    let working_set_mb = proc_mem.map(|m| m.working_set as f64 / MB);
    let private_commit_mb = proc_mem.map(|m| m.private_commit as f64 / MB);
    let shared_commit_mb = proc_mem.map(|m| m.shared_commit as f64 / MB);
    let memory_load_pct = sys_mem.map(|s| s.memory_load_percent);
    let commit_pct = sys_mem.and_then(|s| s.commit_percent());
    let commit_used_mb = sys_mem.map(|s| s.commit_used_bytes() as f64 / MB);
    let commit_limit_mb = sys_mem.map(|s| s.total_page_file_bytes as f64 / MB);

    if sys_mem.as_ref().is_some_and(memory_pressure_high) {
        tracing::warn!(
            private_ws_mb = %fmt_mb(private_ws_mb),
            working_set_mb = %fmt_mb(working_set_mb),
            private_commit_mb = %fmt_mb(private_commit_mb),
            shared_commit_mb = %fmt_mb(shared_commit_mb),
            ?memory_load_pct,
            commit_pct = %fmt_mb(commit_pct),
            commit_used_mb = %fmt_mb(commit_used_mb),
            commit_limit_mb = %fmt_mb(commit_limit_mb),
            "memory heartbeat: high system memory pressure"
        );
    } else {
        tracing::debug!(
            private_ws_mb = %fmt_mb(private_ws_mb),
            working_set_mb = %fmt_mb(working_set_mb),
            private_commit_mb = %fmt_mb(private_commit_mb),
            shared_commit_mb = %fmt_mb(shared_commit_mb),
            ?memory_load_pct,
            commit_pct = %fmt_mb(commit_pct),
            commit_used_mb = %fmt_mb(commit_used_mb),
            commit_limit_mb = %fmt_mb(commit_limit_mb),
            "memory heartbeat"
        );
    }
}

impl App {
    pub(super) fn housekeeping(&mut self) {
        maybe_log_memory_heartbeat();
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
        if !changed_dpi.is_empty() {
            tracing::info!(
                count = changed_dpi.len(),
                "dpi change detected; snapping columns"
            );
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heartbeat_rate_limits_to_60_seconds() {
        let t0 = Instant::now();
        assert!(heartbeat_due(None, t0));
        assert!(!heartbeat_due(Some(t0), t0));
        assert!(!heartbeat_due(Some(t0), t0 + Duration::from_secs(59)));
        assert!(heartbeat_due(Some(t0), t0 + Duration::from_secs(60)));
        assert!(heartbeat_due(Some(t0), t0 + Duration::from_secs(120)));
    }

    #[test]
    fn formats_mb_fields_to_one_decimal_place() {
        assert_eq!(fmt_mb(Some(49.1640625)), "49.2");
        assert_eq!(fmt_mb(Some(80.33941937089581)), "80.3");
        assert_eq!(fmt_mb(None), "n/a");
    }

    #[test]
    fn memory_pressure_thresholds_match_policy() {
        let normal = SystemMemoryStats {
            memory_load_percent: 89,
            total_page_file_bytes: 1000,
            avail_page_file_bytes: 151, // 84.9%
            ..Default::default()
        };
        assert!(!memory_pressure_high(&normal));

        let high_commit = SystemMemoryStats {
            memory_load_percent: 50,
            total_page_file_bytes: 1000,
            avail_page_file_bytes: 150, // 85.0%
            ..Default::default()
        };
        assert!(memory_pressure_high(&high_commit));

        let high_load = SystemMemoryStats {
            memory_load_percent: 90,
            total_page_file_bytes: 1000,
            avail_page_file_bytes: 900, // 10.0%
            ..Default::default()
        };
        assert!(memory_pressure_high(&high_load));

        let zero_page_file = SystemMemoryStats {
            memory_load_percent: 50,
            ..Default::default()
        };
        assert!(!memory_pressure_high(&zero_page_file));
    }
}
