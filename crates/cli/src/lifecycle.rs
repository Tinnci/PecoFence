//! `status` and `quit`: the running app's lifetime, from its session record
//! (`pecofence_core::session`) and the process itself.

use super::{Env, Failure, Options, Output};
use pecofence_core::session::{self, ExitKind, Session, State};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// Default and largest `quit --wait`, in seconds.
pub const DEFAULT_WAIT: u32 = 30;
pub const MAX_WAIT: u32 = 300;

fn local_dir(env: &Env) -> Result<PathBuf, Failure> {
    (env.var)("LOCALAPPDATA")
        .filter(|value| !value.trim().is_empty())
        .map(|base| Path::new(&base).join("PecoFence"))
        .ok_or_else(|| Failure {
            code: "SESSION_UNAVAILABLE",
            message: "LOCALAPPDATA is not set; the session record lives there".into(),
            action: "Run this on the Windows account that runs PecoFence.".into(),
            exit: 1,
        })
}

fn ago(seconds: i64) -> String {
    let seconds = seconds.max(0);
    match seconds {
        0..60 => format!("{seconds} s"),
        60..3600 => format!("{} min", seconds / 60),
        3600..86_400 => format!("{} h {} min", seconds / 3600, seconds % 3600 / 60),
        _ => format!("{} d {} h", seconds / 86_400, seconds % 86_400 / 3600),
    }
}

fn exit_phrase(kind: Option<ExitKind>) -> &'static str {
    match kind {
        Some(ExitKind::Normal) => "normally after saving",
        Some(ExitKind::PumpFallback) => {
            "after saving; WinUI did not shut down in time, so the native message pump ended it"
        }
        Some(ExitKind::DiscardedChanges) => {
            "after a failed save, discarding the unsaved changes as chosen in its dialog"
        }
        Some(ExitKind::Unclosed) | None => {
            "without its close transaction (Windows session end or a fatal UI error)"
        }
        Some(ExitKind::StartupError) => "with a fatal startup error",
        Some(ExitKind::FatalError) => "with a fatal runtime error",
    }
}

fn exit_key(kind: Option<ExitKind>) -> &'static str {
    match kind {
        Some(ExitKind::Normal) => "normal",
        Some(ExitKind::PumpFallback) => "pumpFallback",
        Some(ExitKind::DiscardedChanges) => "discardedChanges",
        Some(ExitKind::Unclosed) | None => "unclosed",
        Some(ExitKind::StartupError) => "startupError",
        Some(ExitKind::FatalError) => "fatalError",
    }
}

const MAX_CRASH_DUMPS: usize = 5;
const DEGRADED_LOG_LINES: usize = 40;
const DEGRADED_LOG_TAIL_BYTES: u64 = 64 * 1024;
const LOG_SUMMARY_LINES: usize = 200;
const LOG_SUMMARY_TAIL_BYTES: u64 = 64 * 1024;
const LATEST_ISSUE_MAX_CHARS: usize = 200;
const DIAGNOSE_PID_MAX_BYTES: u64 = 4 * 1024 * 1024;
const PREVIOUS_SESSION_MAX_BYTES: u64 = 64 * 1024;

fn state_key(state: State) -> &'static str {
    match state {
        State::Running => "running",
        State::Closing => "closing",
        State::Exited => "exited",
        State::Crashed => "crashed",
    }
}

fn exit_code_reason(code: u32) -> Option<&'static str> {
    match code {
        0xC000_0005 => Some("STATUS_ACCESS_VIOLATION"),
        0xC000_001D => Some("STATUS_ILLEGAL_INSTRUCTION"),
        0xC000_0094 => Some("STATUS_INTEGER_DIVIDE_BY_ZERO"),
        0xC000_0096 => Some("STATUS_PRIVILEGED_INSTRUCTION"),
        0xC000_00FD => Some("STATUS_STACK_OVERFLOW"),
        0xC000_013A => Some("STATUS_CONTROL_C_EXIT"),
        0xC000_0142 => Some("STATUS_DLL_INIT_FAILED"),
        0xC000_0374 => Some("STATUS_HEAP_CORRUPTION"),
        0xC000_0409 => Some("STATUS_STACK_BUFFER_OVERRUN (fast-fail / Rust abort)"),
        0xC000_041D => Some("STATUS_FATAL_USER_CALLBACK_EXCEPTION"),
        0xE06D_7363 => Some("MSVC C++ exception"),
        0x4001_0004 => Some("DBG_TERMINATE_PROCESS"),
        0x8000_0003 => Some("STATUS_BREAKPOINT"),
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CrashDump {
    path: PathBuf,
    bytes: u64,
    modified_at: i64,
    modified_time: Option<std::time::SystemTime>,
    source: &'static str,
    pid: Option<u32>,
}

fn inproc_dump_prefix(instance: Option<&str>) -> String {
    match instance.map(str::trim).filter(|name| !name.is_empty()) {
        Some(name) => format!("crash-{name}-"),
        None => "crash-".to_string(),
    }
}

fn parse_wer_dump_pid(file_name: &str) -> Option<u32> {
    let lower = file_name.to_ascii_lowercase();
    let rest = lower.strip_prefix("pecofence.exe.")?;
    let pid = rest.strip_suffix(".dmp")?;
    pid.parse::<u32>().ok()
}

fn is_crash_dump_match(file_name: &str, prefix: &str) -> bool {
    let lower = file_name.to_ascii_lowercase();
    let prefix_lower = prefix.to_ascii_lowercase();
    lower.starts_with(&prefix_lower) && lower.ends_with(".dmp")
}

/// Discovers crash dump files across `(directory, filename_prefix, source)` triples.
/// Returns at most `limit` entries sorted newest-first by modification time.
fn discover_crash_dumps(dirs: &[(&Path, &str, &'static str)], limit: usize) -> Vec<CrashDump> {
    let mut dumps = Vec::new();
    for (dir, prefix, source) in dirs {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let file_name = entry.file_name();
            let Some(name) = file_name.to_str() else {
                continue;
            };
            if !is_crash_dump_match(name, prefix) {
                continue;
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            let modified_time = meta.modified().ok();
            let modified_at = modified_time
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_secs() as i64);
            let pid = if *source == "wer" {
                parse_wer_dump_pid(name)
            } else {
                None
            };
            dumps.push(CrashDump {
                path: entry.path(),
                bytes: meta.len(),
                modified_at,
                modified_time,
                source,
                pid,
            });
        }
    }
    dumps.sort_by(|a, b| {
        b.modified_time
            .cmp(&a.modified_time)
            .then_with(|| b.path.cmp(&a.path))
    });
    dumps.truncate(limit);
    dumps
}

fn crash_dumps_json(dumps: &[CrashDump], session_pids: &[u32]) -> Vec<Value> {
    dumps
        .iter()
        .map(|d| {
            let matches_session = d.pid.is_some_and(|pid| session_pids.contains(&pid));
            json!({
                "path": d.path.display().to_string(),
                "bytes": d.bytes,
                "modifiedAt": d.modified_at,
                "source": d.source,
                "pid": d.pid,
                "matchesSession": matches_session,
            })
        })
        .collect()
}

fn previous_session_path(dir: &Path, instance: Option<&str>) -> PathBuf {
    match instance.map(str::trim).filter(|name| !name.is_empty()) {
        Some(name) => dir.join(format!("session.{name}.previous.json")),
        None => dir.join("session.previous.json"),
    }
}

fn load_previous_session(path: &Path) -> Option<(Option<u32>, Value)> {
    if !path.is_file() {
        return None;
    }
    let path_str = path.display().to_string();
    if let Ok(record) = session::load(path) {
        let exit = (record.state == State::Exited).then(|| exit_key(record.exit));
        let mut obj = json!({
            "path": path_str,
            "state": state_key(record.state),
            "pid": record.pid,
            "exit": exit,
            "exitCode": record.exit_code,
        });
        if let Some(error) = record.error {
            obj.as_object_mut()
                .unwrap()
                .insert("error".into(), json!(error));
        }
        return Some((Some(record.pid), obj));
    }
    use std::io::Read;
    let mut text = String::new();
    if std::fs::File::open(path)
        .and_then(|f| f.take(PREVIOUS_SESSION_MAX_BYTES).read_to_string(&mut text))
        .is_err()
    {
        return Some((
            None,
            json!({
                "path": path_str,
                "error": "unreadable",
            }),
        ));
    }
    match serde_json::from_str::<Value>(&text) {
        Ok(raw) => {
            let pid = raw.get("pid").and_then(Value::as_u64).and_then(|v| u32::try_from(v).ok());
            let mut obj = json!({
                "path": path_str,
                "state": raw.get("state").cloned().unwrap_or(Value::Null),
                "pid": pid,
                "exit": raw.get("exit").cloned().unwrap_or(Value::Null),
                "exitCode": raw.get("exitCode").cloned().unwrap_or(Value::Null),
            });
            if let Some(error) = raw.get("error").filter(|v| !v.is_null()) {
                obj.as_object_mut()
                    .unwrap()
                    .insert("error".into(), error.clone());
            }
            Some((pid, obj))
        }
        Err(error) => Some((
            None,
            json!({
                "path": path_str,
                "error": format!("invalid JSON: {error}"),
            }),
        )),
    }
}

fn read_diagnose_pid(path: &Path) -> Option<u32> {
    use std::io::Read;
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(DIAGNOSE_PID_MAX_BYTES)
        .read_to_end(&mut bytes)
        .ok()?;
    let val: Value = serde_json::from_slice(&bytes).ok()?;
    val.get("pid")
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
}

fn diagnose_metadata(path: &Path, now: i64, session_pid: Option<u32>) -> (Option<Value>, Option<u32>, bool) {
    let Ok(meta) = std::fs::metadata(path) else {
        return (None, None, false);
    };
    if !meta.is_file() {
        return (None, None, false);
    }
    let modified_at = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64);
    let age_seconds = modified_at.map(|at| (now - at).max(0));
    let pid = read_diagnose_pid(path);
    let stale = match (pid, session_pid) {
        (Some(diag_pid), Some(sess_pid)) => diag_pid != sess_pid,
        _ => false,
    };
    let value = json!({
        "path": path.display().to_string(),
        "modifiedAt": modified_at,
        "ageSeconds": age_seconds,
        "pid": pid,
        "stale": stale,
    });
    (Some(value), pid, stale)
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct RecentLogSummary {
    warn_count: usize,
    error_count: usize,
    panic_count: usize,
    hang_count: usize,
    latest_issue: Option<String>,
}

impl RecentLogSummary {
    fn to_json(&self) -> Value {
        json!({
            "warnCount": self.warn_count,
            "errorCount": self.error_count,
            "panicCount": self.panic_count,
            "hangCount": self.hang_count,
            "latestIssue": self.latest_issue,
        })
    }
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for ch in text.chars().take(max_chars) {
        out.push(ch);
    }
    out
}

fn has_word_token(upper: &str, keyword: &str) -> bool {
    upper
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|tok| tok == keyword)
}

fn has_log_level(upper: &str, level: &str) -> bool {
    if upper
        .split_ascii_whitespace()
        .any(|tok| tok.trim_matches(|c| matches!(c, '[' | ']' | ':' | ',' | '(' | ')')) == level)
    {
        return true;
    }
    let json_pat = format!("\"LEVEL\":\"{level}\"");
    upper.contains(&json_pat)
}

fn summarize_log_lines(lines: &[String]) -> RecentLogSummary {
    let mut summary = RecentLogSummary::default();
    for line in lines {
        let upper = line.to_ascii_uppercase();
        let is_panic = upper.contains("PANIC");
        let is_hang = has_word_token(&upper, "HANG")
            || has_word_token(&upper, "HUNG")
            || has_word_token(&upper, "UNRESPONSIVE")
            || has_word_token(&upper, "FROZEN")
            || upper.contains("WATCHDOG.HANG")
            || upper.contains("APP_HANG");
        let is_error = has_log_level(&upper, "ERROR");
        let is_warn = has_log_level(&upper, "WARN");

        if is_panic {
            summary.panic_count += 1;
        }
        if is_hang {
            summary.hang_count += 1;
        }
        if is_error {
            summary.error_count += 1;
        }
        if is_warn {
            summary.warn_count += 1;
        }
        if is_panic || is_hang || is_error {
            summary.latest_issue = Some(truncate_chars(line.trim(), LATEST_ISSUE_MAX_CHARS));
        }
    }
    summary
}

fn scan_recent_log_summary(path: &Path) -> RecentLogSummary {
    let lines = read_tail_lines(path, LOG_SUMMARY_LINES, LOG_SUMMARY_TAIL_BYTES);
    summarize_log_lines(&lines)
}

fn anomaly(
    code: &'static str,
    severity: &'static str,
    summary: impl Into<String>,
    impact: impl Into<String>,
    next_action: impl Into<String>,
) -> Value {
    json!({
        "code": code,
        "severity": severity,
        "summary": summary.into(),
        "impact": impact.into(),
        "nextAction": next_action.into(),
    })
}

#[allow(clippy::too_many_arguments)]
fn evaluate_health(
    state: &str,
    record: &Session,
    watchdog_alive: Option<bool>,
    diagnose_pid: Option<u32>,
    diagnose_stale: bool,
    log_summary: &RecentLogSummary,
    crash_dumps: &[CrashDump],
    session_pids: &[u32],
) -> (&'static str, Vec<Value>) {
    let mut anomalies = Vec::new();
    let live = matches!(state, "running" | "closing");

    match state {
        "crashed" => {
            let detail = match record.exit_code {
                Some(code) => match exit_code_reason(code) {
                    Some(reason) => format!("0x{code:08X} {reason}"),
                    None => format!("0x{code:08X}"),
                },
                None => "unknown exit code".into(),
            };
            anomalies.push(anomaly(
                "CRASHED",
                "critical",
                format!("PecoFence crashed ({detail})"),
                "Desktop fences stopped until restart",
                "Inspect crash dumps and previous.crash.log before restarting",
            ));
        }
        "endedUnexpectedly" => {
            anomalies.push(anomaly(
                "ENDED_UNEXPECTEDLY",
                "critical",
                format!("PecoFence (pid {}) vanished without an exit record", record.pid),
                "Crash or forced termination went unrecorded by the watchdog",
                "Check Windows Event Viewer and CrashDumps, then restart PecoFence",
            ));
        }
        "exited" => match record.exit {
            Some(ExitKind::StartupError) => anomalies.push(anomaly(
                "STARTUP_ERROR",
                "critical",
                "PecoFence exited with a fatal startup error",
                "App failed to initialize and is not running",
                "Inspect pecofence.log and session error field",
            )),
            Some(ExitKind::FatalError) => anomalies.push(anomaly(
                "FATAL_ERROR",
                "critical",
                "PecoFence exited with a fatal runtime error",
                "App stopped abnormally during execution",
                "Inspect pecofence.log and crash dumps",
            )),
            Some(ExitKind::DiscardedChanges) => anomalies.push(anomaly(
                "DISCARDED_CHANGES",
                "warning",
                "Last exit discarded unsaved workspace changes after a failed save",
                "Recent fence layout or rule edits may have been lost",
                "Verify workspace.v2.json contents and disk permissions",
            )),
            Some(ExitKind::PumpFallback) => anomalies.push(anomaly(
                "PUMP_FALLBACK",
                "warning",
                "WinUI did not shut down cleanly; native message pump forced exit",
                "Shutdown path hung after save committed",
                "Inspect exit logs around native_pump_fallback_after_committed_close",
            )),
            Some(ExitKind::Unclosed) => anomalies.push(anomaly(
                "UNCLOSED_EXIT",
                "warning",
                "Last exit completed without its close transaction",
                "Final state may not have flushed cleanly",
                "Inspect pecofence.log for abrupt shutdown or UI error",
            )),
            Some(ExitKind::Normal) | None => {}
        },
        _ => {}
    }

    if live && !matches!(watchdog_alive, Some(true)) {
        match record.watchdog_pid {
            Some(wpid) => anomalies.push(anomaly(
                "WATCHDOG_DEAD",
                "warning",
                format!("Watchdog (pid {wpid}) is not running while PecoFence is active"),
                "A crash during this session would go unrecorded",
                "Restart PecoFence to re-establish watchdog supervision",
            )),
            None => anomalies.push(anomaly(
                "WATCHDOG_MISSING",
                "warning",
                "No watchdog process recorded while PecoFence is active",
                "A crash during this session would go unrecorded",
                "Restart PecoFence to re-establish watchdog supervision",
            )),
        }
    }

    if record.unsaved {
        anomalies.push(anomaly(
            "UNSAVED_STATE",
            "warning",
            "Session record indicates unsaved workspace changes",
            "Recent edits may not be persisted to workspace.v2.json",
            "Check save errors in pecofence.log and verify config directory permissions",
        ));
    }

    if diagnose_stale && let Some(diag_pid) = diagnose_pid {
        anomalies.push(anomaly(
            "STALE_DIAGNOSE",
            "warning",
            format!("diagnose.json belongs to pid {diag_pid}, not session pid {}", record.pid),
            "Cached diagnostics describe a different process instance",
            "Run `pecofence-cli diagnose --json` to capture a fresh snapshot",
        ));
    }

    if log_summary.panic_count > 0 {
        anomalies.push(anomaly(
            "RECENT_PANIC",
            "critical",
            format!("{} panic line(s) found in recent pecofence.log tail", log_summary.panic_count),
            "Process hit an unrecoverable or caught Rust panic",
            "Inspect recentLogSummary.latestIssue and full pecofence.log",
        ));
    }
    if log_summary.hang_count > 0 {
        anomalies.push(anomaly(
            "RECENT_HANG",
            "warning",
            format!("{} hang/unresponsive line(s) found in recent pecofence.log tail", log_summary.hang_count),
            "UI thread or shutdown path experienced stalls",
            "Inspect recentLogSummary.latestIssue and run `pecofence-cli diagnose`",
        ));
    }
    if log_summary.error_count > 0 {
        anomalies.push(anomaly(
            "RECENT_ERRORS",
            "warning",
            format!("{} ERROR line(s) found in recent pecofence.log tail", log_summary.error_count),
            "Runtime operations reported failures",
            "Inspect recentLogSummary.latestIssue and pecofence.log",
        ));
    }

    let current_dump = crash_dumps.iter().find(|d| d.pid == Some(record.pid));
    let any_session_dump = crash_dumps
        .iter()
        .find(|d| d.pid.is_some_and(|pid| session_pids.contains(&pid)));
    if let Some(dump) = current_dump {
        anomalies.push(anomaly(
            "MATCHING_CRASH_DUMP",
            "critical",
            format!("Crash dump matches current session pid {}: {}", record.pid, dump.path.display()),
            "A crash dump was produced for this session",
            "Analyze the dump file alongside pecofence.log",
        ));
    } else if let Some(dump) = any_session_dump {
        anomalies.push(anomaly(
            "MATCHING_CRASH_DUMP",
            "warning",
            format!(
                "Crash dump matches previous session pid {}: {}",
                dump.pid.unwrap_or_default(),
                dump.path.display()
            ),
            "A recent prior session produced a crash dump",
            "Analyze the dump file and previous.crash.log",
        ));
    }

    let has_critical = anomalies
        .iter()
        .any(|a| a.get("severity").and_then(Value::as_str) == Some("critical"));
    let health = if has_critical || matches!(state, "crashed" | "endedUnexpectedly") {
        "broken"
    } else if !anomalies.is_empty() {
        "degraded"
    } else if state == "exited" {
        "stopped"
    } else {
        "healthy"
    };
    (health, anomalies)
}

fn log_base(dir: &Path, instance: Option<&str>, suffix: &str) -> PathBuf {
    let base = match instance.map(str::trim).filter(|name| !name.is_empty()) {
        Some(name) => format!("pecofence.{name}"),
        None => "pecofence".into(),
    };
    dir.join(format!("{base}.{suffix}"))
}

fn read_tail_lines(path: &Path, max_lines: usize, max_bytes: u64) -> Vec<String> {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut file) = std::fs::File::open(path) else {
        return Vec::new();
    };
    let Ok(len) = file.metadata().map(|m| m.len()) else {
        return Vec::new();
    };
    let start = len.saturating_sub(max_bytes);
    if start > 0 && file.seek(SeekFrom::Start(start)).is_err() {
        return Vec::new();
    }
    let mut buf = Vec::new();
    if file.read_to_end(&mut buf).is_err() {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&buf);
    let mut lines: Vec<&str> = text.lines().collect();
    if start > 0 && !lines.is_empty() {
        // Drop a potentially truncated first line when seeking mid-file.
        lines.remove(0);
    }
    let skip = lines.len().saturating_sub(max_lines);
    lines
        .into_iter()
        .skip(skip)
        .map(str::to_string)
        .collect()
}

fn build_degraded_diagnose(
    dir: &Path,
    instance: Option<&str>,
    diagnose_path: &Path,
    pid: u32,
    env: &Env,
    now: i64,
) -> Output {
    let session_path = session::path(dir, instance);
    let (session_val, watchdog_val) = match session::load(&session_path) {
        Ok(record) => {
            let alive = record
                .is_open()
                .then(|| (env.alive)(record.pid, record.started_at))
                .flatten();
            let wd_alive = record
                .watchdog_pid
                .filter(|_| record.is_open())
                .and_then(|wpid| (env.alive)(wpid, record.started_at));
            let mut s = json!({
                "state": derive(&record, alive),
                "pid": record.pid,
                "version": record.version,
                "startedAt": record.started_at,
                "endedAt": record.ended_at,
                "exit": (record.state == State::Exited).then(|| exit_key(record.exit)),
                "exitCode": record.exit_code,
                "alive": alive,
            });
            if let Some(error) = record.error {
                s.as_object_mut()
                    .unwrap()
                    .insert("error".into(), json!(error));
            }
            let w = json!({
                "pid": record.watchdog_pid,
                "alive": wd_alive,
            });
            (s, w)
        }
        Err(_) => (Value::Null, Value::Null),
    };
    let log_path = log_base(dir, instance, "log");
    let recent_logs = read_tail_lines(&log_path, DEGRADED_LOG_LINES, DEGRADED_LOG_TAIL_BYTES);
    let previous_diagnose = std::fs::read(diagnose_path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
    let has_prev = previous_diagnose.is_some();
    let recent_count = recent_logs.len();
    let (diagnose_meta, _, _) = diagnose_metadata(diagnose_path, now, Some(pid));
    let mut data = json!({
        "degraded": true,
        "reason": "timeout",
        "session": session_val,
        "watchdog": watchdog_val,
        "recentLogs": recent_logs,
    });
    if let Some(prev) = previous_diagnose {
        data.as_object_mut()
            .unwrap()
            .insert("previousDiagnose".into(), prev);
    }
    let text = format!(
        "PecoFence (pid {pid}) diagnose timed out after 2 s; returning degraded snapshot \
         (recentLogs={recent_count}, previousDiagnose={}).\n",
        if has_prev { "present" } else { "absent" }
    );
    let mut meta = json!({
        "readOnly": true,
        "degraded": true,
        "path": diagnose_path.to_string_lossy(),
    });
    if let Some(dm) = diagnose_meta {
        meta.as_object_mut()
            .unwrap()
            .insert("previousDiagnose".into(), dm);
    }
    Output { data, text, meta }
}

fn control_window_exists(title: &str) -> bool {
    #[cfg(windows)]
    {
        use std::ffi::c_void;
        #[link(name = "user32")]
        unsafe extern "system" {
            fn FindWindowW(class: *const u16, title: *const u16) -> *mut c_void;
        }
        let wide: Vec<u16> = title.encode_utf16().chain(Some(0)).collect();
        // SAFETY: null class matches any class; title is NUL-terminated.
        let window = unsafe { FindWindowW(std::ptr::null(), wide.as_ptr()) };
        !window.is_null()
    }
    #[cfg(not(windows))]
    {
        let _ = title;
        false
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileStamp {
    modified: Option<std::time::SystemTime>,
    len: u64,
}

fn file_stamp(path: &Path) -> Option<FileStamp> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    Some(FileStamp {
        modified: meta.modified().ok(),
        len: meta.len(),
    })
}

fn is_fresh_snapshot(previous: Option<FileStamp>, current: Option<FileStamp>) -> bool {
    let Some(curr) = current else {
        return false;
    };
    let Some(prev) = previous else {
        return true;
    };
    match (prev.modified, curr.modified) {
        (Some(pm), Some(cm)) if cm > pm => true,
        _ => curr.len != prev.len,
    }
}

/// The state shown to the user: the record's own, unless the process behind an open record
/// is gone (`endedUnexpectedly`) or cannot be checked (`unverified`).
fn derive(record: &Session, alive: Option<bool>) -> &'static str {
    match (record.state, alive) {
        (State::Exited, _) => "exited",
        (State::Crashed, _) => "crashed",
        (_, Some(false)) => "endedUnexpectedly",
        (_, None) => "unverified",
        (State::Closing, Some(true)) => "closing",
        (State::Running, Some(true)) => "running",
    }
}

pub fn status(options: &Options, env: &Env, now: i64) -> Result<Output, Failure> {
    let dir = local_dir(env)?;
    let path = session::path(&dir, options.instance.as_deref());
    let logs = |name: &str| log_base(&dir, options.instance.as_deref(), name);
    let (current_log, previous_log, previous_crash_log) = (
        logs("log"),
        logs("previous.log"),
        logs("previous.crash.log"),
    );
    let rotated_logs: Vec<String> = ["1", "2", "3"]
        .iter()
        .map(|n| logs(&format!("{n}.log")))
        .filter(|p| p.is_file())
        .map(|p| p.display().to_string())
        .collect();
    let diagnose_path = dir.join(pecofence_shell_contract::diagnose_file_name(
        options.instance.as_deref(),
    ));
    let prev_session_path = previous_session_path(&dir, options.instance.as_deref());
    let previous_session = load_previous_session(&prev_session_path);
    let meta = json!({ "record": path.display().to_string(), "readOnly": true });
    let record = match session::load(&path) {
        Ok(record) => record,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Output {
                data: json!({
                    "state": "noRecord",
                    "health": "stopped",
                    "anomalies": [],
                }),
                text: format!(
                    "No session record at {}.\nPecoFence has not run since lifecycle records \
                     were added (or under this --instance).\n",
                    path.display()
                ),
                meta,
            });
        }
        Err(error) => {
            return Err(Failure {
                code: "SESSION_INVALID",
                message: format!("{}: {error}", path.display()),
                action: "PecoFence rewrites the record when it next starts.".into(),
                exit: 1,
            });
        }
    };
    let (diagnose_meta, diagnose_pid, diagnose_stale) =
        diagnose_metadata(&diagnose_path, now, Some(record.pid));
    let recent_log_summary = scan_recent_log_summary(&current_log);
    let alive = record
        .is_open()
        .then(|| (env.alive)(record.pid, record.started_at))
        .flatten();
    let state = derive(&record, alive);
    let watchdog_alive = record
        .watchdog_pid
        .filter(|_| record.is_open())
        .and_then(|pid| (env.alive)(pid, record.started_at));
    let workspace = Path::new(&record.config_dir).join("workspace.v2.json");
    let saved_at = std::fs::metadata(&workspace)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64);
    let wer_dir = dir.parent().map(|base| base.join("CrashDumps"));
    let inproc_prefix = inproc_dump_prefix(options.instance.as_deref());
    let mut dump_dirs: Vec<(&Path, &str, &'static str)> =
        vec![(&dir, inproc_prefix.as_str(), "inproc")];
    if let Some(ref wer) = wer_dir {
        dump_dirs.push((wer.as_path(), "pecofence.exe.", "wer"));
    }
    let crash_dumps = discover_crash_dumps(&dump_dirs, MAX_CRASH_DUMPS);
    let mut session_pids = vec![record.pid];
    if let Some((Some(prev_pid), _)) = &previous_session
        && *prev_pid != record.pid
    {
        session_pids.push(*prev_pid);
    }
    let live = matches!(state, "running" | "closing");
    let (health, anomalies) = evaluate_health(
        state,
        &record,
        watchdog_alive,
        diagnose_pid,
        diagnose_stale,
        &recent_log_summary,
        &crash_dumps,
        &session_pids,
    );
    let mut data = json!({
        "health": health,
        "anomalies": anomalies,
        "state": state,
        "pid": record.pid,
        "instance": record.instance,
        "version": record.version,
        "exe": record.exe,
        "startedAt": record.started_at,
        "uptimeSeconds": live.then(|| now - record.started_at),
        "endedAt": record.ended_at,
        "exit": (record.state == State::Exited).then(|| exit_key(record.exit)),
        "unsaved": record.unsaved,
        "exitCode": record.exit_code,
        "exitCodeHex": record.exit_code.map(|code| format!("0x{code:08X}")),
        "exitCodeReason": record.exit_code.and_then(exit_code_reason),
        "crashDumps": crash_dumps_json(&crash_dumps, &session_pids),
        "watchdog": { "pid": record.watchdog_pid, "alive": watchdog_alive },
        "workspace": { "path": workspace.display().to_string(), "savedAt": saved_at },
        "logs": {
            "current": current_log.display().to_string(),
            "previous": previous_log.is_file().then(|| previous_log.display().to_string()),
            "previousCrash": previous_crash_log.is_file().then(|| previous_crash_log.display().to_string()),
            "rotated": rotated_logs,
        },
        "recentLogSummary": recent_log_summary.to_json(),
        "diagnose": diagnose_meta,
    });
    if let Some(ref error) = record.error {
        data.as_object_mut()
            .unwrap()
            .insert("error".into(), json!(error));
    }
    if let Some((_, ref prev_json)) = previous_session {
        data.as_object_mut()
            .unwrap()
            .insert("previousSession".into(), prev_json.clone());
    }
    let ended = record.ended_at.map(|at| ago(now - at)).unwrap_or_default();
    let mut text = match state {
        "running" | "closing" => format!(
            "PecoFence is {state} (pid {}, {}, up {}){}\n",
            record.pid,
            record.version,
            ago(now - record.started_at),
            if state == "closing" {
                "; it is waiting for the final save or a save-failure decision"
            } else {
                ""
            }
        ),
        "exited" => format!(
            "PecoFence exited {ended} ago, {}{}.\n",
            exit_phrase(record.exit),
            if record.unsaved {
                "; changes were not saved"
            } else {
                ""
            }
        ),
        "crashed" => format!(
            "PecoFence crashed {ended} ago (exit code {}); the watchdog recorded it.\n",
            match record.exit_code {
                Some(code) => match exit_code_reason(code) {
                    Some(reason) => format!("0x{code:08X} {reason}"),
                    None => format!("0x{code:08X}"),
                },
                None => "unknown".into(),
            }
        ),
        "endedUnexpectedly" => format!(
            "PecoFence (pid {}) is gone without an exit record: it was ended together with its \
             watchdog, or Windows stopped.\n",
            record.pid
        ),
        _ => format!(
            "PecoFence was running as pid {} (cannot check processes on this platform).\n",
            record.pid
        ),
    };
    text.push_str(&format!("  health:     {health}\n"));
    if !anomalies.is_empty() {
        let codes: Vec<&str> = anomalies
            .iter()
            .take(3)
            .filter_map(|a| a.get("code").and_then(Value::as_str))
            .collect();
        if anomalies.len() == 1 {
            let summary = anomalies[0]
                .get("summary")
                .and_then(Value::as_str)
                .unwrap_or("");
            text.push_str(&format!("  anomalies:  {} ({summary})\n", codes[0]));
        } else {
            text.push_str(&format!(
                "  anomalies:  {} ({} total)\n",
                codes.join(", "),
                anomalies.len()
            ));
        }
    }
    text.push_str(&format!("  exe:        {}\n", record.exe));
    text.push_str(&format!(
        "  workspace:  {}{}\n",
        workspace.display(),
        saved_at.map_or(String::new(), |at| format!(
            " (saved {} ago)",
            ago(now - at)
        ))
    ));
    if live {
        text.push_str(&format!(
            "  watchdog:   {}\n",
            match (record.watchdog_pid, watchdog_alive) {
                (Some(pid), Some(true)) => format!("pid {pid}, watching"),
                (Some(pid), _) => format!("pid {pid}, not running: a crash would go unrecorded"),
                (None, _) => "not started: a crash would go unrecorded".into(),
            }
        ));
    }
    if let Some(ref error) = record.error {
        text.push_str(&format!("  error:      {error}\n"));
    }
    if let Some((_, ref prev)) = previous_session {
        let prev_state = prev.get("state").and_then(Value::as_str).unwrap_or("unknown");
        let prev_pid = prev
            .get("pid")
            .and_then(Value::as_u64)
            .map_or_else(|| "?".into(), |p| p.to_string());
        let prev_err = prev
            .get("error")
            .and_then(Value::as_str)
            .map_or_else(String::new, |e| format!(", error={e}"));
        text.push_str(&format!(
            "  prev sess:  state={prev_state} pid={prev_pid}{prev_err}\n"
        ));
    }
    text.push_str(&format!("  log:        {}\n", current_log.display()));
    if previous_log.is_file() {
        text.push_str(&format!("  previous:   {}\n", previous_log.display()));
    }
    if previous_crash_log.is_file() {
        text.push_str(&format!(
            "  prev crash: {}\n",
            previous_crash_log.display()
        ));
    }
    if !rotated_logs.is_empty() {
        text.push_str(&format!("  rotated:    {} file(s)\n", rotated_logs.len()));
    }
    if let Some(ref dm) = diagnose_meta
        && let Some(age) = dm.get("ageSeconds").and_then(Value::as_i64)
    {
        let stale_note = if diagnose_stale {
            format!(
                " [stale: pid {} != {}]",
                diagnose_pid.unwrap_or_default(),
                record.pid
            )
        } else {
            String::new()
        };
        text.push_str(&format!(
            "  diagnose:   {} ({} ago){stale_note}\n",
            diagnose_path.display(),
            ago(age)
        ));
    }
    if let Some(latest) = crash_dumps.first() {
        text.push_str(&format!(
            "  dumps:      {} found (latest: {}, {} B, {} ago)\n",
            crash_dumps.len(),
            latest.path.display(),
            latest.bytes,
            ago(now - latest.modified_at)
        ));
    }
    Ok(Output { data, text, meta })
}

pub fn quit(options: &Options, env: &Env) -> Result<Output, Failure> {
    let title = pecofence_shell_contract::control_title(options.instance.as_deref());
    let meta = json!({ "readOnly": false, "forceKill": false });
    let Some(pid) = (env.request_quit)(&title) else {
        return Ok(Output {
            data: json!({ "requested": false, "state": "notRunning" }),
            text: "PecoFence is not running; nothing to close.\n".into(),
            meta,
        });
    };
    let wait = options.wait.unwrap_or(DEFAULT_WAIT);
    if wait == 0 {
        return Ok(Output {
            data: json!({ "requested": true, "pid": pid, "waited": false }),
            text: format!(
                "Asked PecoFence (pid {pid}) to save and exit; not waiting. \
                 `pecofence-cli status` shows when it has.\n"
            ),
            meta,
        });
    }
    if (env.wait_exit)(pid, wait.saturating_mul(1000)) == Some(false) {
        return Err(Failure {
            code: "QUIT_TIMEOUT",
            message: format!("PecoFence (pid {pid}) is still closing after {wait} s"),
            action: "It may be waiting for a save-failure decision in its window; answer it, or \
                     run quit again with a longer --wait. This tool never force-closes."
                .into(),
            exit: 1,
        });
    }
    let record = local_dir(env)
        .ok()
        .map(|dir| session::path(&dir, options.instance.as_deref()))
        .and_then(|path| session::load(&path).ok())
        .filter(|record| record.pid == pid && !record.is_open());
    let (exit, unsaved): (Value, bool) = match &record {
        Some(record) => (json!(exit_key(record.exit)), record.unsaved),
        None => (Value::Null, false),
    };
    let text = match &record {
        Some(record) => format!(
            "PecoFence (pid {pid}) exited {}{}.\n",
            exit_phrase(record.exit),
            if record.unsaved {
                "; changes were not saved"
            } else {
                ""
            }
        ),
        None => format!("PecoFence (pid {pid}) exited; it left no exit record.\n"),
    };
    Ok(Output {
        data: json!({ "requested": true, "pid": pid, "waited": true, "exited": true,
                      "exit": exit, "unsaved": unsaved }),
        text,
        meta,
    })
}

pub(crate) fn set_log_level(options: &Options, env: &Env) -> Result<Output, Failure> {
    let raw = options
        .level
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            Failure::usage("log needs a level (error|warn|info|debug|trace) or EnvFilter directive")
        })?;
    if raw.len() > 1024 || raw.chars().any(char::is_control) {
        return Err(Failure::usage(
            "log filter directive must be <= 1024 printable characters",
        ));
    }
    let title = pecofence_shell_contract::control_title(options.instance.as_deref());
    let (pid, applied_filter) = if let Some(level) =
        pecofence_shell_contract::LogLevel::from_cli_name(raw)
    {
        let Some(pid) = crate::process::set_log_level(&title, level) else {
            return Err(Failure {
                code: "NOT_RUNNING",
                message: "PecoFence is not running".into(),
                action: "Start PecoFence first, or pass --instance NAME for a named instance."
                    .into(),
                exit: 1,
            });
        };
        (pid, level.cli_name().to_string())
    } else {
        if !raw.contains('=') && !raw.contains(',') {
            return Err(Failure::usage(format!(
                "unknown log level {raw:?}; use error, warn, info, debug, trace, or a module filter like info,pecofence::anchor=debug"
            )));
        }
        if !control_window_exists(&title) {
            return Err(Failure {
                code: "NOT_RUNNING",
                message: "PecoFence is not running".into(),
                action: "Start PecoFence first, or pass --instance NAME for a named instance."
                    .into(),
                exit: 1,
            });
        }
        let dir = local_dir(env)?;
        std::fs::create_dir_all(&dir).map_err(|e| Failure {
            code: "LOG_FILTER_WRITE_FAILED",
            message: format!("cannot create {}: {e}", dir.display()),
            action: "Check LOCALAPPDATA permissions and retry.".into(),
            exit: 1,
        })?;
        let filter_path = dir.join(pecofence_shell_contract::log_filter_file_name(
            options.instance.as_deref(),
        ));
        std::fs::write(&filter_path, format!("{raw}\n")).map_err(|e| Failure {
            code: "LOG_FILTER_WRITE_FAILED",
            message: format!("cannot write {}: {e}", filter_path.display()),
            action: "Check LOCALAPPDATA permissions and retry.".into(),
            exit: 1,
        })?;
        let Some(pid) = crate::process::reload_log_filter(&title) else {
            return Err(Failure {
                code: "NOT_RUNNING",
                message: "PecoFence is not running".into(),
                action: "Start PecoFence first, or pass --instance NAME for a named instance."
                    .into(),
                exit: 1,
            });
        };
        (pid, raw.to_string())
    };
    let log_path = local_dir(env).ok().map(|dir| {
        let name = match options.instance.as_deref().map(str::trim) {
            Some(n) if !n.is_empty() => format!("pecofence.{n}.log"),
            _ => "pecofence.log".to_string(),
        };
        dir.join(name).to_string_lossy().into_owned()
    });
    let text = format!("Updated PecoFence (pid {pid}) log filter to {applied_filter}.\n");
    Ok(Output {
        data: json!({
            "applied": true,
            "pid": pid,
            "filter": applied_filter,
            "level": applied_filter,
            "log": log_path,
        }),
        text,
        meta: json!({ "readOnly": false }),
    })
}

pub(crate) fn diagnose(options: &Options, env: &Env) -> Result<Output, Failure> {
    let dir = local_dir(env)?;
    let path = dir.join(pecofence_shell_contract::diagnose_file_name(
        options.instance.as_deref(),
    ));
    let previous = file_stamp(&path);
    let title = pecofence_shell_contract::control_title(options.instance.as_deref());
    let Some(pid) = crate::process::request_diagnose(&title) else {
        return Err(Failure {
            code: "NOT_RUNNING",
            message: "PecoFence is not running".into(),
            action: "Start PecoFence first, or pass --instance NAME for a named instance.".into(),
            exit: 1,
        });
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    let mut updated = false;
    while std::time::Instant::now() < deadline {
        if is_fresh_snapshot(previous, file_stamp(&path)) {
            updated = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(40));
    }
    if !updated {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        return Ok(build_degraded_diagnose(
            &dir,
            options.instance.as_deref(),
            &path,
            pid,
            env,
            now,
        ));
    }
    let bytes = std::fs::read(&path).map_err(|e| Failure {
        code: "DIAGNOSE_TIMEOUT",
        message: format!(
            "PecoFence (pid {pid}) did not write {} within 2 s: {e}",
            path.display()
        ),
        action: "Verify the running PecoFence build supports WM_APP_DIAGNOSE and is responsive."
            .into(),
        exit: 1,
    })?;
    let snapshot: Value = serde_json::from_slice(&bytes).map_err(|e| Failure {
        code: "DIAGNOSE_INVALID",
        message: format!("invalid diagnose JSON at {}: {e}", path.display()),
        action: "Re-run `pecofence-cli diagnose --json`.".into(),
        exit: 1,
    })?;
    let filter = snapshot
        .get("logFilter")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    let recent = snapshot
        .get("recentLogs")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    let zorder = snapshot
        .pointer("/anchor/zorder")
        .and_then(Value::as_str)
        .unwrap_or("");
    let text = format!(
        "PecoFence (pid {pid}) diagnose snapshot (filter={filter}, recentLogs={recent}):\n{zorder}\n"
    );
    Ok(Output {
        data: snapshot,
        text,
        meta: json!({ "readOnly": true, "path": path.to_string_lossy() }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "pecofence-lifecycle-{name}-{}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn decodes_common_ntstatus_exit_codes() {
        assert_eq!(
            exit_code_reason(0xC000_0409),
            Some("STATUS_STACK_BUFFER_OVERRUN (fast-fail / Rust abort)")
        );
        assert_eq!(
            exit_code_reason(0xC000_0005),
            Some("STATUS_ACCESS_VIOLATION")
        );
        assert_eq!(
            exit_code_reason(0xC000_00FD),
            Some("STATUS_STACK_OVERFLOW")
        );
        assert_eq!(
            exit_code_reason(0xC000_0374),
            Some("STATUS_HEAP_CORRUPTION")
        );
        assert_eq!(
            exit_code_reason(0xC000_001D),
            Some("STATUS_ILLEGAL_INSTRUCTION")
        );
        assert_eq!(
            exit_code_reason(0xC000_0094),
            Some("STATUS_INTEGER_DIVIDE_BY_ZERO")
        );
        assert_eq!(exit_code_reason(0xE06D_7363), Some("MSVC C++ exception"));
        assert_eq!(
            exit_code_reason(0x4001_0004),
            Some("DBG_TERMINATE_PROCESS")
        );
        assert_eq!(
            exit_code_reason(0xC000_013A),
            Some("STATUS_CONTROL_C_EXIT")
        );
        assert_eq!(exit_code_reason(0), None);
        assert_eq!(exit_code_reason(0x1234_5678), None);
    }

    #[test]
    fn discovers_and_caps_crash_dumps_newest_first() {
        let root = TempDir::new("dumps");
        let app_dir = root.0.join("PecoFence");
        let wer_dir = root.0.join("CrashDumps");
        std::fs::create_dir_all(&app_dir).unwrap();
        std::fs::create_dir_all(&wer_dir).unwrap();

        let write_file = |dir: &Path, name: &str, len: usize| {
            let path = dir.join(name);
            std::fs::write(&path, vec![0u8; len]).unwrap();
            path
        };

        // Non-matching entries must be ignored.
        write_file(&app_dir, "pecofence.log", 10);
        write_file(&app_dir, "other.dmp", 10);
        write_file(&wer_dir, "explorer.exe.999.dmp", 10);
        std::fs::create_dir_all(app_dir.join("crash-dir.dmp")).unwrap();

        // Create 6 matching dumps with small sleeps so mtime strictly increases.
        let mut expected_names = Vec::new();
        for (idx, (dir, name)) in [
            (&app_dir, "crash-1.dmp"),
            (&wer_dir, "pecofence.exe.100.dmp"),
            (&app_dir, "crash-2.dmp"),
            (&wer_dir, "PecoFence.exe.200.dmp"),
            (&app_dir, "crash-3.dmp"),
            (&wer_dir, "pecofence.exe.300.dmp"),
        ]
        .into_iter()
        .enumerate()
        {
            write_file(dir, name, (idx + 1) * 100);
            expected_names.push(name);
            std::thread::sleep(Duration::from_millis(15));
        }

        let dumps = discover_crash_dumps(
            &[(&app_dir, "crash-", "inproc"), (&wer_dir, "pecofence.exe.", "wer")],
            MAX_CRASH_DUMPS,
        );
        assert_eq!(dumps.len(), MAX_CRASH_DUMPS);
        let found_names: Vec<_> = dumps
            .iter()
            .map(|d| d.path.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        // Newest-first, capped at 5 (oldest `crash-1.dmp` dropped).
        let expected_top_5: Vec<_> = expected_names.into_iter().rev().take(5).collect();
        assert_eq!(found_names, expected_top_5);
        assert_eq!(dumps[0].bytes, 600);
        assert_eq!(dumps[0].source, "wer");
        assert_eq!(dumps[0].pid, Some(300));
        assert!(dumps[0].modified_at >= dumps[4].modified_at);
        let json_dumps = crash_dumps_json(&dumps, &[300]);
        assert_eq!(json_dumps[0]["source"], "wer");
        assert_eq!(json_dumps[0]["pid"], 300);
        assert_eq!(json_dumps[0]["matchesSession"], true);
        assert_eq!(json_dumps[1]["source"], "inproc");
        assert!(json_dumps[1]["pid"].is_null());
        assert_eq!(json_dumps[1]["matchesSession"], false);
    }

    #[test]
    fn parses_wer_dump_pid_and_filters_inproc_prefix_by_instance() {
        assert_eq!(parse_wer_dump_pid("pecofence.exe.1234.dmp"), Some(1234));
        assert_eq!(parse_wer_dump_pid("PecoFence.EXE.42.DMP"), Some(42));
        assert_eq!(parse_wer_dump_pid("pecofence.exe.notapid.dmp"), None);
        assert_eq!(parse_wer_dump_pid("crash-1234.dmp"), None);

        assert_eq!(inproc_dump_prefix(None), "crash-");
        assert_eq!(inproc_dump_prefix(Some("  ")), "crash-");
        assert_eq!(inproc_dump_prefix(Some("lab")), "crash-lab-");

        let root = TempDir::new("instance-dumps");
        std::fs::write(root.0.join("crash-lab-1.dmp"), b"a").unwrap();
        std::fs::write(root.0.join("crash-other-2.dmp"), b"b").unwrap();
        std::fs::write(root.0.join("crash-3.dmp"), b"c").unwrap();
        let prefix = inproc_dump_prefix(Some("lab"));
        let dumps = discover_crash_dumps(&[(&root.0, prefix.as_str(), "inproc")], MAX_CRASH_DUMPS);
        assert_eq!(dumps.len(), 1);
        assert_eq!(
            dumps[0].path.file_name().unwrap().to_string_lossy(),
            "crash-lab-1.dmp"
        );
        assert_eq!(dumps[0].source, "inproc");
        assert_eq!(dumps[0].pid, None);
    }

    #[test]
    fn status_surfaces_error_previous_session_logs_and_diagnose_meta() {
        let root = TempDir::new("status-rich");
        let app_dir = root.0.join("PecoFence");
        let wer_dir = root.0.join("CrashDumps");
        std::fs::create_dir_all(&app_dir).unwrap();
        std::fs::create_dir_all(&wer_dir).unwrap();

        let mut prev = Session::running(
            None,
            111,
            Path::new(r"C:\PecoFence\pecofence.exe"),
            &root.0,
            1_000,
        );
        prev.state = State::Crashed;
        prev.ended_at = Some(1_050);
        prev.exit_code = Some(0xC000_0005);
        prev.error = Some("access violation".into());
        session::store(&app_dir.join("session.previous.json"), &prev).unwrap();

        let mut curr = Session::running(
            None,
            222,
            Path::new(r"C:\PecoFence\pecofence.exe"),
            &root.0,
            1_100,
        );
        curr.state = State::Exited;
        curr.ended_at = Some(1_110);
        curr.exit = Some(ExitKind::StartupError);
        curr.error = Some("WinUI init failed".into());
        session::store(&app_dir.join("session.json"), &curr).unwrap();

        std::fs::write(app_dir.join("pecofence.log"), "line1\n").unwrap();
        std::fs::write(app_dir.join("pecofence.previous.crash.log"), "crash\n").unwrap();
        std::fs::write(app_dir.join("pecofence.1.log"), "rot1\n").unwrap();
        std::fs::write(app_dir.join("pecofence.3.log"), "rot3\n").unwrap();
        std::fs::write(app_dir.join("diagnose.json"), r#"{"ok":true}"#).unwrap();
        std::fs::write(wer_dir.join("pecofence.exe.111.dmp"), b"wer1").unwrap();
        std::fs::write(wer_dir.join("pecofence.exe.999.dmp"), b"wer2").unwrap();

        let local_app_data = root.0.display().to_string();
        let env = Env {
            var: Box::new(move |key| (key == "LOCALAPPDATA").then(|| local_app_data.clone())),
            exe_dir: None,
            alive: Box::new(|_, _| Some(false)),
            request_quit: Box::new(|_| None),
            wait_exit: Box::new(|_, _| None),
        };
        let out = status(&Options::default(), &env, 2_000).unwrap();
        assert_eq!(out.data["error"], "WinUI init failed");
        assert_eq!(out.data["previousSession"]["pid"], 111);
        assert_eq!(out.data["previousSession"]["state"], "crashed");
        assert_eq!(out.data["previousSession"]["error"], "access violation");
        assert!(out.data["logs"]["previousCrash"].is_string());
        assert_eq!(out.data["logs"]["rotated"].as_array().unwrap().len(), 2);
        assert!(out.data["diagnose"]["path"].is_string());
        assert!(out.data["diagnose"]["ageSeconds"].is_number());
        let dumps = out.data["crashDumps"].as_array().unwrap();
        let matched = dumps.iter().find(|d| d["pid"] == 111).unwrap();
        assert_eq!(matched["matchesSession"], true);
        let unmatched = dumps.iter().find(|d| d["pid"] == 999).unwrap();
        assert_eq!(unmatched["matchesSession"], false);
        assert!(out.text.contains("error:      WinUI init failed"));
        assert!(out.text.contains("prev crash:"));
    }

    #[test]
    fn degraded_diagnose_includes_session_tail_and_previous_snapshot() {
        let root = TempDir::new("degraded-diag");
        let mut sess = Session::running(
            None,
            321,
            Path::new(r"C:\PecoFence\pecofence.exe"),
            &root.0,
            1_000,
        );
        sess.watchdog_pid = Some(654);
        session::store(&root.0.join("session.json"), &sess).unwrap();

        let log_lines: String = (1..=50).map(|i| format!("log line {i}\n")).collect();
        std::fs::write(root.0.join("pecofence.log"), log_lines).unwrap();
        let diag_path = root.0.join("diagnose.json");
        std::fs::write(&diag_path, r#"{"logFilter":"debug","marker":7}"#).unwrap();

        let env = Env {
            var: Box::new(|_| None),
            exe_dir: None,
            alive: Box::new(|pid, _| Some(pid == 321 || pid == 654)),
            request_quit: Box::new(|_| None),
            wait_exit: Box::new(|_, _| None),
        };
        let out = build_degraded_diagnose(&root.0, None, &diag_path, 321, &env, 1_200);
        assert_eq!(out.meta["degraded"], true);
        assert_eq!(out.data["degraded"], true);
        assert_eq!(out.data["reason"], "timeout");
        assert_eq!(out.data["session"]["pid"], 321);
        assert_eq!(out.data["watchdog"]["pid"], 654);
        assert_eq!(out.data["watchdog"]["alive"], true);
        let recent = out.data["recentLogs"].as_array().unwrap();
        assert_eq!(recent.len(), 40);
        assert_eq!(recent[0], "log line 11");
        assert_eq!(recent[39], "log line 50");
        assert_eq!(out.data["previousDiagnose"]["marker"], 7);
    }

    #[test]
    fn fresh_snapshot_detects_new_or_updated_files() {
        let t0 = UNIX_EPOCH + Duration::from_secs(1_000);
        let t1 = t0 + Duration::from_secs(1);
        let prev = Some(FileStamp {
            modified: Some(t0),
            len: 50,
        });
        assert!(!is_fresh_snapshot(None, None));
        assert!(is_fresh_snapshot(None, prev));
        assert!(!is_fresh_snapshot(prev, prev));
        assert!(!is_fresh_snapshot(prev, None));
        assert!(is_fresh_snapshot(
            prev,
            Some(FileStamp {
                modified: Some(t1),
                len: 50,
            })
        ));
        assert!(is_fresh_snapshot(
            prev,
            Some(FileStamp {
                modified: Some(t0),
                len: 51,
            })
        ));
        assert!(!is_fresh_snapshot(
            prev,
            Some(FileStamp {
                modified: Some(SystemTime::UNIX_EPOCH + Duration::from_secs(999)),
                len: 50,
            })
        ));
    }

    #[test]
    fn discover_crash_dumps_returns_empty_for_missing_dirs() {
        let missing = Path::new("/nonexistent/pecofence/crash/dumps");
        let dumps = discover_crash_dumps(&[(missing, "crash-", "inproc")], MAX_CRASH_DUMPS);
        assert!(dumps.is_empty());
    }

    #[test]
    fn tail_scan_counts_issues_and_truncates_latest_issue() {
        let root = TempDir::new("log-summary");
        let log_path = root.0.join("pecofence.log");
        let long_error = format!("2026-12-24T03:00:00Z ERROR pecofence::io: {}", "x".repeat(260));
        let mut content = String::new();
        // Push an early error beyond the 200-line window so it must be excluded.
        content.push_str("2026-12-24T01:00:00Z ERROR old: outside window\n");
        for i in 0..195 {
            // Word "changed" must not trigger hang detection.
            content.push_str(&format!(
                "2026-12-24T02:00:00Z INFO pecofence::app: wallpaper changed #{i}\n"
            ));
        }
        content.push_str("2026-12-24T02:59:00Z WARN pecofence::save: slow save\n");
        content.push_str("2026-12-24T02:59:10Z WARN pecofence::ui: frame drop\n");
        content.push_str("2026-12-24T02:59:20Z ERROR pecofence::watchdog: watchdog.hang detected\n");
        content.push_str("2026-12-24T02:59:30Z ERROR pecofence::core: thread panicked at foo.rs:1\n");
        content.push_str(&long_error);
        content.push('\n');
        std::fs::write(&log_path, content).unwrap();

        let summary = scan_recent_log_summary(&log_path);
        assert_eq!(summary.warn_count, 2);
        assert_eq!(summary.error_count, 3);
        assert_eq!(summary.hang_count, 1);
        assert_eq!(summary.panic_count, 1);
        let latest = summary.latest_issue.as_deref().unwrap();
        assert_eq!(latest.chars().count(), LATEST_ISSUE_MAX_CHARS);
        assert!(latest.starts_with("2026-12-24T03:00:00Z ERROR pecofence::io: "));
    }

    #[test]
    fn health_and_anomalies_cover_all_verdicts() {
        let root = TempDir::new("health-verdicts");
        let make_session = |pid: u32| {
            Session::running(
                None,
                pid,
                Path::new(r"C:\PecoFence\pecofence.exe"),
                &root.0,
                1_000,
            )
        };
        let empty_log = RecentLogSummary::default();

        // Healthy running session with live watchdog and no issues.
        let mut s = make_session(100);
        s.watchdog_pid = Some(101);
        let (health, anomalies) = evaluate_health(
            "running", &s, Some(true), Some(100), false, &empty_log, &[], &[100],
        );
        assert_eq!(health, "healthy");
        assert!(anomalies.is_empty());

        // Clean exited session is stopped.
        let mut s = make_session(100);
        s.state = State::Exited;
        s.exit = Some(ExitKind::Normal);
        let (health, anomalies) = evaluate_health(
            "exited", &s, None, None, false, &empty_log, &[], &[100],
        );
        assert_eq!(health, "stopped");
        assert!(anomalies.is_empty());

        // Degraded: dead watchdog + unsaved + stale diagnose + recent hang/error.
        let mut s = make_session(200);
        s.watchdog_pid = Some(201);
        s.unsaved = true;
        let degraded_log = RecentLogSummary {
            warn_count: 1,
            error_count: 2,
            panic_count: 0,
            hang_count: 1,
            latest_issue: Some("hang".into()),
        };
        let (health, anomalies) = evaluate_health(
            "running",
            &s,
            Some(false),
            Some(999),
            true,
            &degraded_log,
            &[],
            &[200],
        );
        assert_eq!(health, "degraded");
        let codes: Vec<&str> = anomalies
            .iter()
            .filter_map(|a| a.get("code").and_then(Value::as_str))
            .collect();
        assert!(codes.contains(&"WATCHDOG_DEAD"));
        assert!(codes.contains(&"UNSAVED_STATE"));
        assert!(codes.contains(&"STALE_DIAGNOSE"));
        assert!(codes.contains(&"RECENT_HANG"));
        assert!(codes.contains(&"RECENT_ERRORS"));

        // Broken: crashed + recent panic + matching dump for current session pid.
        let mut s = make_session(300);
        s.state = State::Crashed;
        s.exit_code = Some(0xC000_0005);
        let panic_log = RecentLogSummary {
            panic_count: 1,
            ..Default::default()
        };
        let dump = CrashDump {
            path: root.0.join("pecofence.exe.300.dmp"),
            bytes: 1024,
            modified_at: 1_050,
            modified_time: None,
            source: "wer",
            pid: Some(300),
        };
        let (health, anomalies) = evaluate_health(
            "crashed",
            &s,
            None,
            Some(300),
            false,
            &panic_log,
            &[dump],
            &[300],
        );
        assert_eq!(health, "broken");
        let codes: Vec<&str> = anomalies
            .iter()
            .filter_map(|a| a.get("code").and_then(Value::as_str))
            .collect();
        assert!(codes.contains(&"CRASHED"));
        assert!(codes.contains(&"RECENT_PANIC"));
        assert!(codes.contains(&"MATCHING_CRASH_DUMP"));
    }

    #[test]
    fn status_detects_stale_diagnose_pid() {
        let root = TempDir::new("stale-diag");
        let app_dir = root.0.join("PecoFence");
        std::fs::create_dir_all(&app_dir).unwrap();

        let mut sess = Session::running(
            None,
            444,
            Path::new(r"C:\PecoFence\pecofence.exe"),
            &root.0,
            1_000,
        );
        sess.watchdog_pid = Some(555);
        session::store(&app_dir.join("session.json"), &sess).unwrap();
        std::fs::write(app_dir.join("diagnose.json"), r#"{"pid":123}"#).unwrap();

        let local_app_data = root.0.display().to_string();
        let env = Env {
            var: Box::new(move |key| (key == "LOCALAPPDATA").then(|| local_app_data.clone())),
            exe_dir: None,
            alive: Box::new(|pid, _| Some(pid == 444 || pid == 555)),
            request_quit: Box::new(|_| None),
            wait_exit: Box::new(|_, _| None),
        };
        let out = status(&Options::default(), &env, 1_100).unwrap();
        assert_eq!(out.data["diagnose"]["pid"], 123);
        assert_eq!(out.data["diagnose"]["stale"], true);
        assert_eq!(out.data["health"], "degraded");
        assert!(out.text.contains("health:     degraded"));
        assert!(out.text.contains("STALE_DIAGNOSE"));
        assert!(out.text.contains("stale: pid 123 != 444"));
    }
}
