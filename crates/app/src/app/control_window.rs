//! Control window message handler: Win32 timers, tray callbacks, hotkeys, and command pump.

use super::ci_entry;
use super::peek::HOTKEY_PEEK;
use super::portals::TIMER_PORTALS;
use super::save_loop::{TIMER_EXIT_WATCHDOG, TIMER_PERSISTENCE};
#[cfg(feature = "test-script")]
use super::testscript::TIMER_TEST;
use super::wallpaper_refresh::{FIRST_CHECK_MS, RefreshSchedule};
use super::{
    AppCell, FS_DEBOUNCE_MS, FS_STORM_MS, SPI_SETDESKWALLPAPER, SPI_SETWORKAREA, TIMER_CMD_RETRY,
    TIMER_EXIT, TIMER_FRAME_RETRY, TIMER_FS, TIMER_HOUSEKEEPING, TIMER_ICONS, TIMER_PANEL_WAKE,
    TIMER_PLUGIN_RETRY, TIMER_REACTOR_EXIT, TIMER_SAVE, TIMER_WALLPAPER, TIMER_WORKAREA,
};
use crate::commands::{
    Command, CommandQueue, DesktopCmd, WM_APP_COMMAND, WM_APP_FRAME, WM_APP_FS_CHANGED,
    WM_APP_PEEK_FOCUSED, WM_APP_PLUGIN_EVENT, WM_APP_SHELL_CHANGED, WM_APP_TRAY,
    WM_APP_UPDATE_QUIT, WM_APP_WALLPAPER,
};
use crate::icons::WM_APP_ICON_READY;
use pecofence_platform::shell_notify::ShellChangeWatch;
use pecofence_platform::window::{self, MessageHandler};
use pecofence_platform::{HWND, monitors, msg, tray, wallpaper};
use pecofence_shell_contract::{ShellAction, ShellCommand};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use windows_core::Result;

/// Coalesce back-to-back `WM_APP_DIAGNOSE` requests while a snapshot write is in flight.
static DIAGNOSE_IN_FLIGHT: AtomicBool = AtomicBool::new(false);

struct DiagnoseInFlightGuard;

impl Drop for DiagnoseInFlightGuard {
    fn drop(&mut self) {
        DIAGNOSE_IN_FLIGHT.store(false, Ordering::Release);
    }
}

/// Retry a completed Peek focus handoff if the App is temporarily borrowed.
const TIMER_PEEK_FOCUS_RETRY: usize = 49;
/// Low-frequency safety net for changes that did not produce a wallpaper notification.
pub(super) const TIMER_WALLPAPER_POLL: usize = 50;
/// Read only the 16-byte desktop identity, never images/COM, while otherwise idle.
pub(super) const TIMER_DESKTOP_ID: usize = 51;

const WM_POWERBROADCAST: u32 = 0x0218;
const PBT_APMSUSPEND: usize = 0x0004;
const PBT_APMRESUMESUSPEND: usize = 0x0007;
const PBT_APMRESUMEAUTOMATIC: usize = 0x0012;

pub(super) fn build_control_handler(
    cell: AppCell,
    queue: CommandQueue,
    exit_ui: impl Fn() -> Result<()> + 'static,
) -> MessageHandler {
    let update_quit_queue = queue.clone();
    let shell_command_queue = queue.clone();
    let timed_commands = queue;
    // Folder-watcher debounce state (see WM_APP_FS_CHANGED / TIMER_FS).
    let fs_armed = Cell::new(false);
    let fs_flushed: Cell<Option<Instant>> = Cell::new(None);
    let peek_focus_pending: Cell<Option<usize>> = Cell::new(None);
    // This lives outside App so nested/modal loops cannot lose a wallpaper signal.
    let wallpaper_schedule = Rc::new(Cell::new(RefreshSchedule::default()));
    let last_desktop_id = Cell::new(wallpaper::desktop_id());
    let notify_wallpaper = {
        let wallpaper_schedule = wallpaper_schedule.clone();
        move |hwnd| {
            let mut schedule = wallpaper_schedule.get();
            if let Some(delay) = schedule.notify(Instant::now()) {
                window::set_timer(hwnd, TIMER_WALLPAPER, delay);
            }
            wallpaper_schedule.set(schedule);
        }
    };
    Box::new(
        move |hwnd: HWND, message: u32, wparam: usize, lparam: isize| -> Option<isize> {
            match message {
                WM_APP_UPDATE_QUIT => {
                    update_quit_queue.push(Command::Desktop(DesktopCmd::Quit));
                    Some(0)
                }
                pecofence_shell_contract::WM_APP_LOG_LEVEL => {
                    if wparam == 0 {
                        match crate::logging::reload_filter_from_file() {
                            Ok(directive) => {
                                tracing::info!(%directive, "log filter reloaded from file via CLI");
                                Some(1)
                            }
                            Err(error) => {
                                tracing::warn!(%error, "failed to reload log filter from file");
                                Some(0)
                            }
                        }
                    } else if let Some(level) = u32::try_from(wparam)
                        .ok()
                        .and_then(pecofence_shell_contract::LogLevel::from_id)
                    {
                        match crate::logging::reload_filter(level.cli_name()) {
                            Ok(()) => {
                                tracing::info!(
                                    level = level.cli_name(),
                                    "log level updated via CLI"
                                );
                                Some(1)
                            }
                            Err(error) => {
                                tracing::warn!(%error, level = level.cli_name(), "failed to update log level");
                                Some(0)
                            }
                        }
                    } else {
                        Some(0)
                    }
                }
                pecofence_shell_contract::WM_APP_DIAGNOSE => {
                    let Some(path) = crate::logging::diagnose_path() else {
                        return Some(0);
                    };
                    if DIAGNOSE_IN_FLIGHT
                        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                        .is_err()
                    {
                        tracing::debug!(
                            "diagnose snapshot already in flight; coalescing request"
                        );
                        return Some(1);
                    }
                    let guard = DiagnoseInFlightGuard;
                    let (anchor_json, runtime_json, caches_json, borrowed) = match cell.try_borrow() {
                        Ok(g) => match g.as_ref() {
                            Some(app) => {
                                let anchor = app
                                    .anchor
                                    .try_borrow()
                                    .ok()
                                    .and_then(|a| a.as_ref().map(|anc| anc.diagnose_snapshot()))
                                    .unwrap_or(serde_json::Value::Null);
                                let runtime = serde_json::json!({
                                    "fences": app.fences.len(),
                                    "dying": app.dying.len(),
                                    "panelMounts": app.panel_mounts.len(),
                                    "wallpaperSigPresent": app.wallpaper_sig.is_some(),
                                });
                                let bd = app.wallpaper_cache.stats();
                                let icons_json = app
                                    .ctx
                                    .icons
                                    .try_borrow()
                                    .ok()
                                    .map(|ic| {
                                        let s = ic.stats();
                                        serde_json::json!({
                                            "entries": s.entries,
                                            "pending": s.pending,
                                            "retry": s.retry,
                                            "estimatedBytes": s.estimated_bytes,
                                        })
                                    })
                                    .unwrap_or(serde_json::Value::Null);
                                let bitmaps_json = app
                                    .ctx
                                    .bitmaps
                                    .try_borrow()
                                    .ok()
                                    .map(|bm| {
                                        let s = bm.stats();
                                        serde_json::json!({
                                            "entries": s.entries,
                                            "hits": s.hits,
                                            "misses": s.misses,
                                            "clears": s.clears,
                                            "glassWallpaperUploads": s.glass_wallpaper_uploads,
                                        })
                                    })
                                    .unwrap_or(serde_json::Value::Null);
                                let caches = serde_json::json!({
                                    "backdrop": {
                                        "entries": bd.entries,
                                        "bytes": bd.bytes,
                                        "maxEntries": bd.max_entries,
                                        "maxBytes": bd.max_bytes,
                                        "hits": bd.hits,
                                        "misses": bd.misses,
                                        "evictions": bd.evictions,
                                        "clears": bd.clears,
                                        "oversizedSkips": bd.oversized_skips,
                                    },
                                    "icons": icons_json,
                                    "bitmaps": bitmaps_json,
                                });
                                (anchor, runtime, caches, false)
                            }
                            None => (
                                serde_json::Value::Null,
                                serde_json::Value::Null,
                                serde_json::Value::Null,
                                false,
                            ),
                        },
                        Err(_) => (
                            serde_json::Value::Null,
                            serde_json::Value::Null,
                            serde_json::Value::Null,
                            true,
                        ),
                    };
                    let memory_json = pecofence_platform::memstats::MemoryStats::current()
                        .ok()
                        .map(|m| {
                            serde_json::json!({
                                "workingSetBytes": m.working_set,
                                "privateWorkingSetBytes": m.private_working_set,
                                "peakWorkingSetBytes": m.peak_working_set,
                                "privateUsageBytes": m.private_commit,
                                "sharedCommitBytes": m.shared_commit,
                                "pageFaultCount": m.page_faults,
                            })
                        })
                        .unwrap_or(serde_json::Value::Null);
                    let system_memory_stats =
                        pecofence_platform::memstats::SystemMemoryStats::current();
                    let system_memory_json = system_memory_stats
                        .as_ref()
                        .map(|s| {
                            serde_json::json!({
                                "memoryLoadPercent": s.memory_load_percent,
                                "totalPhysBytes": s.total_phys_bytes,
                                "availPhysBytes": s.avail_phys_bytes,
                                "totalPageFileBytes": s.total_page_file_bytes,
                                "availPageFileBytes": s.avail_page_file_bytes,
                                "commitUsedBytes": s.commit_used_bytes(),
                                "commitPercent": s.commit_percent(),
                            })
                        })
                        .unwrap_or(serde_json::Value::Null);
                    let monitors: Vec<serde_json::Value> = monitors::enumerate()
                        .into_iter()
                        .map(|m| {
                            serde_json::json!({
                                "name": m.device_name,
                                "primary": m.primary,
                                "dpi": m.dpi,
                                "refreshHz": m.refresh_hz,
                                "bounds": [m.bounds.left, m.bounds.top, m.bounds.right, m.bounds.bottom],
                                "workArea": [m.work_area.left, m.work_area.top, m.work_area.right, m.work_area.bottom],
                            })
                        })
                        .collect();
                    let gui_counts =
                        pecofence_platform::os::memstats::GuiResourceCounts::current();
                    let gdi_handles = gui_counts.map(|g| g.gdi_handles).unwrap_or(0);
                    let user_handles = gui_counts.map(|g| g.user_handles).unwrap_or(0);
                    let high_water = super::housekeeping::high_water_snapshot();
                    let process_perf_json =
                        pecofence_platform::os::memstats::ProcessPerfStats::current()
                            .map(|p| {
                                serde_json::json!({
                                    "kernelTimeMs": p.kernel_time_ms,
                                    "userTimeMs": p.user_time_ms,
                                    "handleCount": p.handle_count,
                                })
                            })
                            .unwrap_or(serde_json::Value::Null);
                    let startup_json = super::startup::startup_phases_snapshot()
                        .map(|s| {
                            serde_json::json!({
                                "compositionMs": s.composition_ms,
                                "configLoadMs": s.config_load_ms,
                                "backdropsMs": s.backdrops_ms,
                                "anchorMs": s.anchor_ms,
                                "syncWindowsMs": s.sync_windows_ms,
                                "totalMs": s.total_ms,
                            })
                        })
                        .unwrap_or(serde_json::Value::Null);
                    let frame_stats = super::motion::frame_stats_snapshot();
                    let frames_json = serde_json::json!({
                        "gapP50Ms": frame_stats.gap_p50_ms,
                        "gapP95Ms": frame_stats.gap_p95_ms,
                        "gapP99Ms": frame_stats.gap_p99_ms,
                        "frameP50Ms": frame_stats.frame_p50_ms,
                        "frameP95Ms": frame_stats.frame_p95_ms,
                        "frameP99Ms": frame_stats.frame_p99_ms,
                        "lastStutterGapMs": frame_stats.last_stutter_gap_ms,
                        "sampleCount": frame_stats.sample_count,
                        "runs": frame_stats.runs,
                        "stutteredRuns": frame_stats.stuttered_runs,
                    });
                    let slow_commands: Vec<serde_json::Value> =
                        super::recent_slow_commands_snapshot()
                            .into_iter()
                            .map(|c| {
                                serde_json::json!({
                                    "command": c.command,
                                    "execMs": c.exec_ms,
                                    "queueWaitMs": c.queue_wait_ms,
                                })
                            })
                            .collect();
                    let dropped_log_events = crate::logging::dropped_events();
                    let mut anomalies = Vec::new();
                    if borrowed {
                        anomalies.push(serde_json::json!({
                            "code": "BORROW_CONTENTION",
                            "severity": "warning",
                            "summary": "AppCell was borrowed when diagnose snapshot ran",
                            "impact": "Anchor and runtime state could not be captured",
                            "nextAction": "Retry diagnose once any modal dialog or menu closes",
                        }));
                    }
                    if dropped_log_events > 0 {
                        anomalies.push(serde_json::json!({
                            "code": "DROPPED_LOG_EVENTS",
                            "severity": "warning",
                            "summary": format!("{dropped_log_events} log event(s) dropped"),
                            "impact": "Recent diagnostics in pecofence.log may have gaps",
                            "nextAction": "Lower log verbosity or inspect log burst source",
                        }));
                    }
                    if let Some(sys) = system_memory_stats.as_ref() {
                        if sys.memory_load_percent >= 90 {
                            anomalies.push(serde_json::json!({
                                "code": "HIGH_SYSTEM_MEMORY",
                                "severity": "warning",
                                "summary": format!("System memory load is {}%", sys.memory_load_percent),
                                "impact": "Paging and slow desktop operations may occur",
                                "nextAction": "Check top memory consumers on the system",
                            }));
                        }
                        if let Some(commit_pct) = sys.commit_percent()
                            && commit_pct >= 85.0
                        {
                            anomalies.push(serde_json::json!({
                                "code": "HIGH_SYSTEM_COMMIT",
                                "severity": "warning",
                                "summary": format!("System commit charge is {commit_pct:.1}%"),
                                "impact": "Allocations may fail or trigger heavy paging",
                                "nextAction": "Free committed memory or inspect process commit usage",
                            }));
                        }
                    }
                    if anchor_json.get("anchored").and_then(serde_json::Value::as_bool) == Some(false) {
                        anomalies.push(serde_json::json!({
                            "code": "UNANCHORED_FENCES",
                            "severity": "warning",
                            "summary": "Desktop fences are not currently anchored to the desktop host",
                            "impact": "Fences may cover other apps or disappear behind the wallpaper",
                            "nextAction": "Inspect anchor.zorder and anchor.host in diagnose.json",
                        }));
                    }
                    let health = if anomalies.is_empty() {
                        "healthy"
                    } else {
                        "degraded"
                    };
                    let snapshot = serde_json::json!({
                        "schema": 1,
                        "health": health,
                        "anomalies": anomalies,
                        "generatedAt": pecofence_core::now_unix(),
                        "version": env!("PECOFENCE_DISPLAY_VERSION"),
                        "pid": std::process::id(),
                        "borrowed": borrowed,
                        "logFilter": crate::logging::current_filter(),
                        "droppedLogEvents": dropped_log_events,
                        "memory": memory_json,
                        "handles": {
                            "gdiHandles": gdi_handles,
                            "userHandles": user_handles,
                        },
                        "highWater": {
                            "peakPrivateCommitMb": high_water.peak_private_commit_mb,
                            "peakPrivateWsMb": high_water.peak_private_ws_mb,
                            "peakGdiHandles": high_water.peak_gdi_handles,
                            "peakUserHandles": high_water.peak_user_handles,
                            "peakKernelHandles": high_water.peak_kernel_handles,
                            "samples": high_water.samples,
                            "commitGrowthStreak": high_water.commit_growth_streak,
                            "handleGrowthStreak": high_water.handle_growth_streak,
                            "kernelHandleGrowthStreak": high_water.kernel_handle_growth_streak,
                        },
                        "systemMemory": system_memory_json,
                        "processPerf": process_perf_json,
                        "caches": caches_json,
                        "startup": startup_json,
                        "frames": frames_json,
                        "perf": {
                            "recentSlowCommands": slow_commands,
                        },
                        "runtime": runtime_json,
                        "monitors": monitors,
                        "anchor": anchor_json,
                        "recentLogs": crate::logging::recent_logs(),
                    });
                    let spawn_res = std::thread::Builder::new()
                        .name("pecofence-diagnose".into())
                        .spawn(move || {
                            let _guard = guard;
                            let tmp = path.with_extension("json.tmp");
                            match serde_json::to_vec_pretty(&snapshot) {
                                Ok(bytes) => {
                                    if std::fs::write(&tmp, bytes).is_ok()
                                        && std::fs::rename(&tmp, &path).is_ok()
                                    {
                                        tracing::info!(
                                            path = %path.display(),
                                            "wrote live diagnostic snapshot"
                                        );
                                    } else {
                                        let _ = std::fs::remove_file(&tmp);
                                        tracing::warn!(
                                            path = %path.display(),
                                            "failed to write live diagnostic snapshot"
                                        );
                                    }
                                }
                                Err(error) => {
                                    tracing::warn!(
                                        %error,
                                        "failed to serialize live diagnostic snapshot"
                                    );
                                }
                            }
                        });
                    if let Err(error) = spawn_res {
                        tracing::warn!(%error, "failed to spawn diagnose writer thread");
                        Some(0)
                    } else {
                        Some(1)
                    }
                }
                pecofence_shell_contract::WM_APP_SHELL_COMMAND_AT => {
                    if let Some(command) = ShellCommand::from_wire(wparam, lparam) {
                        shell_command_queue
                            .push(Command::Desktop(DesktopCmd::ShellAction(command)));
                        Some(1)
                    } else {
                        Some(0)
                    }
                }
                pecofence_shell_contract::WM_APP_SHELL_COMMAND => {
                    if let Some(action) = u32::try_from(wparam).ok().and_then(ShellAction::from_id)
                    {
                        let point = window::cursor_pos();
                        shell_command_queue.push(Command::Desktop(DesktopCmd::ShellAction(
                            ShellCommand::new(action, point.x, point.y),
                        )));
                        Some(1)
                    } else {
                        Some(0)
                    }
                }
                WM_APP_COMMAND => {
                    if let Ok(mut guard) = cell.try_borrow_mut() {
                        if let Some(app) = guard.as_mut() {
                            app.process_commands();
                        }
                    } else {
                        // The App is borrowed (modal loop inside a handler: menu, file
                        // dialog): retry shortly. A re-post would spin the CPU for as
                        // long as the modal loop runs.
                        window::set_timer(hwnd, TIMER_CMD_RETRY, 50);
                    }
                    Some(0)
                }
                WM_APP_PLUGIN_EVENT => {
                    if let Ok(mut guard) = cell.try_borrow_mut()
                        && let Some(app) = guard.as_mut()
                    {
                        app.process_panel_events();
                    } else {
                        window::set_timer(hwnd, TIMER_PLUGIN_RETRY, 50);
                    }
                    Some(0)
                }
                WM_APP_PEEK_FOCUSED => {
                    peek_focus_pending.set(Some(wparam));
                    if let Ok(mut guard) = cell.try_borrow_mut()
                        && let Some(app) = guard.as_mut()
                    {
                        app.on_peek_focused(HWND(wparam as *mut core::ffi::c_void));
                        peek_focus_pending.set(None);
                    } else {
                        window::set_timer(hwnd, TIMER_PEEK_FOCUS_RETRY, 50);
                    }
                    Some(0)
                }
                WM_APP_FS_CHANGED | WM_APP_SHELL_CHANGED => {
                    if message == WM_APP_SHELL_CHANGED {
                        // The shell's own notice (Recycle Bin filled or emptied, a
                        // desktop namespace item toggled): release its payload and
                        // treat it like a folder change.
                        ShellChangeWatch::release(wparam, lparam);
                    }
                    // Explorer reacts to a folder change within a frame or two; a file
                    // the shell just moved onto the desktop (drag-out from a portal)
                    // must be filed as fast. Coalesce for one short window, never
                    // postpone while events keep coming, and back off only when a
                    // batch has just run (a big copy in progress).
                    if !fs_armed.replace(true) {
                        let storm = fs_flushed
                            .get()
                            .is_some_and(|t| t.elapsed() < Duration::from_millis(FS_STORM_MS));
                        let delay = if storm { FS_STORM_MS } else { FS_DEBOUNCE_MS };
                        window::set_timer(hwnd, TIMER_FS, delay as u32);
                    }
                    Some(0)
                }
                WM_APP_ICON_READY => {
                    window::set_timer(hwnd, TIMER_ICONS, 40);
                    Some(0)
                }
                msg::WM_HOTKEY if wparam as i32 == ci_entry::HOTKEY_CI => {
                    // Toggle: the hotkey hides the CI/CD fence when it is already in front.
                    if let Ok(mut guard) = cell.try_borrow_mut()
                        && let Some(app) = guard.as_mut()
                    {
                        app.open_ci_watch_now(Default::default(), true);
                    }
                    Some(0)
                }
                msg::WM_HOTKEY if wparam as i32 == HOTKEY_PEEK => {
                    if let Ok(mut guard) = cell.try_borrow_mut()
                        && let Some(app) = guard.as_mut()
                    {
                        app.toggle_peek();
                    }
                    Some(0)
                }
                WM_APP_TRAY => {
                    let ev = tray::decode_tray_message(wparam, lparam);
                    // Right click / Shift+F10 open the menu; a left click or Enter /
                    // Space on the focused icon runs the primary action (Peek).
                    if ev.event == tray::TRAY_EVENT_CONTEXTMENU {
                        if let Ok(mut guard) = cell.try_borrow_mut()
                            && let Some(app) = guard.as_mut()
                        {
                            app.show_tray_menu(ev.x, ev.y);
                        }
                    } else if ev.event == tray::TRAY_EVENT_BALLOON_CLICK
                        && let Ok(mut guard) = cell.try_borrow_mut()
                        && let Some(app) = guard.as_mut()
                    {
                        app.ci_failure_clicked();
                    } else if (ev.event == tray::TRAY_EVENT_SELECT
                        || ev.event == tray::TRAY_EVENT_KEYSELECT)
                        && let Ok(mut guard) = cell.try_borrow_mut()
                        && let Some(app) = guard.as_mut()
                    {
                        app.tray_activate(ev.x, ev.y);
                    }
                    Some(0)
                }
                msg::WM_TIMER => {
                    match wparam {
                        TIMER_EXIT => {
                            window::kill_timer(hwnd, TIMER_EXIT);
                            timed_commands.push(Command::Desktop(DesktopCmd::Quit));
                        }
                        TIMER_REACTOR_EXIT => {
                            window::kill_timer(hwnd, TIMER_REACTOR_EXIT);
                            if let Err(error) = exit_ui() {
                                tracing::error!(%error, "deferred dispatcher exit failed");
                                window::post_quit(0);
                            }
                        }
                        TIMER_EXIT_WATCHDOG => {
                            let committed = cell.try_borrow().ok().map(|guard| {
                                guard
                                    .as_ref()
                                    .is_some_and(|app| app.persistence.exit_is_committed())
                            });
                            match committed {
                                Some(true) => {
                                    window::kill_timer(hwnd, TIMER_EXIT_WATCHDOG);
                                    tracing::error!(
                                        "exit.native_pump_fallback_after_committed_close"
                                    );
                                    crate::lifecycle::note_exit(
                                        pecofence_core::session::ExitKind::PumpFallback,
                                    );
                                    window::post_quit(0);
                                }
                                Some(false) => window::kill_timer(hwnd, TIMER_EXIT_WATCHDOG),
                                // A nested native dialog still owns AppCell. Let it unwind.
                                None => window::set_timer(hwnd, TIMER_EXIT_WATCHDOG, 50),
                            }
                        }
                        TIMER_PORTALS => {
                            if let Ok(mut guard) = cell.try_borrow_mut()
                                && let Some(app) = guard.as_mut()
                            {
                                app.pump_portal_reads();
                            }
                        }
                        TIMER_PERSISTENCE => {
                            if let Ok(mut guard) = cell.try_borrow_mut()
                                && let Some(app) = guard.as_mut()
                            {
                                app.pump_persistence();
                            }
                        }
                        TIMER_SAVE => {
                            if let Ok(mut guard) = cell.try_borrow_mut()
                                && let Some(app) = guard.as_mut()
                            {
                                window::kill_timer(hwnd, TIMER_SAVE);
                                app.request_save();
                            } else {
                                // Busy (modal loop): retry shortly instead of dropping.
                                window::set_timer(hwnd, TIMER_SAVE, 500);
                            }
                        }
                        TIMER_FS => {
                            if let Ok(mut guard) = cell.try_borrow_mut()
                                && let Some(app) = guard.as_mut()
                            {
                                window::kill_timer(hwnd, TIMER_FS);
                                fs_armed.set(false);
                                app.on_fs_changed();
                                fs_flushed.set(Some(Instant::now()));
                            } else {
                                // Busy (modal loop): retry shortly; stays armed.
                                window::set_timer(hwnd, TIMER_FS, FS_STORM_MS as u32);
                            }
                        }
                        TIMER_HOUSEKEEPING => {
                            if let Ok(mut guard) = cell.try_borrow_mut()
                                && let Some(app) = guard.as_mut()
                            {
                                app.housekeeping();
                            }
                        }
                        TIMER_ICONS => {
                            if let Ok(mut guard) = cell.try_borrow_mut()
                                && let Some(app) = guard.as_mut()
                            {
                                window::kill_timer(hwnd, TIMER_ICONS);
                                app.on_icons_ready();
                            } else {
                                // Native modal dialogs and menus pump messages while
                                // the App is borrowed. Keep the completed icon batch
                                // pending; workers may have sent their final notification.
                                window::set_timer(hwnd, TIMER_ICONS, 100);
                            }
                        }
                        TIMER_WALLPAPER => {
                            window::kill_timer(hwnd, TIMER_WALLPAPER);
                            if let Ok(mut guard) = cell.try_borrow_mut()
                                && let Some(app) = guard.as_mut()
                            {
                                app.check_wallpaper("notification");
                                let mut schedule = wallpaper_schedule.get();
                                if let Some(delay) = schedule.checked(Instant::now()) {
                                    window::set_timer(hwnd, TIMER_WALLPAPER, delay);
                                }
                                wallpaper_schedule.set(schedule);
                            } else {
                                window::set_timer(hwnd, TIMER_WALLPAPER, FIRST_CHECK_MS);
                            }
                        }
                        TIMER_WALLPAPER_POLL => {
                            if let Ok(mut guard) = cell.try_borrow_mut()
                                && let Some(app) = guard.as_mut()
                            {
                                app.check_wallpaper("poll");
                            }
                        }
                        TIMER_DESKTOP_ID => {
                            if let Some(id) = wallpaper::desktop_id()
                                && last_desktop_id.replace(Some(id)) != Some(id)
                            {
                                tracing::debug!("desktop identity changed; checking wallpaper");
                                notify_wallpaper(hwnd);
                            }
                        }
                        TIMER_CMD_RETRY => {
                            window::kill_timer(hwnd, TIMER_CMD_RETRY);
                            window::post_message(hwnd, WM_APP_COMMAND, 0, 0);
                        }
                        TIMER_PLUGIN_RETRY => {
                            window::kill_timer(hwnd, TIMER_PLUGIN_RETRY);
                            window::post_message(hwnd, WM_APP_PLUGIN_EVENT, 0, 0);
                        }
                        TIMER_PANEL_WAKE => {
                            if let Ok(mut guard) = cell.try_borrow_mut()
                                && let Some(app) = guard.as_mut()
                            {
                                app.process_panel_events();
                            } else {
                                window::set_timer(hwnd, TIMER_PANEL_WAKE, 50);
                            }
                        }
                        TIMER_FRAME_RETRY => {
                            window::kill_timer(hwnd, TIMER_FRAME_RETRY);
                            window::post_message(hwnd, WM_APP_FRAME, 0, 0);
                        }
                        TIMER_PEEK_FOCUS_RETRY => {
                            window::kill_timer(hwnd, TIMER_PEEK_FOCUS_RETRY);
                            if let Some(dimmer) = peek_focus_pending.get() {
                                if let Ok(mut guard) = cell.try_borrow_mut()
                                    && let Some(app) = guard.as_mut()
                                {
                                    app.on_peek_focused(HWND(dimmer as *mut core::ffi::c_void));
                                    peek_focus_pending.set(None);
                                } else {
                                    window::set_timer(hwnd, TIMER_PEEK_FOCUS_RETRY, 50);
                                }
                            }
                        }
                        #[cfg(feature = "test-script")]
                        TIMER_TEST => {
                            if let Ok(mut guard) = cell.try_borrow_mut()
                                && let Some(app) = guard.as_mut()
                            {
                                app.test_step();
                                if app.test.is_none() {
                                    window::kill_timer(hwnd, TIMER_TEST);
                                }
                            }
                        }
                        TIMER_WORKAREA => {
                            window::kill_timer(hwnd, TIMER_WORKAREA);
                            if let Ok(mut guard) = cell.try_borrow_mut()
                                && let Some(app) = guard.as_mut()
                            {
                                tracing::debug!("work area timer fired; checking display layout");
                                app.on_display_changed();
                            } else {
                                window::set_timer(hwnd, TIMER_WORKAREA, 500);
                            }
                        }
                        _ => {}
                    }
                    Some(0)
                }
                msg::WM_SETTINGCHANGE if wparam == SPI_SETDESKWALLPAPER => {
                    notify_wallpaper(hwnd);
                    None
                }
                WM_APP_FRAME => {
                    if let Ok(mut guard) = cell.try_borrow_mut()
                        && let Some(app) = guard.as_mut()
                    {
                        app.on_frame();
                    } else {
                        window::set_timer(hwnd, TIMER_FRAME_RETRY, 16);
                    }
                    Some(0)
                }
                WM_APP_WALLPAPER => {
                    // Try promptly, then keep checking while Explorer publishes the
                    // new desktop's image. Repeated notifications never delay a check.
                    tracing::debug!(source = wparam, "wallpaper refresh signal");
                    notify_wallpaper(hwnd);
                    Some(0)
                }
                msg::WM_SETTINGCHANGE if wparam == SPI_SETWORKAREA => {
                    // Taskbar moved/resized/auto-hide toggled. The shell may broadcast
                    // several times while the taskbar animates; coalesce.
                    window::set_timer(hwnd, TIMER_WORKAREA, 250);
                    None
                }
                msg::WM_SETTINGCHANGE
                | msg::WM_THEMECHANGED
                | msg::WM_SYSCOLORCHANGE
                | msg::WM_DWMCOLORIZATIONCOLORCHANGED => {
                    if let Ok(mut guard) = cell.try_borrow_mut()
                        && let Some(app) = guard.as_mut()
                    {
                        app.on_system_settings_changed();
                    }
                    None
                }
                msg::WM_TIMECHANGE => {
                    if let Ok(mut guard) = cell.try_borrow_mut()
                        && let Some(app) = guard.as_mut()
                    {
                        app.panel_manager.borrow_mut().time_changed();
                    } else {
                        window::set_timer(hwnd, TIMER_PANEL_WAKE, 50);
                    }
                    Some(0)
                }
                msg::WM_DISPLAYCHANGE => {
                    tracing::info!(
                        bpp = wparam,
                        width = msg::lo_i16(lparam),
                        height = msg::hi_i16(lparam),
                        "WM_DISPLAYCHANGE received"
                    );
                    if let Ok(mut guard) = cell.try_borrow_mut()
                        && let Some(app) = guard.as_mut()
                    {
                        app.on_display_changed();
                    }
                    Some(0)
                }
                WM_POWERBROADCAST => {
                    match wparam {
                        PBT_APMSUSPEND => {
                            tracing::info!("power: system suspending (PBT_APMSUSPEND)");
                        }
                        PBT_APMRESUMESUSPEND => {
                            tracing::info!(
                                "power: system resumed from suspend (PBT_APMRESUMESUSPEND)"
                            );
                        }
                        PBT_APMRESUMEAUTOMATIC => {
                            tracing::info!(
                                "power: system resumed automatically (PBT_APMRESUMEAUTOMATIC)"
                            );
                        }
                        _ => {}
                    }
                    None
                }
                msg::WM_QUERYENDSESSION => {
                    if let Ok(mut guard) = cell.try_borrow_mut()
                        && let Some(app) = guard.as_mut()
                    {
                        // OS termination is best effort: enqueue, never block Windows on I/O.
                        app.request_save();
                        if let Some(a) = app.anchor.borrow_mut().as_mut() {
                            a.restore_desktop_icons();
                        }
                    }
                    Some(1)
                }
                msg::WM_ENDSESSION if wparam != 0 => {
                    // Windows session termination cannot wait for I/O.
                    // Still retire the single WinUI lifetime, not a nested
                    // or unrelated Win32 message loop.
                    if let Err(error) = exit_ui() {
                        tracing::error!(%error, "session-end dispatcher exit failed");
                        window::post_quit(0);
                    }
                    Some(0)
                }
                msg::WM_DESTROY => Some(0),
                _ => None,
            }
        },
    )
}
