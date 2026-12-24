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
}

fn is_crash_dump_match(file_name: &str, prefix: &str) -> bool {
    let lower = file_name.to_ascii_lowercase();
    let prefix_lower = prefix.to_ascii_lowercase();
    lower.starts_with(&prefix_lower) && lower.ends_with(".dmp")
}

/// Discovers crash dump files across `(directory, filename_prefix)` pairs.
/// Returns at most `limit` entries sorted newest-first by modification time.
fn discover_crash_dumps(dirs: &[(&Path, &str)], limit: usize) -> Vec<CrashDump> {
    let mut dumps = Vec::new();
    for (dir, prefix) in dirs {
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
            dumps.push(CrashDump {
                path: entry.path(),
                bytes: meta.len(),
                modified_at,
                modified_time,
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

fn crash_dumps_json(dumps: &[CrashDump]) -> Vec<Value> {
    dumps
        .iter()
        .map(|d| {
            json!({
                "path": d.path.display().to_string(),
                "bytes": d.bytes,
                "modifiedAt": d.modified_at,
            })
        })
        .collect()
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
    let logs = |name: &str| {
        let base = match options.instance.as_deref() {
            Some(instance) => format!("pecofence.{instance}"),
            None => "pecofence".into(),
        };
        dir.join(format!("{base}.{name}"))
    };
    let (current_log, previous_log) = (logs("log"), logs("previous.log"));
    let meta = json!({ "record": path.display().to_string(), "readOnly": true });
    let record = match session::load(&path) {
        Ok(record) => record,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Output {
                data: json!({ "state": "noRecord" }),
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
    let mut dump_dirs: Vec<(&Path, &str)> = vec![(&dir, "crash-")];
    if let Some(ref wer) = wer_dir {
        dump_dirs.push((wer.as_path(), "pecofence.exe."));
    }
    let crash_dumps = discover_crash_dumps(&dump_dirs, MAX_CRASH_DUMPS);
    let live = matches!(state, "running" | "closing");
    let data = json!({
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
        "crashDumps": crash_dumps_json(&crash_dumps),
        "watchdog": { "pid": record.watchdog_pid, "alive": watchdog_alive },
        "workspace": { "path": workspace.display().to_string(), "savedAt": saved_at },
        "logs": {
            "current": current_log.display().to_string(),
            "previous": previous_log.is_file().then(|| previous_log.display().to_string()),
        },
    });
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
    text.push_str(&format!("  log:        {}\n", current_log.display()));
    if previous_log.is_file() {
        text.push_str(&format!("  previous:   {}\n", previous_log.display()));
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
        return Err(Failure {
            code: "DIAGNOSE_TIMEOUT",
            message: format!(
                "PecoFence (pid {pid}) did not update {} within 2 s",
                path.display()
            ),
            action: "Verify the running PecoFence build supports WM_APP_DIAGNOSE and is responsive."
                .into(),
            exit: 1,
        });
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
            &[(&app_dir, "crash-"), (&wer_dir, "pecofence.exe.")],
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
        assert!(dumps[0].modified_at >= dumps[4].modified_at);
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
        let dumps = discover_crash_dumps(&[(missing, "crash-")], MAX_CRASH_DUMPS);
        assert!(dumps.is_empty());
    }
}
