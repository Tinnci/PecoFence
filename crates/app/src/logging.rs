//! Non-blocking rotating file logger, in-memory flight recorder, and live `EnvFilter` reload.

use std::collections::VecDeque;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock, mpsc};
use tracing_subscriber::EnvFilter;
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::util::SubscriberInitExt;

const MAX_LOG_BYTES: u64 = 5 * 1024 * 1024;
const MAX_ROTATED_FILES: usize = 3;
const CHANNEL_CAPACITY: usize = 1024;
const FLIGHT_RECORDER_LINES: usize = 500;
const MAX_FILTER_FILE_BYTES: usize = 1024;

type LogReloader = Box<dyn Fn(&str) -> Result<(), String> + Send + Sync>;

static LOG_RELOADER: OnceLock<LogReloader> = OnceLock::new();
static CURRENT_FILTER: OnceLock<Mutex<String>> = OnceLock::new();
static FLIGHT_RECORDER: OnceLock<Mutex<VecDeque<String>>> = OnceLock::new();
static LOG_PATH: OnceLock<PathBuf> = OnceLock::new();
static DROPPED_EVENTS: AtomicU64 = AtomicU64::new(0);

fn instance_name() -> Option<String> {
    pecofence_core::brand::var("PECOFENCE_INSTANCE")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

pub(crate) fn log_file_path() -> Option<PathBuf> {
    let dir = crate::lifecycle::local_dir()?;
    fs::create_dir_all(&dir).ok()?;
    let name = match instance_name() {
        Some(n) => format!("pecofence.{n}.log"),
        None => "pecofence.log".to_string(),
    };
    Some(dir.join(name))
}

pub(crate) fn log_filter_path() -> Option<PathBuf> {
    let dir = crate::lifecycle::local_dir()?;
    let instance = instance_name();
    Some(dir.join(pecofence_shell_contract::log_filter_file_name(
        instance.as_deref(),
    )))
}

pub(crate) fn diagnose_path() -> Option<PathBuf> {
    let dir = crate::lifecycle::local_dir()?;
    let instance = instance_name();
    Some(dir.join(pecofence_shell_contract::diagnose_file_name(
        instance.as_deref(),
    )))
}

pub(crate) fn current_filter() -> String {
    CURRENT_FILTER
        .get()
        .and_then(|m| m.lock().ok().map(|s| s.clone()))
        .unwrap_or_else(|| "info".to_string())
}

pub(crate) fn dropped_events() -> u64 {
    DROPPED_EVENTS.load(Ordering::Relaxed)
}

pub(crate) fn recent_logs() -> Vec<String> {
    FLIGHT_RECORDER
        .get()
        .and_then(|m| m.lock().ok().map(|buf| buf.iter().cloned().collect()))
        .unwrap_or_default()
}

pub(crate) fn reload_filter(directive: &str) -> Result<(), String> {
    let clean = directive.trim();
    if clean.is_empty() || clean.len() > MAX_FILTER_FILE_BYTES {
        return Err("invalid log filter directive".to_string());
    }
    let reload = LOG_RELOADER
        .get()
        .ok_or_else(|| "logging not initialized".to_string())?;
    reload(clean)?;
    if let Some(slot) = CURRENT_FILTER.get()
        && let Ok(mut guard) = slot.lock()
    {
        *guard = clean.to_string();
    }
    Ok(())
}

pub(crate) fn reload_filter_from_file() -> Result<String, String> {
    let path = log_filter_path().ok_or_else(|| "local data dir unavailable".to_string())?;
    let bytes = fs::read(&path).map_err(|e| format!("read {}: {e}", path.display()))?;
    if bytes.len() > MAX_FILTER_FILE_BYTES {
        return Err("log filter file exceeds 1 KiB limit".to_string());
    }
    let directive = String::from_utf8(bytes)
        .map_err(|e| format!("invalid UTF-8 in log filter file: {e}"))?
        .trim()
        .to_string();
    reload_filter(&directive)?;
    Ok(directive)
}

fn record_in_ring(bytes: &[u8]) {
    let Some(ring) = FLIGHT_RECORDER.get() else {
        return;
    };
    let text = String::from_utf8_lossy(bytes);
    let Ok(mut guard) = ring.lock() else {
        return;
    };
    for line in text.lines() {
        let trimmed = line.trim_end();
        if trimmed.is_empty() {
            continue;
        }
        if guard.len() >= FLIGHT_RECORDER_LINES {
            guard.pop_front();
        }
        guard.push_back(trimmed.to_string());
    }
}

fn rotated_path(base: &Path, index: usize) -> PathBuf {
    let stem = base
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("pecofence");
    base.with_file_name(format!("{stem}.{index}.log"))
}

fn rotate_log_file(base: &Path) -> io::Result<File> {
    for index in (1..=MAX_ROTATED_FILES).rev() {
        let target = rotated_path(base, index);
        if index == MAX_ROTATED_FILES {
            let _ = fs::remove_file(&target);
        }
        if index > 1 {
            let src = rotated_path(base, index - 1);
            if src.exists() {
                let _ = fs::rename(&src, &target);
            }
        }
    }
    let first = rotated_path(base, 1);
    let _ = fs::rename(base, &first);
    OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(base)
}

enum LogMessage {
    Chunk(Vec<u8>),
    Flush(mpsc::SyncSender<()>),
    Shutdown,
}

fn previous_session_crashed(log_path: &Path, instance: Option<&str>) -> bool {
    let Some(dir) = log_path.parent() else {
        return false;
    };
    let session_path = pecofence_core::session::path(dir, instance);
    pecofence_core::session::load(&session_path).is_ok_and(|session| {
        session.is_open()
            || session.state != pecofence_core::session::State::Exited
            || session.exit != Some(pecofence_core::session::ExitKind::Normal)
    })
}

fn prepare_startup_log(path: &Path, instance: Option<&str>) {
    if !path.exists() {
        return;
    }
    if previous_session_crashed(path, instance) {
        let crash_log = path.with_extension("previous.crash.log");
        let _ = fs::copy(path, &crash_log);
    }
    // Preserve the previous run's log for crash/exit triage.
    let _ = fs::rename(path, path.with_extension("previous.log"));
}

fn write_log_chunk(
    file: &mut Option<File>,
    path: &Path,
    written: &mut u64,
    chunk: Vec<u8>,
) -> bool {
    let Some(active) = file.as_mut() else {
        return false;
    };
    if written.saturating_add(chunk.len() as u64) > MAX_LOG_BYTES {
        let _ = active.flush();
        drop(file.take());
        match rotate_log_file(path) {
            Ok(next) => {
                *file = Some(next);
                *written = 0;
            }
            Err(_) => return false,
        }
    }
    if let Some(active) = file.as_mut()
        && active.write_all(&chunk).is_ok()
    {
        *written = written.saturating_add(chunk.len() as u64);
    }
    true
}

fn spawn_writer_thread(
    path: PathBuf,
    instance: Option<&str>,
) -> Option<(mpsc::SyncSender<LogMessage>, std::thread::JoinHandle<()>)> {
    prepare_startup_log(&path, instance);
    let mut file = Some(File::create(&path).ok()?);
    let mut written: u64 = 0;
    let (tx, rx) = mpsc::sync_channel::<LogMessage>(CHANNEL_CAPACITY);
    let handle = std::thread::Builder::new()
        .name("pecofence-log".into())
        .spawn(move || {
            while let Ok(msg) = rx.recv() {
                match msg {
                    LogMessage::Chunk(chunk) => {
                        if !write_log_chunk(&mut file, &path, &mut written, chunk) {
                            return;
                        }
                    }
                    LogMessage::Flush(ack) => {
                        if let Some(active) = file.as_mut() {
                            let _ = active.flush();
                        }
                        let _ = ack.send(());
                    }
                    LogMessage::Shutdown => {
                        while let Ok(pending) = rx.try_recv() {
                            match pending {
                                LogMessage::Chunk(chunk) => {
                                    if !write_log_chunk(&mut file, &path, &mut written, chunk) {
                                        return;
                                    }
                                }
                                LogMessage::Flush(ack) => {
                                    if let Some(active) = file.as_mut() {
                                        let _ = active.flush();
                                    }
                                    let _ = ack.send(());
                                }
                                LogMessage::Shutdown => {}
                            }
                        }
                        if let Some(active) = file.as_mut() {
                            let _ = active.flush();
                        }
                        return;
                    }
                }
            }
            if let Some(active) = file.as_mut() {
                let _ = active.flush();
            }
        })
        .ok()?;
    Some((tx, handle))
}

#[derive(Clone)]
struct AsyncLogMakeWriter {
    tx: Option<mpsc::SyncSender<LogMessage>>,
}

struct AsyncLogEventWriter {
    tx: Option<mpsc::SyncSender<LogMessage>>,
    buf: Vec<u8>,
}

/// Owns the background log writer channel and thread handle.
/// Calling [`AsyncLogGuard::flush`] flushes queued log events; dropping the guard
/// closes the channel, drains remaining events, and joins the writer thread.
pub(crate) struct AsyncLogGuard {
    tx: Option<mpsc::SyncSender<LogMessage>>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl AsyncLogGuard {
    pub(crate) fn flush(&self) {
        let Some(tx) = &self.tx else {
            return;
        };
        let (ack_tx, ack_rx) = mpsc::sync_channel::<()>(1);
        if tx.send(LogMessage::Flush(ack_tx)).is_ok() {
            let _ = ack_rx.recv();
        }
    }
}

impl Drop for AsyncLogGuard {
    fn drop(&mut self) {
        let dropped = DROPPED_EVENTS.load(Ordering::Relaxed);
        if dropped > 0 {
            append_crash_line(&format!(
                "WARN log writer dropped {dropped} events before shutdown"
            ));
        }
        // Send an explicit shutdown sentinel because AsyncLogMakeWriter in the global
        // tracing subscriber retains a `'static` clone of `tx`.
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(LogMessage::Shutdown);
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

impl<'a> MakeWriter<'a> for AsyncLogMakeWriter {
    type Writer = AsyncLogEventWriter;

    fn make_writer(&'a self) -> Self::Writer {
        AsyncLogEventWriter {
            tx: self.tx.clone(),
            buf: Vec::with_capacity(256),
        }
    }
}

impl Write for AsyncLogEventWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.buf.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for AsyncLogEventWriter {
    fn drop(&mut self) {
        if self.buf.is_empty() {
            return;
        }
        record_in_ring(&self.buf);
        let _ = io::stderr().write_all(&self.buf);
        if let Some(tx) = &self.tx {
            let chunk = std::mem::take(&mut self.buf);
            if tx.try_send(LogMessage::Chunk(chunk)).is_err() {
                DROPPED_EVENTS.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
}

fn append_crash_line_to(path: &Path, text: &str) -> io::Result<()> {
    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    file.write_all(text.as_bytes())?;
    if !text.ends_with('\n') {
        file.write_all(b"\n")?;
    }
    file.sync_all()
}

/// Synchronously appends a crash/panic line directly to the log file without
/// going through the async writer channel or acquiring any tracing lock.
pub(crate) fn append_crash_line(text: &str) {
    let Some(path) = LOG_PATH.get().cloned().or_else(log_file_path) else {
        return;
    };
    let _ = append_crash_line_to(&path, text);
}

fn read_filter_file(path: &Path) -> Option<String> {
    let bytes = fs::read(path).ok()?;
    if bytes.len() > MAX_FILTER_FILE_BYTES {
        return None;
    }
    let directive = String::from_utf8(bytes).ok()?;
    let trimmed = directive.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn resolve_startup_filter(rust_log: Option<&str>, filter_path: Option<&Path>) -> String {
    if let Some(val) = rust_log.map(str::trim).filter(|s| !s.is_empty()) {
        return val.to_string();
    }
    if let Some(path) = filter_path
        && let Some(file_spec) = read_filter_file(path)
    {
        return file_spec;
    }
    "info".to_string()
}

/// Initializes non-blocking rotating file logging, in-memory flight recorder, and live reload.
pub(crate) fn init() -> AsyncLogGuard {
    let _ = FLIGHT_RECORDER.set(Mutex::new(VecDeque::with_capacity(FLIGHT_RECORDER_LINES)));
    let rust_log = std::env::var("RUST_LOG").ok();
    let filter_path = log_filter_path();
    let initial_str = resolve_startup_filter(rust_log.as_deref(), filter_path.as_deref());
    let (filter, active_filter, rejected_filter) = match EnvFilter::try_new(&initial_str) {
        Ok(f) => (f, initial_str.clone(), None),
        Err(err) => (
            EnvFilter::new("info"),
            "info".to_string(),
            Some((initial_str, err.to_string())),
        ),
    };
    let _ = CURRENT_FILTER.set(Mutex::new(active_filter.clone()));

    let instance = instance_name();
    let (tx, handle) = if let Some(path) = log_file_path() {
        let _ = LOG_PATH.set(path.clone());
        pecofence_platform::crashlog::set_log_path(path.clone());
        match spawn_writer_thread(path, instance.as_deref()) {
            Some((tx, handle)) => (Some(tx), Some(handle)),
            None => (None, None),
        }
    } else {
        (None, None)
    };
    let writer = AsyncLogMakeWriter { tx: tx.clone() };
    let builder = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_ansi(false)
        .with_writer(writer)
        .with_filter_reloading();
    let reload_handle = builder.reload_handle();
    let _ = LOG_RELOADER.set(Box::new(move |directive| {
        let next = EnvFilter::try_new(directive).map_err(|e| e.to_string())?;
        reload_handle.reload(next).map_err(|e| e.to_string())
    }));
    builder.finish().init();
    if let Some((directive, error)) = rejected_filter {
        tracing::warn!(
            directive = %directive,
            %error,
            "invalid startup log filter; falling back to info"
        );
    }
    tracing::info!(
        version = env!("CARGO_PKG_VERSION"),
        pid = std::process::id(),
        instance = instance.as_deref().unwrap_or("default"),
        filter = %active_filter,
        log_path = %LOG_PATH
            .get()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "none".to_string()),
        "startup"
    );
    AsyncLogGuard { tx, handle }
}

/// Panics inside a window procedure or COM callback abort the process (GUI subsystem: no
/// console to print to), so the message and a backtrace are written synchronously to the log
/// before chaining to the previous panic hook.
pub(crate) fn install_panic_hook() {
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let location = info
            .location()
            .map(|l| format!("{}:{}", l.file(), l.line()))
            .unwrap_or_default();
        // Flush message + location before capturing the backtrace so an OOM during
        // backtrace capture cannot lose the panic record.
        append_crash_line(&format!("PANIC at {location}: {info}"));
        let bt = std::backtrace::Backtrace::force_capture();
        append_crash_line(&format!("{bt}\n"));
        prev(info);
    }));
}

#[cfg(test)]
mod tests {
    use super::*;
    use pecofence_core::session::{self, Session};
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "pecofence-log-test-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn append_crash_line_writes_synchronously_with_newline() {
        let dir = unique_temp_dir("append");
        let path = dir.join("pecofence.log");
        append_crash_line_to(&path, "PANIC line 1").unwrap();
        append_crash_line_to(&path, "PANIC line 2\n").unwrap();
        let content = fs::read_to_string(&path).unwrap();
        assert_eq!(content, "PANIC line 1\nPANIC line 2\n");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn guard_flush_and_drop_drain_queued_events() {
        let dir = unique_temp_dir("drain");
        let path = dir.join("pecofence.log");
        let (tx, handle) = spawn_writer_thread(path.clone(), None).unwrap();
        let guard = AsyncLogGuard {
            tx: Some(tx.clone()),
            handle: Some(handle),
        };
        tx.try_send(LogMessage::Chunk(b"first line\n".to_vec()))
            .unwrap();
        guard.flush();
        assert_eq!(fs::read_to_string(&path).unwrap(), "first line\n");

        tx.try_send(LogMessage::Chunk(b"second line\n".to_vec()))
            .unwrap();
        // Keep `tx` alive across `drop(guard)` to mirror the `'static` clone held by
        // `AsyncLogMakeWriter` in the global tracing subscriber.
        drop(guard);
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "first line\nsecond line\n"
        );
        drop(tx);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn startup_rotation_preserves_crashed_log() {
        let dir = unique_temp_dir("crash-preserve");
        let log_path = dir.join("pecofence.log");
        let prev_path = dir.join("pecofence.previous.log");
        let crash_path = dir.join("pecofence.previous.crash.log");
        let session_path = session::path(&dir, None);

        let mut s = Session::running(
            None,
            100,
            Path::new("pecofence.exe"),
            &dir,
            1_000,
        );
        assert!(s.mark_crashed(100, 1_010, Some(0xC000_0005)));
        session::store(&session_path, &s).unwrap();
        fs::write(&log_path, "crash log body\n").unwrap();

        prepare_startup_log(&log_path, None);
        assert_eq!(fs::read_to_string(&crash_path).unwrap(), "crash log body\n");
        assert_eq!(fs::read_to_string(&prev_path).unwrap(), "crash log body\n");
        assert!(!log_path.exists());

        // A subsequent clean restart updates previous.log without clobbering previous.crash.log.
        let mut clean = Session::running(None, 101, Path::new("pecofence.exe"), &dir, 1_020);
        clean.state = session::State::Exited;
        clean.exit = Some(session::ExitKind::Normal);
        session::store(&session_path, &clean).unwrap();
        fs::write(&log_path, "clean log body\n").unwrap();

        prepare_startup_log(&log_path, None);
        assert_eq!(fs::read_to_string(&crash_path).unwrap(), "crash log body\n");
        assert_eq!(fs::read_to_string(&prev_path).unwrap(), "clean log body\n");

        // Any other abnormal prior session (open, Unclosed, FatalError, etc.) is preserved.
        let mut unclosed = Session::running(None, 102, Path::new("pecofence.exe"), &dir, 1_030);
        unclosed.state = session::State::Exited;
        unclosed.exit = Some(session::ExitKind::Unclosed);
        session::store(&session_path, &unclosed).unwrap();
        fs::write(&log_path, "unclosed log body\n").unwrap();

        prepare_startup_log(&log_path, None);
        assert_eq!(
            fs::read_to_string(&crash_path).unwrap(),
            "unclosed log body\n"
        );
        assert_eq!(
            fs::read_to_string(&prev_path).unwrap(),
            "unclosed log body\n"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn resolve_startup_filter_precedence_and_fallback() {
        let dir = unique_temp_dir("filter-resolve");
        let filter_path = dir.join("log-filter.txt");
        let missing_path = dir.join("missing.txt");

        // Missing file and unset RUST_LOG -> "info".
        assert_eq!(resolve_startup_filter(None, Some(&missing_path)), "info");
        assert_eq!(resolve_startup_filter(Some("   "), None), "info");

        // Empty/whitespace file -> "info".
        fs::write(&filter_path, "  \n\t ").unwrap();
        assert_eq!(resolve_startup_filter(None, Some(&filter_path)), "info");

        // Valid file is trimmed and used when RUST_LOG is unset or blank.
        fs::write(&filter_path, "  debug,pecofence::anchor=trace \n").unwrap();
        assert_eq!(
            resolve_startup_filter(None, Some(&filter_path)),
            "debug,pecofence::anchor=trace"
        );
        assert_eq!(
            resolve_startup_filter(Some(""), Some(&filter_path)),
            "debug,pecofence::anchor=trace"
        );

        // RUST_LOG overrides file when set and non-empty.
        assert_eq!(
            resolve_startup_filter(Some("warn"), Some(&filter_path)),
            "warn"
        );

        // Oversized file is ignored.
        fs::write(&filter_path, "a".repeat(MAX_FILTER_FILE_BYTES + 1)).unwrap();
        assert_eq!(resolve_startup_filter(None, Some(&filter_path)), "info");

        let _ = fs::remove_dir_all(&dir);
    }
}
