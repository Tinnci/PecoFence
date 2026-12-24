//! The lifecycle record of one PecoFence process, `session.json` beside the log. The app writes
//! it when it starts, when a close begins or is cancelled, and when it exits; the watchdog
//! completes it when the app dies without exiting; `pecofence-cli status` reads it. It holds no
//! workspace data, only process facts.

use serde::{Deserialize, Serialize};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

pub const SCHEMA: u32 = 1;
const MAX_BYTES: u64 = 64 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum State {
    Running,
    /// A close was requested and waits for the final save (or a save-failure decision).
    Closing,
    Exited,
    /// The process ended without recording an exit; completed by the watchdog.
    Crashed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ExitKind {
    /// The final save completed and WinUI shut down.
    Normal,
    /// The final save completed, but WinUI did not exit in time; the native pump ended it.
    PumpFallback,
    /// A save failed and the user chose to discard the unsaved changes.
    DiscardedChanges,
    /// The process ended without the close transaction (Windows session end, fatal UI error).
    Unclosed,
    /// Startup failed before the WinUI message loop began serving.
    StartupError,
    /// The WinUI runtime or message loop ended with a fatal error.
    FatalError,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    pub schema: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance: Option<String>,
    pub pid: u32,
    pub exe: String,
    pub version: String,
    pub config_dir: String,
    /// Unix seconds.
    pub started_at: i64,
    pub state: State,
    #[serde(default)]
    pub watchdog_pid: Option<u32>,
    #[serde(default)]
    pub ended_at: Option<i64>,
    #[serde(default)]
    pub exit: Option<ExitKind>,
    /// Changes were not saved when the process ended.
    #[serde(default)]
    pub unsaved: bool,
    /// Process exit code seen by the watchdog after a crash.
    #[serde(default)]
    pub exit_code: Option<u32>,
    /// Bounded error message when `exit` is `StartupError` or `FatalError`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Correlation identifier generated per process session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
}

impl Session {
    pub fn running(
        instance: Option<&str>,
        pid: u32,
        exe: &Path,
        config_dir: &Path,
        started_at: i64,
    ) -> Self {
        Self {
            schema: SCHEMA,
            instance: instance.map(str::to_string),
            pid,
            exe: exe.display().to_string(),
            version: env!("CARGO_PKG_VERSION").to_string(),
            config_dir: config_dir.display().to_string(),
            started_at,
            state: State::Running,
            watchdog_pid: None,
            ended_at: None,
            exit: None,
            unsaved: false,
            exit_code: None,
            error: None,
            session_id: Some(uuid::Uuid::new_v4().to_string()),
        }
    }

    /// Still owned by a live (or presumed live) process.
    pub fn is_open(&self) -> bool {
        matches!(self.state, State::Running | State::Closing)
    }

    /// The watchdog's completion when `pid` ended while the record was still open. Returns
    /// false (and changes nothing) for another process's record or an already closed one.
    pub fn mark_crashed(&mut self, pid: u32, at: i64, exit_code: Option<u32>) -> bool {
        if self.pid != pid || !self.is_open() {
            return false;
        }
        self.state = State::Crashed;
        self.ended_at = Some(at);
        self.exit_code = exit_code;
        true
    }
}

/// `session.json` (or `session.<instance>.json` for a named test instance) in `dir`, the
/// per-user log folder `%LOCALAPPDATA%\PecoFence`.
pub fn path(dir: &Path, instance: Option<&str>) -> PathBuf {
    match instance.map(str::trim).filter(|name| !name.is_empty()) {
        Some(name) => dir.join(format!("session.{name}.json")),
        None => dir.join("session.json"),
    }
}

pub fn load(path: &Path) -> io::Result<Session> {
    let mut text = String::new();
    std::fs::File::open(path)?
        .take(MAX_BYTES)
        .read_to_string(&mut text)?;
    let session: Session = serde_json::from_str(&text)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    if session.schema != SCHEMA {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("unsupported session schema {}", session.schema),
        ));
    }
    Ok(session)
}

/// Human-readable reason name for common Windows NTSTATUS and exception exit codes.
pub fn exit_code_reason(code: u32) -> Option<&'static str> {
    match code {
        0xC000_0409 => Some("STATUS_STACK_BUFFER_OVERRUN"),
        0xC000_0005 => Some("STATUS_ACCESS_VIOLATION"),
        0xC000_001D => Some("STATUS_ILLEGAL_INSTRUCTION"),
        0xC000_0094 => Some("STATUS_INTEGER_DIVIDE_BY_ZERO"),
        0xC000_0096 => Some("STATUS_PRIVILEGED_INSTRUCTION"),
        0xC000_00FD => Some("STATUS_STACK_OVERFLOW"),
        0xC000_013A => Some("STATUS_CONTROL_C_EXIT"),
        0xC000_0142 => Some("STATUS_DLL_INIT_FAILED"),
        0xC000_0374 => Some("STATUS_HEAP_CORRUPTION"),
        0xC000_041D => Some("STATUS_FATAL_USER_CALLBACK_EXCEPTION"),
        0xE06D_7363 => Some("MSVC_CPP_EXCEPTION"),
        0x4001_0004 => Some("DBG_TERMINATE_PROCESS"),
        0x8000_0003 => Some("STATUS_BREAKPOINT"),
        _ => None,
    }
}

/// Replaces the record atomically, so a reader never sees half a file.
pub fn store(path: &Path, session: &Session) -> io::Result<()> {
    let text = serde_json::to_string_pretty(session).map_err(io::Error::other)?;
    let temp = path.with_extension(format!("json.{}.tmp", std::process::id()));
    std::fs::write(&temp, text)?;
    std::fs::rename(&temp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&temp);
    })
}

/// Folds user-specific home directory prefixes (`C:\Users\<name>\...` or `/home/<name>/...`)
/// to `%USERPROFILE%\...` or `~/...` for privacy-safe logs and diagnostics.
pub fn redact_user_path(path: &str) -> String {
    let bytes = path.as_bytes();
    // Match `<drive>:\Users\<name>` or `<drive>:/Users\<name>` (case-insensitive `Users`).
    if bytes.len() >= 9 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        let sep = bytes[2];
        if (sep == b'\\' || sep == b'/') && path[3..].len() >= 6 {
            let after_drive = &path[3..];
            if after_drive.len() >= 6
                && after_drive[..5].eq_ignore_ascii_case("users")
                && matches!(after_drive.as_bytes()[5], b'\\' | b'/')
            {
                let rest = &after_drive[6..];
                if let Some(end) = rest.find(['\\', '/']) {
                    if end > 0 {
                        return format!("%USERPROFILE%{}", &rest[end..]);
                    }
                } else if !rest.is_empty() {
                    return "%USERPROFILE%".to_string();
                }
            }
        }
    }
    if let Some(rest) = path.strip_prefix("/home/") {
        if let Some(end) = rest.find('/') {
            if end > 0 {
                return format!("~{}", &rest[end..]);
            }
        } else if !rest.is_empty() {
            return "~".to_string();
        }
    }
    path.to_string()
}

/// Masks Windows SID segments like `S-1-5-21-...-500` in pipe endpoints or log strings
/// to `S-1-5-...-REDACTED`.
pub fn redact_endpoint(endpoint: &str) -> String {
    const PREFIX: &str = "S-1-5-";
    let mut out = String::with_capacity(endpoint.len());
    let mut rest = endpoint;
    while let Some(pos) = rest.find(PREFIX) {
        out.push_str(&rest[..pos]);
        let after = &rest[pos + PREFIX.len()..];
        let bytes = after.as_bytes();
        let mut idx = 0;
        while idx < bytes.len() && bytes[idx].is_ascii_digit() {
            idx += 1;
        }
        let mut groups = usize::from(idx > 0);
        while idx < bytes.len() && bytes[idx] == b'-' {
            let mut next = idx + 1;
            while next < bytes.len() && bytes[next].is_ascii_digit() {
                next += 1;
            }
            if next == idx + 1 {
                break;
            }
            groups += 1;
            idx = next;
        }
        if groups >= 2 {
            out.push_str("S-1-5-...-REDACTED");
            rest = &after[idx..];
        } else {
            out.push_str(PREFIX);
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Session {
        Session::running(
            None,
            42,
            Path::new(r"C:\PecoFence\pecofence.exe"),
            Path::new(r"C:\Users\a\AppData\Roaming\PecoFence"),
            1_000,
        )
    }

    #[test]
    fn named_instances_keep_their_own_record() {
        let dir = Path::new("logs");
        assert_eq!(path(dir, None), dir.join("session.json"));
        assert_eq!(path(dir, Some(" ")), dir.join("session.json"));
        assert_eq!(path(dir, Some("lab")), dir.join("session.lab.json"));
    }

    #[test]
    fn watchdog_completes_only_its_own_open_record() {
        let mut session = sample();
        assert!(
            !session.mark_crashed(7, 2_000, Some(1)),
            "another process's record"
        );
        assert!(session.mark_crashed(42, 2_000, Some(0xC000_0005)));
        assert_eq!(session.state, State::Crashed);
        assert_eq!(session.exit_code, Some(0xC000_0005));
        let mut exited = sample();
        exited.state = State::Exited;
        exited.exit = Some(ExitKind::Normal);
        assert!(
            !exited.mark_crashed(42, 2_000, None),
            "a clean exit stays clean"
        );
    }

    #[test]
    fn records_round_trip_atomically_and_reject_other_schemas() {
        let dir = std::env::temp_dir().join(format!("pecofence-session-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = path(&dir, None);
        let mut session = sample();
        session.state = State::Closing;
        store(&file, &session).unwrap();
        assert_eq!(load(&file).unwrap(), session);
        assert!(
            std::fs::read_dir(&dir).unwrap().count() == 1,
            "no temp file left"
        );
        std::fs::write(&file, r#"{"schema":9}"#).unwrap();
        assert!(load(&file).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn exit_kind_and_error_round_trip_serde() {
        assert_eq!(
            serde_json::to_string(&ExitKind::StartupError).unwrap(),
            "\"startupError\""
        );
        assert_eq!(
            serde_json::to_string(&ExitKind::FatalError).unwrap(),
            "\"fatalError\""
        );
        assert_eq!(
            serde_json::from_str::<ExitKind>("\"startupError\"").unwrap(),
            ExitKind::StartupError
        );
        assert_eq!(
            serde_json::from_str::<ExitKind>("\"fatalError\"").unwrap(),
            ExitKind::FatalError
        );

        let mut session = sample();
        session.state = State::Exited;
        session.exit = Some(ExitKind::StartupError);
        session.error = Some("failed to initialize WinUI".to_string());
        let json = serde_json::to_string(&session).unwrap();
        let decoded: Session = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, session);
    }

    #[test]
    fn session_without_error_field_remains_backward_compatible() {
        let legacy = r#"{
            "schema": 1,
            "pid": 42,
            "exe": "C:\\PecoFence\\pecofence.exe",
            "version": "0.1.0",
            "configDir": "C:\\Users\\a\\AppData\\Roaming\\PecoFence",
            "startedAt": 1000,
            "state": "exited",
            "watchdogPid": null,
            "endedAt": 1010,
            "exit": "normal",
            "unsaved": false,
            "exitCode": null
        }"#;
        let decoded: Session = serde_json::from_str(legacy).unwrap();
        assert_eq!(decoded.error, None);
        assert_eq!(decoded.exit, Some(ExitKind::Normal));
        let serialized = serde_json::to_string(&decoded).unwrap();
        assert!(
            !serialized.contains("\"error\""),
            "None error should be omitted when serializing"
        );
    }

    #[test]
    fn exit_code_reason_maps_known_codes() {
        let cases = [
            (0xC000_0409, "STATUS_STACK_BUFFER_OVERRUN"),
            (0xC000_0005, "STATUS_ACCESS_VIOLATION"),
            (0xC000_001D, "STATUS_ILLEGAL_INSTRUCTION"),
            (0xC000_0094, "STATUS_INTEGER_DIVIDE_BY_ZERO"),
            (0xC000_0096, "STATUS_PRIVILEGED_INSTRUCTION"),
            (0xC000_00FD, "STATUS_STACK_OVERFLOW"),
            (0xC000_013A, "STATUS_CONTROL_C_EXIT"),
            (0xC000_0142, "STATUS_DLL_INIT_FAILED"),
            (0xC000_0374, "STATUS_HEAP_CORRUPTION"),
            (0xC000_041D, "STATUS_FATAL_USER_CALLBACK_EXCEPTION"),
            (0xE06D_7363, "MSVC_CPP_EXCEPTION"),
            (0x4001_0004, "DBG_TERMINATE_PROCESS"),
            (0x8000_0003, "STATUS_BREAKPOINT"),
        ];
        for (code, expected) in cases {
            assert_eq!(exit_code_reason(code), Some(expected), "code={code:#010x}");
        }
        assert_eq!(exit_code_reason(0), None);
        assert_eq!(exit_code_reason(1), None);
        assert_eq!(exit_code_reason(0xDEAD_BEEF), None);
    }

    #[test]
    fn session_id_is_populated_and_backward_compatible() {
        let first = sample();
        let second = sample();
        let id1 = first.session_id.as_deref().expect("session_id populated");
        let id2 = second.session_id.as_deref().expect("session_id populated");
        assert_ne!(id1, id2);
        assert!(uuid::Uuid::parse_str(id1).is_ok());

        let json = serde_json::to_string(&first).unwrap();
        assert!(json.contains("\"sessionId\""));
        let decoded: Session = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded.session_id, first.session_id);

        let legacy = r#"{
            "schema": 1,
            "pid": 42,
            "exe": "C:\\PecoFence\\pecofence.exe",
            "version": "0.1.0",
            "configDir": "C:\\Users\\a\\AppData\\Roaming\\PecoFence",
            "startedAt": 1000,
            "state": "exited",
            "watchdogPid": null,
            "endedAt": 1010,
            "exit": "normal",
            "unsaved": false,
            "exitCode": null
        }"#;
        let decoded_legacy: Session = serde_json::from_str(legacy).unwrap();
        assert_eq!(decoded_legacy.session_id, None);
        let reserialized = serde_json::to_string(&decoded_legacy).unwrap();
        assert!(
            !reserialized.contains("\"sessionId\""),
            "None session_id should be omitted when serializing"
        );
    }

    #[test]
    fn redact_user_path_folds_windows_and_unix_homes() {
        assert_eq!(
            redact_user_path(r"C:\Users\Alice\AppData\Roaming\PecoFence"),
            r"%USERPROFILE%\AppData\Roaming\PecoFence"
        );
        assert_eq!(
            redact_user_path(r"d:\users\bob"),
            "%USERPROFILE%"
        );
        assert_eq!(
            redact_user_path("C:/Users/Alice/Desktop/notes.txt"),
            "%USERPROFILE%/Desktop/notes.txt"
        );
        assert_eq!(
            redact_user_path("/home/alice/.config/pecofence"),
            "~/.config/pecofence"
        );
        assert_eq!(redact_user_path("/home/alice"), "~");
        assert_eq!(
            redact_user_path(r"C:\Program Files\PecoFence\pecofence.exe"),
            r"C:\Program Files\PecoFence\pecofence.exe"
        );
        assert_eq!(redact_user_path("/usr/local/bin/pecofence"), "/usr/local/bin/pecofence");
        assert_eq!(redact_user_path(r"C:\Users\"), r"C:\Users\");
        assert_eq!(redact_user_path("/home/"), "/home/");
    }

    #[test]
    fn redact_endpoint_masks_windows_sids() {
        assert_eq!(
            redact_endpoint(r"\\.\pipe\spm-S-1-5-21-1234567890-2345678901-3456789012-500"),
            r"\\.\pipe\spm-S-1-5-...-REDACTED"
        );
        assert_eq!(
            redact_endpoint(r"\\.\pipe\spm-S-1-5-21-111-222-333-1001-v2"),
            r"\\.\pipe\spm-S-1-5-...-REDACTED-v2"
        );
        assert_eq!(
            redact_endpoint(r"\\.\pipe\spm-local"),
            r"\\.\pipe\spm-local"
        );
        assert_eq!(redact_endpoint("S-1-5-18"), "S-1-5-18");
    }
}
