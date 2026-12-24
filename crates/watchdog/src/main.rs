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

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(pid) = args.first().and_then(|a| a.parse::<u32>().ok()) else {
        return;
    };
    let Some(marker) = args.get(1).map(PathBuf::from) else {
        return;
    };
    let record = args.get(2).map(PathBuf::from);

    // Block until the parent exits. `None`: it could not be opened (already gone), so how it
    // ended is unknown and the record is left as it is.
    let exit_code = process::wait_for_exit_code(pid);
    if let (Some(record), Some(code)) = (record, exit_code) {
        complete_record(&record, pid, code);
    }

    if !marker.exists() {
        return; // clean shutdown restored the icons already
    }
    // Give Explorer a moment, then restore if still hidden. Explorer may be restarting or hung,
    // so keep trying for a while; if it never works the marker stays, and the next start adopts
    // the hidden icons and restores them at exit. A PecoFence started meanwhile takes them
    // over: the icons and the marker are its own then.
    let instance = pecofence_core::brand::var("PECOFENCE_INSTANCE").ok();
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

/// Marks the record crashed when it still belongs to `pid` and records no exit. A clean exit
/// already closed it; a newer instance has replaced it with its own pid.
fn complete_record(path: &Path, pid: u32, code: u32) {
    let Ok(mut record) = pecofence_core::session::load(path) else {
        return;
    };
    let at = pecofence_core::now_unix();
    if record.mark_crashed(pid, at, Some(code)) {
        let _ = pecofence_core::session::store(path, &record);
        let log_path = log_path_for(path, record.instance.as_deref());
        let line = format_crash_marker(at, pid, code);
        append_crash_marker(&log_path, &line);
    }
}

fn log_path_for(session_path: &Path, instance: Option<&str>) -> PathBuf {
    let name = match instance.map(str::trim).filter(|n| !n.is_empty()) {
        Some(n) => format!("pecofence.{n}.log"),
        None => "pecofence.log".to_string(),
    };
    session_path
        .parent()
        .map_or_else(|| PathBuf::from(&name), |dir| dir.join(name))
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

fn append_crash_marker(log_path: &Path, line: &str) {
    let Ok(mut file) = OpenOptions::new().create(true).append(true).open(log_path) else {
        return;
    };
    if file.write_all(line.as_bytes()).is_ok() {
        let _ = file.sync_all();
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
