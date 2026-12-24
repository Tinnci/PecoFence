//! Periodic housekeeping and plugin panel event delivery.

use super::{App, TIMER_PLUGIN_RETRY};
use pecofence_core::ContainerId;
use pecofence_platform::os::memstats::{
    GuiResourceCounts, MemoryStats, ProcessPerfStats, SystemMemoryStats,
};
use pecofence_platform::shell;
use pecofence_platform::window;
use std::cell::Cell;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::Path;
use std::time::{Duration, Instant};

const MEMORY_HEARTBEAT_INTERVAL: Duration = Duration::from_secs(60);
const MEMORY_COMMIT_WARN_PERCENT: f64 = 85.0;
const MEMORY_COMMIT_RECOVER_PERCENT: f64 = 80.0;
const MEMORY_LOAD_WARN_PERCENT: u32 = 90;
const MEMORY_LOAD_RECOVER_PERCENT: u32 = 85;
const GUI_HANDLE_WARN_COUNT: u32 = 8000;
const GUI_HANDLE_RECOVER_COUNT: u32 = 6000;
const PROCESS_HIGH_WS_MB: f64 = 512.0;
const HEARTBEAT_BASELINE_INTERVAL: u64 = 15;
const GROWTH_STREAK_THRESHOLD: u32 = 5;
const COMMIT_GROWTH_WARN_MB: f64 = 25.0;
const HANDLE_GROWTH_WARN_COUNT: u32 = 200;
const KERNEL_HANDLE_GROWTH_WARN_COUNT: u32 = 100;
const GROWTH_WARN_COOLDOWN_SAMPLES: u64 = 5;
const METRICS_FILE_NAME: &str = "pecofence.metrics.jsonl";
const METRICS_PREVIOUS_FILE_NAME: &str = "pecofence.metrics.previous.jsonl";
const METRICS_MAX_BYTES: u64 = 1024 * 1024;

thread_local! {
    static LAST_MEMORY_HEARTBEAT: Cell<Option<Instant>> = const { Cell::new(None) };
    static MEMORY_PRESSURE_HIGH: Cell<bool> = const { Cell::new(false) };
    static HIGH_WATER: Cell<HighWaterState> = const { Cell::new(HighWaterState::new()) };
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(in crate::app) struct HighWaterSnapshot {
    pub peak_private_commit_mb: f64,
    pub peak_private_ws_mb: f64,
    pub peak_gdi_handles: u32,
    pub peak_user_handles: u32,
    pub peak_kernel_handles: u32,
    pub samples: u64,
    pub commit_growth_streak: u32,
    pub handle_growth_streak: u32,
    pub kernel_handle_growth_streak: u32,
    pub last_kernel_handles: u32,
}

#[derive(Clone, Copy, Debug, Default)]
struct HighWaterState {
    peak_private_commit_mb: f64,
    peak_private_ws_mb: f64,
    peak_gdi_handles: u32,
    peak_user_handles: u32,
    peak_kernel_handles: u32,
    samples: u64,
    commit_growth_streak: u32,
    handle_growth_streak: u32,
    kernel_handle_growth_streak: u32,
    last_private_commit_mb: Option<f64>,
    last_total_handles: Option<u32>,
    prev_kernel_handles: Option<u32>,
    last_kernel_handles: u32,
    start_private_commit_mb: Option<f64>,
    start_total_handles: Option<u32>,
    last_growth_warn_sample: Option<u64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct HighWaterEvents {
    baseline_due: bool,
    emit_growth_warn: bool,
    commit_growth_mb: f64,
    handle_growth: u32,
    kernel_handle_growth: u32,
}

impl HighWaterState {
    const fn new() -> Self {
        Self {
            peak_private_commit_mb: 0.0,
            peak_private_ws_mb: 0.0,
            peak_gdi_handles: 0,
            peak_user_handles: 0,
            peak_kernel_handles: 0,
            samples: 0,
            commit_growth_streak: 0,
            handle_growth_streak: 0,
            kernel_handle_growth_streak: 0,
            last_private_commit_mb: None,
            last_total_handles: None,
            prev_kernel_handles: None,
            last_kernel_handles: 0,
            start_private_commit_mb: None,
            start_total_handles: None,
            last_growth_warn_sample: None,
        }
    }

    fn record(
        &mut self,
        private_commit_mb: Option<f64>,
        private_ws_mb: Option<f64>,
        gdi_handles: Option<u32>,
        user_handles: Option<u32>,
        kernel_handles: Option<u32>,
    ) -> HighWaterEvents {
        self.samples = self.samples.saturating_add(1);

        if let Some(mb) = private_commit_mb {
            self.peak_private_commit_mb = self.peak_private_commit_mb.max(mb);
            match self.last_private_commit_mb {
                Some(prev) if mb > prev => {
                    self.commit_growth_streak = self.commit_growth_streak.saturating_add(1);
                    self.start_private_commit_mb.get_or_insert(prev);
                }
                _ => {
                    self.commit_growth_streak = 0;
                    self.start_private_commit_mb = Some(mb);
                }
            }
            self.last_private_commit_mb = Some(mb);
        }
        if let Some(mb) = private_ws_mb {
            self.peak_private_ws_mb = self.peak_private_ws_mb.max(mb);
        }
        if let Some(gdi) = gdi_handles {
            self.peak_gdi_handles = self.peak_gdi_handles.max(gdi);
        }
        if let Some(user) = user_handles {
            self.peak_user_handles = self.peak_user_handles.max(user);
        }

        let total_handles = match (gdi_handles, user_handles) {
            (Some(g), Some(u)) => Some(g.saturating_add(u)),
            (Some(g), None) => Some(g),
            (None, Some(u)) => Some(u),
            (None, None) => None,
        };
        if let Some(total) = total_handles {
            match self.last_total_handles {
                Some(prev) if total > prev => {
                    self.handle_growth_streak = self.handle_growth_streak.saturating_add(1);
                    self.start_total_handles.get_or_insert(prev);
                }
                _ => {
                    self.handle_growth_streak = 0;
                    self.start_total_handles = Some(total);
                }
            }
            self.last_total_handles = Some(total);
        }

        if let Some(kernel) = kernel_handles {
            self.peak_kernel_handles = self.peak_kernel_handles.max(kernel);
            match self.prev_kernel_handles {
                Some(prev) if kernel > prev => {
                    if self.kernel_handle_growth_streak == 0 {
                        self.last_kernel_handles = prev;
                    }
                    self.kernel_handle_growth_streak =
                        self.kernel_handle_growth_streak.saturating_add(1);
                }
                _ => {
                    self.kernel_handle_growth_streak = 0;
                    self.last_kernel_handles = kernel;
                }
            }
            self.prev_kernel_handles = Some(kernel);
        }

        let commit_growth_mb = match (private_commit_mb, self.start_private_commit_mb) {
            (Some(curr), Some(start)) if self.commit_growth_streak > 0 => (curr - start).max(0.0),
            _ => 0.0,
        };
        let handle_growth = match (total_handles, self.start_total_handles) {
            (Some(curr), Some(start)) if self.handle_growth_streak > 0 => curr.saturating_sub(start),
            _ => 0,
        };
        let kernel_handle_growth = match kernel_handles {
            Some(curr) if self.kernel_handle_growth_streak > 0 => {
                curr.saturating_sub(self.last_kernel_handles)
            }
            _ => 0,
        };

        let sustained = (self.commit_growth_streak >= GROWTH_STREAK_THRESHOLD
            && commit_growth_mb >= COMMIT_GROWTH_WARN_MB)
            || (self.handle_growth_streak >= GROWTH_STREAK_THRESHOLD
                && handle_growth >= HANDLE_GROWTH_WARN_COUNT)
            || (self.kernel_handle_growth_streak >= GROWTH_STREAK_THRESHOLD
                && kernel_handle_growth >= KERNEL_HANDLE_GROWTH_WARN_COUNT);
        let cooldown_ok = self
            .last_growth_warn_sample
            .is_none_or(|prev| self.samples.saturating_sub(prev) >= GROWTH_WARN_COOLDOWN_SAMPLES);
        let emit_growth_warn = sustained && cooldown_ok;
        if emit_growth_warn {
            self.last_growth_warn_sample = Some(self.samples);
        }

        HighWaterEvents {
            baseline_due: self.samples.is_multiple_of(HEARTBEAT_BASELINE_INTERVAL),
            emit_growth_warn,
            commit_growth_mb,
            handle_growth,
            kernel_handle_growth,
        }
    }

    fn snapshot(&self) -> HighWaterSnapshot {
        HighWaterSnapshot {
            peak_private_commit_mb: self.peak_private_commit_mb,
            peak_private_ws_mb: self.peak_private_ws_mb,
            peak_gdi_handles: self.peak_gdi_handles,
            peak_user_handles: self.peak_user_handles,
            peak_kernel_handles: self.peak_kernel_handles,
            samples: self.samples,
            commit_growth_streak: self.commit_growth_streak,
            handle_growth_streak: self.handle_growth_streak,
            kernel_handle_growth_streak: self.kernel_handle_growth_streak,
            last_kernel_handles: self.last_kernel_handles,
        }
    }
}

pub(in crate::app) fn high_water_snapshot() -> HighWaterSnapshot {
    HIGH_WATER.with(|slot| slot.get().snapshot())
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

#[derive(Clone, Copy, Debug)]
struct MetricsSample {
    ts: i64,
    pid: u32,
    private_ws_mb: Option<f64>,
    private_commit_mb: Option<f64>,
    shared_commit_mb: Option<f64>,
    gdi_handles: Option<u32>,
    user_handles: Option<u32>,
    kernel_handles: Option<u32>,
    sys_mem_load_pct: Option<u32>,
    sys_commit_pct: Option<f64>,
    kernel_time_ms: Option<u64>,
    user_time_ms: Option<u64>,
}

fn round_2(v: Option<f64>) -> Option<f64> {
    v.map(|n| (n * 100.0).round() / 100.0)
}

fn metrics_sample_json_line(sample: &MetricsSample) -> String {
    serde_json::json!({
        "ts": sample.ts,
        "pid": sample.pid,
        "privateWsMb": round_2(sample.private_ws_mb),
        "privateCommitMb": round_2(sample.private_commit_mb),
        "sharedCommitMb": round_2(sample.shared_commit_mb),
        "gdiHandles": sample.gdi_handles,
        "userHandles": sample.user_handles,
        "kernelHandles": sample.kernel_handles,
        "sysMemLoadPct": sample.sys_mem_load_pct,
        "sysCommitPct": round_2(sample.sys_commit_pct),
        "kernelTimeMs": sample.kernel_time_ms,
        "userTimeMs": sample.user_time_ms,
    })
    .to_string()
}

fn append_metrics_line_at(dir: &Path, line: &str) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let path = dir.join(METRICS_FILE_NAME);
    let previous = dir.join(METRICS_PREVIOUS_FILE_NAME);
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > METRICS_MAX_BYTES) {
        let _ = std::fs::remove_file(&previous);
        let _ = std::fs::rename(&path, &previous);
    }
    let mut file = OpenOptions::new().create(true).append(true).open(&path)?;
    file.write_all(line.as_bytes())?;
    file.write_all(b"\n")?;
    Ok(())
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
    let perf = ProcessPerfStats::current();
    if proc_mem.is_none() && sys_mem.is_none() && gui.is_none() && perf.is_none() {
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
    let kernel_handles = perf.map(|p| p.handle_count);
    let kernel_time_ms = perf.map(|p| p.kernel_time_ms);
    let user_time_ms = perf.map(|p| p.user_time_ms);

    let (hw_events, hw) = HIGH_WATER.with(|slot| {
        let mut state = slot.get();
        let events = state.record(
            private_commit_mb,
            private_ws_mb,
            gdi_handles,
            user_handles,
            kernel_handles,
        );
        slot.set(state);
        (events, state.snapshot())
    });

    if let Some(dir) = crate::logging::diagnose_path()
        .as_deref()
        .and_then(Path::parent)
    {
        let metrics = MetricsSample {
            ts: pecofence_core::now_unix(),
            pid: std::process::id(),
            private_ws_mb,
            private_commit_mb,
            shared_commit_mb,
            gdi_handles,
            user_handles,
            kernel_handles,
            sys_mem_load_pct: memory_load_pct,
            sys_commit_pct: commit_pct,
            kernel_time_ms,
            user_time_ms,
        };
        let line = metrics_sample_json_line(&metrics);
        if let Err(err) = append_metrics_line_at(dir, &line) {
            tracing::debug!(error = %err, "memory heartbeat: failed to append metrics jsonl");
        }
    }

    if hw_events.emit_growth_warn {
        tracing::warn!(
            samples = hw.samples,
            private_commit_mb = %fmt_mb(private_commit_mb),
            peak_private_commit_mb = %format!("{:.1}", hw.peak_private_commit_mb),
            commit_growth_streak = hw.commit_growth_streak,
            commit_growth_mb = %format!("{:.1}", hw_events.commit_growth_mb),
            private_ws_mb = %fmt_mb(private_ws_mb),
            peak_private_ws_mb = %format!("{:.1}", hw.peak_private_ws_mb),
            gdi_handles = %fmt_u32(gdi_handles),
            user_handles = %fmt_u32(user_handles),
            handle_growth_streak = hw.handle_growth_streak,
            handle_growth = hw_events.handle_growth,
            kernel_handles = %fmt_u32(kernel_handles),
            peak_kernel_handles = hw.peak_kernel_handles,
            kernel_handle_growth_streak = hw.kernel_handle_growth_streak,
            kernel_handle_growth = hw_events.kernel_handle_growth,
            "memory heartbeat: sustained resource growth"
        );
    }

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
                kernel_handles = %fmt_u32(kernel_handles),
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
                kernel_handles = %fmt_u32(kernel_handles),
                "memory heartbeat: pressure cleared"
            );
        }
        PressureTransition::Steady if hw_events.baseline_due => {
            tracing::info!(
                samples = hw.samples,
                private_ws_mb = %fmt_mb(private_ws_mb),
                peak_private_ws_mb = %format!("{:.1}", hw.peak_private_ws_mb),
                private_commit_mb = %fmt_mb(private_commit_mb),
                peak_private_commit_mb = %format!("{:.1}", hw.peak_private_commit_mb),
                shared_commit_mb = %fmt_mb(shared_commit_mb),
                memory_load_pct = %fmt_u32(memory_load_pct),
                commit_pct = %fmt_mb(commit_pct),
                gdi_handles = %fmt_u32(gdi_handles),
                peak_gdi_handles = hw.peak_gdi_handles,
                user_handles = %fmt_u32(user_handles),
                peak_user_handles = hw.peak_user_handles,
                kernel_handles = %fmt_u32(kernel_handles),
                peak_kernel_handles = hw.peak_kernel_handles,
                "memory heartbeat: baseline"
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
                kernel_handles = %fmt_u32(kernel_handles),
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

    #[test]
    fn high_water_detects_sustained_commit_growth_and_rate_limits() {
        let mut state = HighWaterState::new();
        // Baseline sample plus 4 increases: streak reaches 4 (below threshold of 5).
        for i in 0..5 {
            let ev = state.record(
                Some(100.0 + i as f64 * 6.0),
                Some(80.0),
                Some(100),
                Some(100),
                Some(500),
            );
            assert!(!ev.emit_growth_warn);
        }
        assert_eq!(state.commit_growth_streak, 4);

        // 5th consecutive increase: +30.0 MB >= 25.0 MB -> triggers warning.
        let ev5 = state.record(Some(130.0), Some(110.0), Some(100), Some(100), Some(500));
        assert!(ev5.emit_growth_warn);
        assert_eq!(state.commit_growth_streak, 5);
        assert_eq!(ev5.commit_growth_mb, 30.0);
        assert_eq!(state.peak_private_commit_mb, 130.0);
        assert_eq!(state.peak_private_ws_mb, 110.0);

        // Next 4 increases are suppressed by cooldown.
        for i in 1..=4 {
            let ev = state.record(
                Some(130.0 + i as f64 * 6.0),
                Some(110.0),
                Some(100),
                Some(100),
                Some(500),
            );
            assert!(!ev.emit_growth_warn);
        }
        // 5th sample after last warn emits again.
        let ev_again = state.record(Some(160.0), Some(110.0), Some(100), Some(100), Some(500));
        assert!(ev_again.emit_growth_warn);
    }

    #[test]
    fn high_water_resets_streak_on_flat_or_drop_and_detects_handle_growth() {
        let mut state = HighWaterState::new();
        let _ = state.record(Some(100.0), Some(50.0), Some(200), Some(100), Some(500));
        for i in 1..=4 {
            let ev = state.record(
                Some(100.0 + i as f64 * 10.0),
                Some(50.0),
                Some(200 + i * 25),
                Some(100 + i * 25),
                Some(500),
            );
            assert!(!ev.emit_growth_warn);
        }
        // Flat commit resets commit streak; handle growth keeps going and hits 5 with +250 handles.
        let ev = state.record(Some(140.0), Some(50.0), Some(325), Some(225), Some(500));
        assert_eq!(state.commit_growth_streak, 0);
        assert_eq!(state.handle_growth_streak, 5);
        assert_eq!(ev.handle_growth, 250);
        assert!(ev.emit_growth_warn);
        assert_eq!(state.peak_gdi_handles, 325);
        assert_eq!(state.peak_user_handles, 225);

        // Drop resets handle streak too.
        let _ = state.record(Some(135.0), Some(50.0), Some(300), Some(200), Some(500));
        assert_eq!(state.handle_growth_streak, 0);
        assert_eq!(state.peak_gdi_handles, 325);
    }

    #[test]
    fn high_water_tracks_kernel_handle_peak_and_sustained_growth() {
        let mut state = HighWaterState::new();
        // Baseline sample at 500 handles.
        let ev0 = state.record(Some(100.0), Some(50.0), Some(100), Some(100), Some(500));
        assert!(!ev0.emit_growth_warn);
        assert_eq!(state.peak_kernel_handles, 500);
        assert_eq!(state.kernel_handle_growth_streak, 0);
        assert_eq!(state.last_kernel_handles, 500);

        // 4 increases (+20 each = +80 total): below streak threshold of 5.
        for i in 1..=4 {
            let ev = state.record(
                Some(100.0),
                Some(50.0),
                Some(100),
                Some(100),
                Some(500 + i * 20),
            );
            assert!(!ev.emit_growth_warn);
            assert_eq!(state.kernel_handle_growth_streak, i);
            assert_eq!(state.last_kernel_handles, 500);
        }

        // 5th consecutive increase (+100 total): triggers warning.
        let ev5 = state.record(Some(100.0), Some(50.0), Some(100), Some(100), Some(600));
        assert!(ev5.emit_growth_warn);
        assert_eq!(ev5.kernel_handle_growth, 100);
        let snap = state.snapshot();
        assert_eq!(snap.peak_kernel_handles, 600);
        assert_eq!(snap.kernel_handle_growth_streak, 5);
        assert_eq!(snap.last_kernel_handles, 500);

        // Drop resets streak and baseline while keeping peak.
        let ev_drop = state.record(Some(100.0), Some(50.0), Some(100), Some(100), Some(590));
        assert!(!ev_drop.emit_growth_warn);
        assert_eq!(ev_drop.kernel_handle_growth, 0);
        let snap = state.snapshot();
        assert_eq!(snap.peak_kernel_handles, 600);
        assert_eq!(snap.kernel_handle_growth_streak, 0);
        assert_eq!(snap.last_kernel_handles, 590);
    }

    #[test]
    fn high_water_ignores_small_kernel_handle_growth_streak() {
        let mut state = HighWaterState::new();
        for i in 0..=6 {
            let ev = state.record(
                Some(100.0),
                Some(50.0),
                Some(100),
                Some(100),
                Some(500 + i * 10),
            );
            assert!(!ev.emit_growth_warn);
        }
        assert_eq!(state.kernel_handle_growth_streak, 6);
        assert_eq!(state.peak_kernel_handles, 560);
        assert_eq!(state.last_kernel_handles, 500);
    }

    #[test]
    fn high_water_emits_baseline_every_15_samples() {
        let mut state = HighWaterState::new();
        for sample in 1..=30 {
            let ev = state.record(Some(100.0), Some(50.0), Some(100), Some(100), Some(500));
            assert_eq!(ev.baseline_due, sample == 15 || sample == 30);
        }
        assert_eq!(state.snapshot().samples, 30);
    }

    #[test]
    fn metrics_sample_serializes_expected_jsonl_fields() {
        let sample = MetricsSample {
            ts: 1_735_000_000,
            pid: 4242,
            private_ws_mb: Some(128.456),
            private_commit_mb: Some(140.1),
            shared_commit_mb: Some(22.34),
            gdi_handles: Some(321),
            user_handles: Some(123),
            kernel_handles: Some(987),
            sys_mem_load_pct: Some(61),
            sys_commit_pct: Some(54.329),
            kernel_time_ms: Some(12_345),
            user_time_ms: Some(67_890),
        };
        let line = metrics_sample_json_line(&sample);
        assert!(!line.contains('\n'));
        let parsed: serde_json::Value = serde_json::from_str(&line).expect("valid jsonl line");
        assert_eq!(parsed["ts"], 1_735_000_000i64);
        assert_eq!(parsed["pid"], 4242u64);
        assert_eq!(parsed["privateWsMb"], 128.46);
        assert_eq!(parsed["privateCommitMb"], 140.1);
        assert_eq!(parsed["sharedCommitMb"], 22.34);
        assert_eq!(parsed["gdiHandles"], 321u64);
        assert_eq!(parsed["userHandles"], 123u64);
        assert_eq!(parsed["kernelHandles"], 987u64);
        assert_eq!(parsed["sysMemLoadPct"], 61u64);
        assert_eq!(parsed["sysCommitPct"], 54.33);
        assert_eq!(parsed["kernelTimeMs"], 12_345u64);
        assert_eq!(parsed["userTimeMs"], 67_890u64);
    }

    #[test]
    fn metrics_sample_serializes_missing_fields_as_null() {
        let sample = MetricsSample {
            ts: 1,
            pid: 2,
            private_ws_mb: None,
            private_commit_mb: None,
            shared_commit_mb: None,
            gdi_handles: None,
            user_handles: None,
            kernel_handles: None,
            sys_mem_load_pct: None,
            sys_commit_pct: None,
            kernel_time_ms: None,
            user_time_ms: None,
        };
        let line = metrics_sample_json_line(&sample);
        let parsed: serde_json::Value = serde_json::from_str(&line).expect("valid jsonl line");
        assert!(parsed["privateWsMb"].is_null());
        assert!(parsed["kernelHandles"].is_null());
        assert!(parsed["kernelTimeMs"].is_null());
        assert!(parsed["userTimeMs"].is_null());
    }

    #[test]
    fn append_metrics_line_rotates_when_exceeding_limit() {
        let dir = std::env::temp_dir().join(format!(
            "pecofence-metrics-test-{}-{}",
            std::process::id(),
            pecofence_core::now_unix()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp dir");

        let current = dir.join(METRICS_FILE_NAME);
        let previous = dir.join(METRICS_PREVIOUS_FILE_NAME);
        std::fs::write(&current, vec![b'x'; (METRICS_MAX_BYTES + 1) as usize])
            .expect("seed oversized metrics file");

        append_metrics_line_at(&dir, r#"{"ts":1}"#).expect("append after rotate");

        let prev_len = std::fs::metadata(&previous).expect("previous exists").len();
        assert_eq!(prev_len, METRICS_MAX_BYTES + 1);
        let new_content = std::fs::read_to_string(&current).expect("read rotated current");
        assert_eq!(new_content, "{\"ts\":1}\n");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
