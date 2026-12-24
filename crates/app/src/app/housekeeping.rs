//! Periodic housekeeping and plugin panel event delivery.

use super::{App, TIMER_PLUGIN_RETRY};
use pecofence_core::ContainerId;
use pecofence_platform::os::memstats::{GuiResourceCounts, MemoryStats, SystemMemoryStats};
use pecofence_platform::shell;
use pecofence_platform::window;
use std::cell::Cell;
use std::time::{Duration, Instant};

const MEMORY_HEARTBEAT_INTERVAL: Duration = Duration::from_secs(60);
const MEMORY_COMMIT_WARN_PERCENT: f64 = 85.0;
const MEMORY_COMMIT_RECOVER_PERCENT: f64 = 80.0;
const MEMORY_LOAD_WARN_PERCENT: u32 = 90;
const MEMORY_LOAD_RECOVER_PERCENT: u32 = 85;
const GUI_HANDLE_WARN_COUNT: u32 = 8000;
const GUI_HANDLE_RECOVER_COUNT: u32 = 6000;
const PROCESS_HIGH_WS_MB: f64 = 512.0;

thread_local! {
    static LAST_MEMORY_HEARTBEAT: Cell<Option<Instant>> = const { Cell::new(None) };
    static MEMORY_PRESSURE_HIGH: Cell<bool> = const { Cell::new(false) };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PressureTransition {
    EnteredHigh,
    Cleared,
    Steady,
}

#[derive(Clone, Copy, Debug, Default)]
struct PressureSample {
    commit_pct: Option<f64>,
    memory_load_pct: Option<u32>,
    gdi_handles: Option<u32>,
    user_handles: Option<u32>,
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

fn fmt_u32(v: Option<u32>) -> String {
    match v {
        Some(n) => n.to_string(),
        None => "n/a".to_string(),
    }
}

fn enters_high_pressure(sample: PressureSample) -> bool {
    sample
        .commit_pct
        .is_some_and(|pct| pct >= MEMORY_COMMIT_WARN_PERCENT)
        || sample
            .memory_load_pct
            .is_some_and(|pct| pct >= MEMORY_LOAD_WARN_PERCENT)
        || sample
            .gdi_handles
            .is_some_and(|count| count >= GUI_HANDLE_WARN_COUNT)
        || sample
            .user_handles
            .is_some_and(|count| count >= GUI_HANDLE_WARN_COUNT)
}

fn clears_high_pressure(sample: PressureSample) -> bool {
    sample
        .commit_pct
        .is_none_or(|pct| pct < MEMORY_COMMIT_RECOVER_PERCENT)
        && sample
            .memory_load_pct
            .is_none_or(|pct| pct < MEMORY_LOAD_RECOVER_PERCENT)
        && sample
            .gdi_handles
            .is_none_or(|count| count < GUI_HANDLE_RECOVER_COUNT)
        && sample
            .user_handles
            .is_none_or(|count| count < GUI_HANDLE_RECOVER_COUNT)
}

fn step_pressure_state(in_high: bool, sample: PressureSample) -> (bool, PressureTransition) {
    if !in_high && enters_high_pressure(sample) {
        (true, PressureTransition::EnteredHigh)
    } else if in_high && clears_high_pressure(sample) {
        (false, PressureTransition::Cleared)
    } else {
        (in_high, PressureTransition::Steady)
    }
}

fn pressure_attribution(private_ws_mb: Option<f64>) -> &'static str {
    if private_ws_mb.is_some_and(|mb| mb >= PROCESS_HIGH_WS_MB) {
        "process_high"
    } else {
        "host_pressure"
    }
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
    let gui = GuiResourceCounts::current();
    if proc_mem.is_none() && sys_mem.is_none() && gui.is_none() {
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
    let gdi_handles = gui.map(|g| g.gdi_handles);
    let user_handles = gui.map(|g| g.user_handles);

    let sample = PressureSample {
        commit_pct,
        memory_load_pct,
        gdi_handles,
        user_handles,
    };
    let transition = MEMORY_PRESSURE_HIGH.with(|flag| {
        let (next, transition) = step_pressure_state(flag.get(), sample);
        flag.set(next);
        transition
    });

    match transition {
        PressureTransition::EnteredHigh => {
            let attribution = pressure_attribution(private_ws_mb);
            let impact = if attribution == "process_high" {
                "possible UI jank, save delays, or allocation failure"
            } else {
                "host paging or resource exhaustion may slow rendering and saves"
            };
            let next = if attribution == "process_high" {
                "inspect PecoFence memory/handle growth and restart if elevated"
            } else {
                "free host memory/handles or close competing apps"
            };
            tracing::warn!(
                private_ws_mb = %fmt_mb(private_ws_mb),
                working_set_mb = %fmt_mb(working_set_mb),
                private_commit_mb = %fmt_mb(private_commit_mb),
                shared_commit_mb = %fmt_mb(shared_commit_mb),
                memory_load_pct = %fmt_u32(memory_load_pct),
                commit_pct = %fmt_mb(commit_pct),
                commit_used_mb = %fmt_mb(commit_used_mb),
                commit_limit_mb = %fmt_mb(commit_limit_mb),
                gdi_handles = %fmt_u32(gdi_handles),
                user_handles = %fmt_u32(user_handles),
                attribution,
                impact,
                next,
                "memory heartbeat: high system memory pressure"
            );
        }
        PressureTransition::Cleared => {
            tracing::info!(
                private_ws_mb = %fmt_mb(private_ws_mb),
                working_set_mb = %fmt_mb(working_set_mb),
                private_commit_mb = %fmt_mb(private_commit_mb),
                shared_commit_mb = %fmt_mb(shared_commit_mb),
                memory_load_pct = %fmt_u32(memory_load_pct),
                commit_pct = %fmt_mb(commit_pct),
                commit_used_mb = %fmt_mb(commit_used_mb),
                commit_limit_mb = %fmt_mb(commit_limit_mb),
                gdi_handles = %fmt_u32(gdi_handles),
                user_handles = %fmt_u32(user_handles),
                "memory heartbeat: pressure cleared"
            );
        }
        PressureTransition::Steady => {
            tracing::debug!(
                private_ws_mb = %fmt_mb(private_ws_mb),
                working_set_mb = %fmt_mb(working_set_mb),
                private_commit_mb = %fmt_mb(private_commit_mb),
                shared_commit_mb = %fmt_mb(shared_commit_mb),
                memory_load_pct = %fmt_u32(memory_load_pct),
                commit_pct = %fmt_mb(commit_pct),
                commit_used_mb = %fmt_mb(commit_used_mb),
                commit_limit_mb = %fmt_mb(commit_limit_mb),
                gdi_handles = %fmt_u32(gdi_handles),
                user_handles = %fmt_u32(user_handles),
                "memory heartbeat"
            );
        }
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
    fn formats_u32_fields_without_option_wrapper() {
        assert_eq!(fmt_u32(Some(93)), "93");
        assert_eq!(fmt_u32(Some(0)), "0");
        assert_eq!(fmt_u32(None), "n/a");
    }

    #[test]
    fn pressure_hysteresis_transitions_once_per_edge() {
        let normal = PressureSample {
            commit_pct: Some(70.0),
            memory_load_pct: Some(75),
            gdi_handles: Some(500),
            user_handles: Some(400),
        };
        let high_commit = PressureSample {
            commit_pct: Some(85.0),
            ..normal
        };
        let hysteresis_band = PressureSample {
            commit_pct: Some(82.0),
            memory_load_pct: Some(87),
            gdi_handles: Some(6500),
            user_handles: Some(6500),
        };
        let below_recover = PressureSample {
            commit_pct: Some(79.9),
            memory_load_pct: Some(84),
            gdi_handles: Some(5999),
            user_handles: Some(5999),
        };

        assert_eq!(
            step_pressure_state(false, normal),
            (false, PressureTransition::Steady)
        );
        assert_eq!(
            step_pressure_state(false, high_commit),
            (true, PressureTransition::EnteredHigh)
        );
        // Steady-state repeat while high stays quiet.
        assert_eq!(
            step_pressure_state(true, high_commit),
            (true, PressureTransition::Steady)
        );
        // Inside hysteresis band does not clear high pressure.
        assert_eq!(
            step_pressure_state(true, hysteresis_band),
            (true, PressureTransition::Steady)
        );
        // Below all recovery thresholds clears once.
        assert_eq!(
            step_pressure_state(true, below_recover),
            (false, PressureTransition::Cleared)
        );
        // Repeat while normal stays steady.
        assert_eq!(
            step_pressure_state(false, below_recover),
            (false, PressureTransition::Steady)
        );
    }

    #[test]
    fn pressure_triggers_on_any_threshold_and_requires_all_to_clear() {
        let base = PressureSample {
            commit_pct: Some(50.0),
            memory_load_pct: Some(50),
            gdi_handles: Some(100),
            user_handles: Some(100),
        };
        assert!(enters_high_pressure(PressureSample {
            memory_load_pct: Some(90),
            ..base
        }));
        assert!(enters_high_pressure(PressureSample {
            gdi_handles: Some(8000),
            ..base
        }));
        assert!(enters_high_pressure(PressureSample {
            user_handles: Some(8000),
            ..base
        }));
        assert!(!enters_high_pressure(PressureSample {
            commit_pct: Some(84.9),
            memory_load_pct: Some(89),
            gdi_handles: Some(7999),
            user_handles: Some(7999),
        }));
        assert!(!enters_high_pressure(PressureSample::default()));

        assert!(clears_high_pressure(PressureSample {
            commit_pct: Some(79.9),
            memory_load_pct: Some(84),
            gdi_handles: Some(5999),
            user_handles: Some(5999),
        }));
        assert!(!clears_high_pressure(PressureSample {
            commit_pct: Some(80.0),
            ..base
        }));
        assert!(!clears_high_pressure(PressureSample {
            memory_load_pct: Some(85),
            ..base
        }));
        assert!(!clears_high_pressure(PressureSample {
            gdi_handles: Some(6000),
            ..base
        }));
        assert!(!clears_high_pressure(PressureSample {
            user_handles: Some(6000),
            ..base
        }));
    }

    #[test]
    fn attribution_distinguishes_process_high_from_host_pressure() {
        assert_eq!(pressure_attribution(Some(512.0)), "process_high");
        assert_eq!(pressure_attribution(Some(768.5)), "process_high");
        assert_eq!(pressure_attribution(Some(511.9)), "host_pressure");
        assert_eq!(pressure_attribution(None), "host_pressure");
    }
}
