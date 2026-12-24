//! pecofence-watchdog: waits for the main process to exit, then
//! - completes its session record as crashed when the app did not record an exit, and
//! - if it died without restoring the desktop icons (marker file still present), sends the
//!   "show desktop icons" toggle itself.
//!
//! Usage: `pecofence-watchdog <parent-pid> <marker-path> [<session-record>]`

#![windows_subsystem = "windows"]

use pecofence_platform::{desktop, process, shell_icons, window};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const HANG_PROBE_INTERVAL: Duration = Duration::from_secs(5);
const HANG_THRESHOLD: Duration = Duration::from_secs(15);
const HANG_LOG_REPEAT_INTERVAL: Duration = Duration::from_secs(60);

const SYNCHRONIZE: u32 = 0x0010_0000;
const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
const WAIT_OBJECT_0: u32 = 0;
const WAIT_TIMEOUT: u32 = 258;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn OpenProcess(
        desired_access: u32,
        inherit_handle: i32,
        process_id: u32,
    ) -> *mut core::ffi::c_void;
    fn WaitForSingleObject(handle: *mut core::ffi::c_void, milliseconds: u32) -> u32;
    fn GetExitCodeProcess(handle: *mut core::ffi::c_void, exit_code: *mut u32) -> i32;
    fn CloseHandle(handle: *mut core::ffi::c_void) -> i32;
    fn GetLastError() -> u32;
    fn OutputDebugStringW(lp_output_string: *const u16);
}

#[link(name = "user32")]
unsafe extern "system" {
    fn EnumWindows(
        lp_enum_func: unsafe extern "system" fn(*mut core::ffi::c_void, isize) -> i32,
        l_param: isize,
    ) -> i32;
    fn GetWindowThreadProcessId(hwnd: *mut core::ffi::c_void, process_id: *mut u32) -> u32;
    fn IsHungAppWindow(hwnd: *mut core::ffi::c_void) -> i32;
    fn GetClassNameW(
        hwnd: *mut core::ffi::c_void,
        lp_class_name: *mut u16,
        n_max_count: i32,
    ) -> i32;
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(pid) = args.first().and_then(|a| a.parse::<u32>().ok()) else {
        return;
    };
    let Some(marker) = args.get(1).map(PathBuf::from) else {
        return;
    };
    let record = args.get(2).map(PathBuf::from);
    let instance = pecofence_core::brand::var("PECOFENCE_INSTANCE").ok();
    let probe_log_path = record.as_deref().map(|r| {
        let rec_instance = pecofence_core::session::load(r)
            .ok()
            .and_then(|rec| rec.instance);
        log_path_for(r, rec_instance.as_deref().or(instance.as_deref()))
    });

    // Block until the parent exits, probing periodically for a hung UI window while waiting.
    // `None`: it could not be opened (already gone), so how it ended is unknown and the record
    // is left as it is.
    let exit_code = wait_for_exit_code_with_hang_probe(pid, probe_log_path.as_deref());
    if let (Some(record), Some(code)) = (record, exit_code) {
        complete_record(&record, pid, code, instance.as_deref());
    }

    if !marker.exists() {
        return; // clean shutdown restored the icons already
    }
    // Give Explorer a moment, then restore if still hidden. Explorer may be restarting or hung,
    // so keep trying for a while; if it never works the marker stays, and the next start adopts
    // the hidden icons and restores them at exit. A PecoFence started meanwhile takes them
    // over: the icons and the marker are its own then.
    let [mutex, _] = pecofence_core::brand::instance_mutex_names(instance.as_deref());
    std::thread::sleep(std::time::Duration::from_millis(300));
    for attempt in 0..10 {
        if attempt > 0 {
            std::thread::sleep(std::time::Duration::from_secs(1));
        }
        if window::SingleInstance::is_held(&mutex) {
            return;
        }
        let restored = !shell_icons::desktop_icons_hidden()
            || desktop::resolve_icon_host(desktop::detect_generation()).is_some_and(|host| {
                shell_icons::set_desktop_icons_hidden(false, host.def_view, host.host)
                    == Some(false)
            });
        if restored {
            let _ = std::fs::remove_file(&marker);
            return;
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HangEvent {
    Hung { duration_s: u64 },
    Recovered { duration_s: u64 },
}

#[derive(Debug, Default)]
struct HangTracker {
    hung_since: Option<Instant>,
    last_logged: Option<Instant>,
}

impl HangTracker {
    /// Updates hang state with the latest probe result and returns a hang warning or recovery
    /// event when one should be written to `pecofence.log`.
    fn update(&mut self, is_hung: bool, now: Instant) -> Option<HangEvent> {
        if !is_hung {
            let recovered = if self.last_logged.is_some() {
                self.hung_since
                    .map(|since| now.saturating_duration_since(since).as_secs())
            } else {
                None
            };
            self.hung_since = None;
            self.last_logged = None;
            return recovered.map(|duration_s| HangEvent::Recovered { duration_s });
        }
        let since = *self.hung_since.get_or_insert(now);
        let duration = now.saturating_duration_since(since);
        if duration < HANG_THRESHOLD {
            return None;
        }
        let repeat_due = self
            .last_logged
            .is_none_or(|prev| now.saturating_duration_since(prev) >= HANG_LOG_REPEAT_INTERVAL);
        if repeat_due {
            self.last_logged = Some(now);
            Some(HangEvent::Hung {
                duration_s: duration.as_secs(),
            })
        } else {
            None
        }
    }
}

#[repr(C)]
struct EnumHungCtx {
    target_pid: u32,
    found_hung: bool,
    class_name: String,
}

unsafe extern "system" fn enum_windows_hung_proc(
    hwnd: *mut core::ffi::c_void,
    lparam: isize,
) -> i32 {
    // SAFETY: `lparam` points to a live `EnumHungCtx` on the caller's stack for the
    // synchronous duration of `EnumWindows`.
    let ctx = unsafe { &mut *(lparam as *mut EnumHungCtx) };
    let mut win_pid = 0u32;
    // SAFETY: plain Win32 query on the enumerated window handle.
    unsafe {
        GetWindowThreadProcessId(hwnd, &mut win_pid);
    }
    if win_pid == ctx.target_pid {
        // SAFETY: plain Win32 query on the enumerated window handle.
        if unsafe { IsHungAppWindow(hwnd) } != 0 {
            ctx.found_hung = true;
            let mut buf = [0u16; 128];
            // SAFETY: `buf` is a writable UTF-16 buffer of length 128.
            let len = unsafe { GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
            if len > 0 {
                ctx.class_name = String::from_utf16_lossy(&buf[..len as usize]);
            }
            return 0;
        }
    }
    1
}

fn find_hung_window(pid: u32) -> Option<String> {
    let mut ctx = EnumHungCtx {
        target_pid: pid,
        found_hung: false,
        class_name: String::new(),
    };
    // SAFETY: `ctx` outlives the synchronous `EnumWindows` call.
    unsafe {
        EnumWindows(
            enum_windows_hung_proc,
            (&mut ctx as *mut EnumHungCtx) as isize,
        );
    }
    ctx.found_hung.then_some(ctx.class_name)
}

fn wait_for_exit_code_with_hang_probe(pid: u32, log_path: Option<&Path>) -> Option<u32> {
    let Some(log_path) = log_path else {
        return process::wait_for_exit_code(pid);
    };
    // SAFETY: plain Win32 process handle lifecycle; closed before returning.
    unsafe {
        let handle = OpenProcess(SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            let err = GetLastError();
            let ts = format_utc_timestamp(pecofence_core::now_unix());
            let line = format!(
                "{ts} WARN pecofence_watchdog: OpenProcess failed pid={pid} win32_error={err}\n"
            );
            append_log_line(log_path, &line);
            return None;
        }
        let mut tracker = HangTracker::default();
        let interval_ms = HANG_PROBE_INTERVAL.as_millis() as u32;
        let exit_code = loop {
            match WaitForSingleObject(handle, interval_ms) {
                WAIT_OBJECT_0 => {
                    let mut code = 0u32;
                    let ok = GetExitCodeProcess(handle, &mut code) != 0;
                    break ok.then_some(code);
                }
                WAIT_TIMEOUT => {
                    let hung_class = find_hung_window(pid);
                    if let Some(event) = tracker.update(hung_class.is_some(), Instant::now()) {
                        let now = pecofence_core::now_unix();
                        let line = match event {
                            HangEvent::Hung { duration_s } => format_hang_marker(
                                now,
                                pid,
                                duration_s,
                                hung_class.as_deref().unwrap_or(""),
                            ),
                            HangEvent::Recovered { duration_s } => {
                                format_hang_recovered_marker(now, pid, duration_s)
                            }
                        };
                        append_log_line(log_path, &line);
                    }
                }
                _ => break None,
            }
        };
        let _ = CloseHandle(handle);
        exit_code
    }
}

/// Marks the record crashed when it still belongs to `pid` and records no exit. A clean exit
/// already closed it; a newer instance has replaced it with its own pid.
fn complete_record(path: &Path, pid: u32, code: u32, fallback_instance: Option<&str>) {
    let mut record = match pecofence_core::session::load(path) {
        Ok(record) => record,
        Err(err) => {
            let log_path = log_path_for(path, fallback_instance);
            let ts = format_utc_timestamp(pecofence_core::now_unix());
            let line = format!(
                "{ts} WARN pecofence_watchdog: failed to load session record {}: {err}\n",
                path.display()
            );
            append_log_line(&log_path, &line);
            return;
        }
    };
    let at = pecofence_core::now_unix();
    if record.mark_crashed(pid, at, Some(code)) {
        let log_path = log_path_for(path, record.instance.as_deref().or(fallback_instance));
        if let Err(err) = pecofence_core::session::store(path, &record) {
            let ts = format_utc_timestamp(at);
            let line = format!(
                "{ts} ERROR pecofence_watchdog: failed to store session record {}: {err}\n",
                path.display()
            );
            append_log_line(&log_path, &line);
        }
        let line = format_crash_marker(at, pid, code);
        append_log_line(&log_path, &line);
    }
}

fn log_path_for(session_path: &Path, instance: Option<&str>) -> PathBuf {
    let name = match instance.map(str::trim).filter(|n| !n.is_empty()) {
        Some(n) => format!("pecofence.{n}.log"),
        None => "pecofence.log".to_string(),
    };
    session_path
        .parent()
        .map_or_else(|| PathBuf::from(&name), |dir| dir.join(&name))
}

fn ntstatus_reason(code: u32) -> &'static str {
    match code {
        0xC000_0409 => "FAST_FAIL/OOM_ABORT",
        0xC000_0005 => "ACCESS_VIOLATION",
        0xC000_00FD => "STACK_OVERFLOW",
        0xC000_0374 => "HEAP_CORRUPTION",
        0xC000_013A => "CTRL_C_EXIT",
        0x4001_0004 => "DBG_TERMINATE_PROCESS",
        0xE06D_7363 => "CPP_EXCEPTION",
        _ => "UNKNOWN",
    }
}

fn format_utc_timestamp(unix_secs: i64) -> String {
    let secs = unix_secs.max(0);
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let hour = rem / 3_600;
    let minute = (rem % 3_600) / 60;
    let second = rem % 60;

    // Howard Hinnant's days_from_civil inverse (Gregorian calendar).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };

    format!("{y:04}-{m:02}-{d:02}T{hour:02}:{minute:02}:{second:02}Z")
}

fn format_crash_marker(unix_secs: i64, pid: u32, code: u32) -> String {
    let ts = format_utc_timestamp(unix_secs);
    let reason = ntstatus_reason(code);
    format!("{ts} ERROR pecofence_watchdog: process crashed pid={pid} exit_code=0x{code:08X} ({reason})\n")
}

fn format_hang_marker(unix_secs: i64, pid: u32, duration_s: u64, class_name: &str) -> String {
    let ts = format_utc_timestamp(unix_secs);
    let class = if class_name.is_empty() {
        "unknown"
    } else {
        class_name
    };
    format!(
        "{ts} WARN pecofence_watchdog: ui hang detected pid={pid} duration_s={duration_s} class={class}\n"
    )
}

fn format_hang_recovered_marker(unix_secs: i64, pid: u32, duration_s: u64) -> String {
    let ts = format_utc_timestamp(unix_secs);
    format!("{ts} INFO pecofence_watchdog: hang recovered pid={pid} duration_s={duration_s}\n")
}

fn output_debug_string(message: &str) {
    let wide: Vec<u16> = message.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: `wide` is null-terminated and lives for the duration of the call.
    unsafe {
        OutputDebugStringW(wide.as_ptr());
    }
}

fn append_log_line(log_path: &Path, line: &str) {
    let mut file = match OpenOptions::new().create(true).append(true).open(log_path) {
        Ok(file) => file,
        Err(err) => {
            output_debug_string(&format!(
                "pecofence-watchdog: failed to open log {}: {err}; line={}",
                log_path.display(),
                line.trim_end()
            ));
            return;
        }
    };
    if let Err(err) = file.write_all(line.as_bytes()) {
        output_debug_string(&format!(
            "pecofence-watchdog: failed to write log {}: {err}; line={}",
            log_path.display(),
            line.trim_end()
        ));
        return;
    }
    if let Err(err) = file.sync_all() {
        output_debug_string(&format!(
            "pecofence-watchdog: failed to sync log {}: {err}",
            log_path.display()
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_common_ntstatus_codes() {
        assert_eq!(ntstatus_reason(0xC000_0409), "FAST_FAIL/OOM_ABORT");
        assert_eq!(ntstatus_reason(0xC000_0005), "ACCESS_VIOLATION");
        assert_eq!(ntstatus_reason(0xC000_00FD), "STACK_OVERFLOW");
        assert_eq!(ntstatus_reason(0xC000_0374), "HEAP_CORRUPTION");
        assert_eq!(ntstatus_reason(0xC000_013A), "CTRL_C_EXIT");
        assert_eq!(ntstatus_reason(0x4001_0004), "DBG_TERMINATE_PROCESS");
        assert_eq!(ntstatus_reason(0xE06D_7363), "CPP_EXCEPTION");
        assert_eq!(ntstatus_reason(0x0000_0001), "UNKNOWN");
    }

    #[test]
    fn formats_utc_timestamps() {
        assert_eq!(format_utc_timestamp(0), "1970-01-01T00:00:00Z");
        assert_eq!(format_utc_timestamp(1_700_000_000), "2023-11-14T22:13:20Z");
        assert_eq!(format_utc_timestamp(1_709_164_800), "2024-02-29T00:00:00Z");
    }

    #[test]
    fn formats_crash_marker_line() {
        assert_eq!(
            format_crash_marker(1_700_000_000, 4242, 0xC000_0409),
            "2023-11-14T22:13:20Z ERROR pecofence_watchdog: process crashed pid=4242 exit_code=0xC0000409 (FAST_FAIL/OOM_ABORT)\n"
        );
    }

    #[test]
    fn formats_hang_marker_line() {
        assert_eq!(
            format_hang_marker(1_700_000_000, 4242, 15, "PecoFenceWindow"),
            "2023-11-14T22:13:20Z WARN pecofence_watchdog: ui hang detected pid=4242 duration_s=15 class=PecoFenceWindow\n"
        );
        assert_eq!(
            format_hang_marker(1_700_000_000, 4242, 15, ""),
            "2023-11-14T22:13:20Z WARN pecofence_watchdog: ui hang detected pid=4242 duration_s=15 class=unknown\n"
        );
    }

    #[test]
    fn formats_hang_recovered_marker_line() {
        assert_eq!(
            format_hang_recovered_marker(1_700_000_080, 4242, 80),
            "2023-11-14T22:14:40Z INFO pecofence_watchdog: hang recovered pid=4242 duration_s=80\n"
        );
    }

    #[test]
    fn hang_tracker_requires_threshold_and_rate_limits() {
        let mut tracker = HangTracker::default();
        let t0 = Instant::now();

        assert_eq!(tracker.update(false, t0), None);
        assert_eq!(tracker.update(true, t0), None);
        assert_eq!(tracker.update(true, t0 + Duration::from_secs(10)), None);
        assert_eq!(tracker.update(true, t0 + Duration::from_secs(14)), None);
        assert_eq!(
            tracker.update(true, t0 + Duration::from_secs(15)),
            Some(HangEvent::Hung { duration_s: 15 })
        );
        // Rate-limited within the same hang episode.
        assert_eq!(tracker.update(true, t0 + Duration::from_secs(30)), None);
        assert_eq!(tracker.update(true, t0 + Duration::from_secs(74)), None);
        assert_eq!(
            tracker.update(true, t0 + Duration::from_secs(75)),
            Some(HangEvent::Hung { duration_s: 75 })
        );

        // Recovery emits a recovery event and resets the episode so a new hang logs again after 15s.
        assert_eq!(
            tracker.update(false, t0 + Duration::from_secs(80)),
            Some(HangEvent::Recovered { duration_s: 80 })
        );
        let t1 = t0 + Duration::from_secs(85);
        assert_eq!(tracker.update(true, t1), None);
        assert_eq!(
            tracker.update(true, t1 + Duration::from_secs(15)),
            Some(HangEvent::Hung { duration_s: 15 })
        );
    }

    #[test]
    fn hang_tracker_emits_recovery_only_after_logged_hang() {
        let mut tracker = HangTracker::default();
        let t0 = Instant::now();

        // A brief hang below HANG_THRESHOLD clears silently.
        assert_eq!(tracker.update(true, t0), None);
        assert_eq!(tracker.update(true, t0 + Duration::from_secs(10)), None);
        assert_eq!(tracker.update(false, t0 + Duration::from_secs(12)), None);

        // Once a hang warning has been logged, clearing emits Recovered once.
        let t1 = t0 + Duration::from_secs(20);
        assert_eq!(tracker.update(true, t1), None);
        assert_eq!(
            tracker.update(true, t1 + Duration::from_secs(15)),
            Some(HangEvent::Hung { duration_s: 15 })
        );
        assert_eq!(
            tracker.update(false, t1 + Duration::from_secs(25)),
            Some(HangEvent::Recovered { duration_s: 25 })
        );
        assert_eq!(tracker.update(false, t1 + Duration::from_secs(30)), None);
    }

    #[test]
    fn resolves_log_path_beside_session_record() {
        assert_eq!(
            log_path_for(Path::new("dir/session.json"), None),
            PathBuf::from("dir/pecofence.log")
        );
        assert_eq!(
            log_path_for(Path::new("dir/session.lab.json"), Some("lab")),
            PathBuf::from("dir/pecofence.lab.log")
        );
    }
}
