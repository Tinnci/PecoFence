//! This process's lifecycle record (`pecofence_core::session`) and its watchdog. The record is
//! written at start, when a close begins or is cancelled, and at exit; a crash is completed by
//! `pecofence-watchdog`, which now runs for every session, not only while desktop icons are
//! hidden. Writes are best effort: a failed record write never blocks running or closing.

use pecofence_core::session::{self, ExitKind, Session, State};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

const MAX_ERROR_CHARS: usize = 512;

fn truncate_error(message: &str) -> String {
    if message.chars().count() <= MAX_ERROR_CHARS {
        return message.to_string();
    }
    let mut out: String = message.chars().take(MAX_ERROR_CHARS - 1).collect();
    out.push('…');
    out
}

struct Record {
    path: PathBuf,
    session: Session,
    /// How the close ended, noted by the close path before the process returns from `main`.
    exit: Option<ExitKind>,
    /// Bounded error message recorded for `StartupError` / `FatalError`.
    error: Option<String>,
    /// Shutdown found changes that were never saved.
    unsaved: bool,
}

static RECORD: Mutex<Option<Record>> = Mutex::new(None);

/// `%LOCALAPPDATA%\PecoFence`: the log, the icon marker and the session record.
pub fn local_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|base| PathBuf::from(base).join("PecoFence"))
}

fn instance() -> Option<String> {
    pecofence_core::brand::var("PECOFENCE_INSTANCE")
        .ok()
        .map(|name| name.trim().to_string())
        .filter(|name| !name.is_empty())
}

fn is_abnormal(session: &Session) -> bool {
    session.is_open() || session.state != State::Exited || session.exit != Some(ExitKind::Normal)
}

fn format_exit_code(code: Option<u32>) -> Option<String> {
    code.map(|c| format!("0x{c:08X}"))
}

fn previous_session_path(dir: &Path, instance: Option<&str>) -> PathBuf {
    match instance.map(str::trim).filter(|name| !name.is_empty()) {
        Some(name) => dir.join(format!("session.{name}.previous.json")),
        None => dir.join("session.previous.json"),
    }
}

fn inspect_and_archive_previous(dir: &Path, instance: Option<&str>, path: &Path) {
    let Ok(previous) = session::load(path) else {
        return;
    };
    if !is_abnormal(&previous) {
        return;
    }
    let exit_code = format_exit_code(previous.exit_code);
    tracing::warn!(
        pid = previous.pid,
        state = ?previous.state,
        exit = ?previous.exit,
        exitCode = exit_code.as_deref().unwrap_or("none"),
        error = previous.error.as_deref().unwrap_or("none"),
        startedAt = previous.started_at,
        endedAt = previous.ended_at,
        "previous session did not exit normally"
    );
    let archive_path = previous_session_path(dir, instance);
    if let Err(error) = session::store(&archive_path, &previous) {
        tracing::warn!(
            %error,
            path = %archive_path.display(),
            "previous abnormal session record not archived"
        );
    }
}

/// Records this process as running and starts its watchdog. Call once, after the instance lock
/// is held (a second launch must not overwrite the running instance's record).
pub fn start(config_dir: &Path, icon_marker: &Path) {
    let Some(dir) = local_dir() else {
        return;
    };
    let _ = std::fs::create_dir_all(&dir);
    let instance = instance();
    let path = session::path(&dir, instance.as_deref());
    inspect_and_archive_previous(&dir, instance.as_deref(), &path);
    let pid = pecofence_platform::process::current_pid();
    let exe = std::env::current_exe().unwrap_or_default();
    let mut record = Session::running(
        instance.as_deref(),
        pid,
        &exe,
        config_dir,
        pecofence_core::now_unix(),
    );
    record.watchdog_pid = spawn_watchdog(&exe, pid, icon_marker, &path);
    if let Err(error) = session::store(&path, &record) {
        tracing::warn!(%error, path = %path.display(), "session record not written");
    }
    *RECORD.lock().unwrap_or_else(|e| e.into_inner()) = Some(Record {
        path,
        session: record,
        exit: None,
        error: None,
        unsaved: false,
    });
}

/// `pecofence-watchdog <pid> <icon-marker> <session-record>` from the executable's folder.
fn spawn_watchdog(exe: &Path, pid: u32, marker: &Path, record: &Path) -> Option<u32> {
    let watchdog = exe.parent()?.join("pecofence-watchdog.exe");
    if !watchdog.exists() {
        tracing::error!(path = %watchdog.display(), "watchdog executable missing; crashes go unrecorded");
        return None;
    }
    let arguments = [
        pid.to_string(),
        marker.to_string_lossy().into_owned(),
        record.to_string_lossy().into_owned(),
    ];
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    match pecofence_platform::process::spawn_detached(&watchdog.to_string_lossy(), &arguments) {
        Ok(watchdog_pid) => {
            tracing::info!(watchdog_pid, "watchdog started");
            Some(watchdog_pid)
        }
        Err(error) => {
            tracing::error!(%error, "watchdog spawn failed");
            None
        }
    }
}

fn update(change: impl FnOnce(&mut Record)) {
    let mut guard = RECORD.lock().unwrap_or_else(|e| e.into_inner());
    let Some(record) = guard.as_mut() else {
        return;
    };
    let before = record.session.clone();
    change(record);
    if record.session != before
        && let Err(error) = session::store(&record.path, &record.session)
    {
        tracing::warn!(%error, "session record not updated");
    }
}

/// A close began (waiting for the final save) or was cancelled.
pub fn set_closing(closing: bool) {
    update(|record| {
        if record.session.is_open() {
            record.session.state = if closing {
                State::Closing
            } else {
                State::Running
            };
        }
    });
}

/// How the close transaction ended; the first note wins (a later fallback refines `Normal`).
pub fn note_exit(kind: ExitKind) {
    update(|record| {
        record.exit = match (record.exit, kind) {
            (None, kind) | (Some(ExitKind::Normal), kind @ ExitKind::PumpFallback) => Some(kind),
            (existing, _) => existing,
        };
    });
}

/// Records a fatal startup or runtime error and its exit kind (bounded to `MAX_ERROR_CHARS`).
pub fn note_error(kind: ExitKind, message: impl Into<String>) {
    let truncated = truncate_error(&message.into());
    update(|record| {
        record.exit = Some(kind);
        record.error = Some(truncated.clone());
        record.session.exit = Some(kind);
        record.session.error = Some(truncated);
    });
}

/// Shutdown's verdict on unsaved changes (only a forced or failed close leaves any).
pub fn note_unsaved(unsaved: bool) {
    update(|record| {
        record.unsaved = unsaved;
        record.session.unsaved = unsaved;
    });
}

/// Called once `main` is returning: completes the record with the exit kind.
pub fn finish() {
    update(|record| {
        if !record.session.is_open() {
            return;
        }
        record.session.state = State::Exited;
        record.session.ended_at = Some(pecofence_core::now_unix());
        record.session.exit = Some(record.exit.unwrap_or(ExitKind::Unclosed));
        record.session.error = record.error.clone();
        record.session.unsaved = record.unsaved;
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_session() -> Session {
        Session::running(
            None,
            1234,
            Path::new(r"C:\PecoFence\pecofence.exe"),
            Path::new(r"C:\Users\a\AppData\Roaming\PecoFence"),
            1_700_000_000,
        )
    }

    #[test]
    fn normal_exit_is_not_abnormal() {
        let mut s = sample_session();
        s.state = State::Exited;
        s.exit = Some(ExitKind::Normal);
        assert!(!is_abnormal(&s));
    }

    #[test]
    fn non_normal_sessions_are_abnormal() {
        let open_running = sample_session();
        assert!(is_abnormal(&open_running));

        let mut open_closing = sample_session();
        open_closing.state = State::Closing;
        assert!(is_abnormal(&open_closing));

        let mut crashed = sample_session();
        crashed.mark_crashed(1234, 1_700_000_010, Some(0xC000_0409));
        assert!(is_abnormal(&crashed));

        for kind in [
            ExitKind::Unclosed,
            ExitKind::PumpFallback,
            ExitKind::DiscardedChanges,
            ExitKind::StartupError,
            ExitKind::FatalError,
        ] {
            let mut s = sample_session();
            s.state = State::Exited;
            s.exit = Some(kind);
            assert!(is_abnormal(&s), "{kind:?} should be abnormal");
        }

        let mut exited_none = sample_session();
        exited_none.state = State::Exited;
        exited_none.exit = None;
        assert!(is_abnormal(&exited_none));
    }

    #[test]
    fn format_exit_code_uses_hex() {
        assert_eq!(format_exit_code(None), None);
        assert_eq!(
            format_exit_code(Some(0xC000_0409)),
            Some("0xC0000409".to_string())
        );
        assert_eq!(
            format_exit_code(Some(0x0000_0001)),
            Some("0x00000001".to_string())
        );
    }

    #[test]
    fn previous_session_path_respects_instance() {
        let dir = Path::new("logs");
        assert_eq!(
            previous_session_path(dir, None),
            dir.join("session.previous.json")
        );
        assert_eq!(
            previous_session_path(dir, Some(" ")),
            dir.join("session.previous.json")
        );
        assert_eq!(
            previous_session_path(dir, Some("lab")),
            dir.join("session.lab.previous.json")
        );
    }

    #[test]
    fn archive_previous_writes_only_for_abnormal_sessions() {
        let dir = std::env::temp_dir().join(format!(
            "pecofence-lifecycle-archive-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = session::path(&dir, None);
        let archive = previous_session_path(&dir, None);

        let mut normal = sample_session();
        normal.state = State::Exited;
        normal.exit = Some(ExitKind::Normal);
        session::store(&path, &normal).unwrap();
        inspect_and_archive_previous(&dir, None, &path);
        assert!(!archive.exists(), "normal session must not be archived");

        let mut crashed = sample_session();
        crashed.mark_crashed(1234, 1_700_000_010, Some(0xC000_0005));
        session::store(&path, &crashed).unwrap();
        inspect_and_archive_previous(&dir, None, &path);
        assert!(archive.exists(), "crashed session must be archived");
        assert_eq!(session::load(&archive).unwrap(), crashed);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn truncate_error_caps_length_on_char_boundary() {
        let short = "boom";
        assert_eq!(truncate_error(short), "boom");

        let exact = "a".repeat(MAX_ERROR_CHARS);
        assert_eq!(truncate_error(&exact), exact);

        let long = "é".repeat(MAX_ERROR_CHARS + 50);
        let truncated = truncate_error(&long);
        assert_eq!(truncated.chars().count(), MAX_ERROR_CHARS);
        assert!(truncated.ends_with('…'));
    }
}
