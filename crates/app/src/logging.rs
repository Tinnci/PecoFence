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

fn spawn_writer_thread(path: PathBuf) -> Option<mpsc::SyncSender<Vec<u8>>> {
    // Preserve the previous run's log for crash/exit triage.
    let _ = fs::rename(&path, path.with_extension("previous.log"));
    let mut file = File::create(&path).ok()?;
    let mut written: u64 = 0;
    let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(CHANNEL_CAPACITY);
    std::thread::Builder::new()
        .name("pecofence-log".into())
        .spawn(move || {
            while let Ok(chunk) = rx.recv() {
                if written.saturating_add(chunk.len() as u64) > MAX_LOG_BYTES {
                    let _ = file.flush();
                    drop(file);
                    match rotate_log_file(&path) {
                        Ok(next) => {
                            file = next;
                            written = 0;
                        }
                        Err(_) => break,
                    }
                }
                if file.write_all(&chunk).is_ok() {
                    written = written.saturating_add(chunk.len() as u64);
                }
            }
        })
        .ok()?;
    Some(tx)
}

#[derive(Clone)]
struct AsyncLogMakeWriter {
    tx: Option<mpsc::SyncSender<Vec<u8>>>,
}

struct AsyncLogGuard {
    tx: Option<mpsc::SyncSender<Vec<u8>>>,
    buf: Vec<u8>,
}

impl<'a> MakeWriter<'a> for AsyncLogMakeWriter {
    type Writer = AsyncLogGuard;

    fn make_writer(&'a self) -> Self::Writer {
        AsyncLogGuard {
            tx: self.tx.clone(),
            buf: Vec::with_capacity(256),
        }
    }
}

impl Write for AsyncLogGuard {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.buf.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for AsyncLogGuard {
    fn drop(&mut self) {
        if self.buf.is_empty() {
            return;
        }
        record_in_ring(&self.buf);
        let _ = io::stderr().write_all(&self.buf);
        if let Some(tx) = &self.tx {
            let chunk = std::mem::take(&mut self.buf);
            if tx.try_send(chunk).is_err() {
                DROPPED_EVENTS.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
}

/// Initializes non-blocking rotating file logging, in-memory flight recorder, and live reload.
pub(crate) fn init() {
    let _ = FLIGHT_RECORDER.set(Mutex::new(VecDeque::with_capacity(FLIGHT_RECORDER_LINES)));
    let initial_str = std::env::var("RUST_LOG")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "info".to_string());
    let filter = EnvFilter::try_new(&initial_str).unwrap_or_else(|_| EnvFilter::new("info"));
    let _ = CURRENT_FILTER.set(Mutex::new(initial_str));

    let tx = log_file_path().and_then(spawn_writer_thread);
    let writer = AsyncLogMakeWriter { tx };
    let builder = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_ansi(false)
        .with_writer(writer)
        .with_filter_reloading();
    let handle = builder.reload_handle();
    let _ = LOG_RELOADER.set(Box::new(move |directive| {
        let next = EnvFilter::try_new(directive).map_err(|e| e.to_string())?;
        handle.reload(next).map_err(|e| e.to_string())
    }));
    builder.finish().init();
}

/// Panics inside a window procedure or COM callback abort the process (GUI subsystem: no
/// console to print to), so the message and a backtrace go to the log first.
pub(crate) fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        let location = info
            .location()
            .map(|l| format!("{}:{}", l.file(), l.line()))
            .unwrap_or_default();
        let bt = std::backtrace::Backtrace::force_capture();
        tracing::error!(%location, "PANIC: {info}\n{bt}");
    }));
}
