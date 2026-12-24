//! Last-chance crash reporting: an unhandled-exception filter that writes a minidump next to
//! the log and appends the exception code, faulting address and a `module+rva` stack walk to
//! the log itself, so an access violation in a release build can be symbolized afterwards
//! against the build's `.pdb` (`dbghelp SymFromAddr` at `module base + rva`).
//!
//! Rust panics are handled separately by the app's panic hook; this covers what that hook
//! cannot see (AVs in `unsafe` / FFI code, stack overflows, fail-fasts from foreign frames).

use crate::bindings::*;
use crate::wide::to_wide;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::sync::OnceLock;
use windows_core::PCWSTR;

static DUMP_DIR: OnceLock<PathBuf> = OnceLock::new();
static INSTANCE: OnceLock<String> = OnceLock::new();
static LOG_PATH: OnceLock<PathBuf> = OnceLock::new();

/// Registers the log file path that the unhandled-exception filter writes to synchronously
/// without acquiring any tracing locks or using async channels.
pub fn set_log_path(path: PathBuf) {
    let _ = LOG_PATH.set(path);
}

fn append_crash_record(text: &str) {
    let Some(path) = LOG_PATH.get() else {
        return;
    };
    let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) else {
        return;
    };
    let _ = file.write_all(text.as_bytes());
    let _ = file.sync_all();
}

/// Installs the filter. `dump_dir` receives `crash-<instance>-<ticks>.dmp`; `instance` tags the
/// files of a second (test) instance.
pub fn install(dump_dir: PathBuf, instance: &str) {
    let _ = DUMP_DIR.set(dump_dir);
    let _ = INSTANCE.set(instance.to_string());
    // SAFETY: registering a plain extern "system" callback.
    unsafe {
        // The generated wrapper takes `Option<LPTOP_LEVEL_EXCEPTION_FILTER>`, itself an Option.
        SetUnhandledExceptionFilter(Some(Some(
            filter as unsafe extern "system" fn(*const EXCEPTION_POINTERS) -> i32,
        )));
    }
}

/// `module+rva` for an address in this process (module = file name only).
fn locate(addr: u64) -> String {
    let mut module = HMODULE::default();
    // SAFETY: querying the module containing `addr`; the module's refcount is left unchanged.
    let found = unsafe {
        GetModuleHandleExW(
            (GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT)
                as u32,
            PCWSTR(addr as usize as *const u16),
            &mut module,
        )
    };
    if !found.as_bool() || module.0.is_null() {
        return format!("{addr:#x}");
    }
    let mut name = [0u16; 260];
    // SAFETY: buffer of the stated length.
    let n =
        unsafe { GetModuleFileNameW(Some(module), windows_core::PWSTR(name.as_mut_ptr()), 260) };
    let path = String::from_utf16_lossy(&name[..n as usize]);
    let file = path.rsplit(['\\', '/']).next().unwrap_or(&path).to_string();
    format!("{file}+{:#x}", addr.wrapping_sub(module.0 as usize as u64))
}

unsafe extern "system" fn filter(info: *const EXCEPTION_POINTERS) -> i32 {
    // Everything here must tolerate a corrupted process: append the minimal crash line
    // synchronously BEFORE calling MiniDumpWriteDump so a hanging or faulting dump call
    // cannot erase the crash record.
    const EXCEPTION_CONTINUE_SEARCH: i32 = 0;
    // SAFETY: the OS hands a valid EXCEPTION_POINTERS to the filter.
    let (code, address, ctx) = unsafe {
        if info.is_null() || (*info).ExceptionRecord.is_null() {
            return EXCEPTION_CONTINUE_SEARCH;
        }
        let rec = &*(*info).ExceptionRecord;
        (
            rec.ExceptionCode,
            rec.ExceptionAddress as usize as u64,
            (*info).ContextRecord,
        )
    };
    let header = format!(
        "CRASH (unhandled exception) code={code:#010x} addr={address:#x} at={}\n",
        locate(address),
    );
    append_crash_record(&header);
    let dump = write_dump(info);
    let detail = match dump {
        Ok(path) => format!("CRASH dump={}\n", path.display()),
        Err(err) => format!("CRASH dump_failed error={err:#010x}\n"),
    };
    let frames = walk(ctx);
    let mut record = detail;
    if !frames.is_empty() {
        record.push_str(&frames.join("\n"));
        record.push('\n');
    }
    append_crash_record(&record);
    EXCEPTION_CONTINUE_SEARCH
}

fn write_dump(info: *const EXCEPTION_POINTERS) -> Result<PathBuf, u32> {
    let dir = DUMP_DIR.get().ok_or(0u32)?;
    let instance = INSTANCE.get().map(String::as_str).unwrap_or("main");
    // SAFETY: plain FFI calls with valid handles / buffers; the exception pointers come from
    // the filter's own argument.
    unsafe {
        let ticks = GetTickCount64();
        let path = dir.join(format!("crash-{instance}-{ticks}.dmp"));
        let wide = to_wide(&path.to_string_lossy());
        let file = CreateFileW(
            PCWSTR(wide.as_ptr()),
            GENERIC_WRITE as u32,
            0,
            None,
            CREATE_ALWAYS as u32,
            FILE_ATTRIBUTE_NORMAL as u32,
            None,
        );
        if file.0.is_null() || file.0 as isize == -1 {
            return Err(GetLastError());
        }
        let exception = MINIDUMP_EXCEPTION_INFORMATION {
            ThreadId: GetCurrentThreadId(),
            ExceptionPointers: info as *mut EXCEPTION_POINTERS,
            ClientPointers: windows_core::BOOL(0),
        };
        let ok = MiniDumpWriteDump(
            GetCurrentProcess(),
            GetCurrentProcessId(),
            file,
            MiniDumpWithIndirectlyReferencedMemory
                | MiniDumpScanMemory
                | MiniDumpWithThreadInfo
                | MiniDumpWithDataSegs,
            Some(&exception),
            None,
            None,
        );
        let err = if ok.as_bool() { 0 } else { GetLastError() };
        let _ = CloseHandle(file);
        if ok.as_bool() { Ok(path) } else { Err(err) }
    }
}

unsafe extern "system" fn function_table_access(h: HANDLE, addr: u64) -> *mut core::ffi::c_void {
    // SAFETY: forwards to dbghelp with the caller's arguments.
    unsafe { SymFunctionTableAccess64(h, addr) }
}

unsafe extern "system" fn module_base(h: HANDLE, addr: u64) -> u64 {
    // SAFETY: forwards to dbghelp with the caller's arguments.
    unsafe { SymGetModuleBase64(h, addr) }
}

#[cfg(any(target_arch = "x86_64", target_arch = "arm64ec"))]
fn initial_frame(context: &CONTEXT) -> (u32, u64, u64, u64) {
    (
        IMAGE_FILE_MACHINE_AMD64 as u32,
        context.Rip,
        context.Rbp,
        context.Rsp,
    )
}

#[cfg(target_arch = "aarch64")]
fn initial_frame(context: &CONTEXT) -> (u32, u64, u64, u64) {
    const IMAGE_FILE_MACHINE_ARM64: u32 = 0xAA64;
    // SAFETY: `ARM64_NT_CONTEXT_0` is a C union of the named register view (`Fp` = X29) and `X: [u64; 31]`;
    // both variants represent the same initialized general-purpose register array.
    let fp = unsafe { context.Anonymous.Anonymous.Fp };
    (IMAGE_FILE_MACHINE_ARM64, context.Pc, fp, context.Sp)
}

/// Frames of the faulting thread as `module+rva`, from the exception context (the filter's own
/// frames are not part of it).
fn walk(ctx: *mut CONTEXT) -> Vec<String> {
    let mut out = Vec::new();
    if ctx.is_null() {
        return out;
    }
    // SAFETY: dbghelp stack walk over a copy of the faulting context; all pointers are to
    // locals or to the context the OS passed in.
    unsafe {
        let process = GetCurrentProcess();
        let _ = SymInitializeW(process, PCWSTR::null(), true);
        let mut context: CONTEXT = *ctx;
        let (machine, pc, fp, sp) = initial_frame(&context);
        let mut frame = STACKFRAME64::default();
        frame.AddrPC.Offset = pc;
        frame.AddrPC.Mode = AddrModeFlat;
        frame.AddrFrame.Offset = fp;
        frame.AddrFrame.Mode = AddrModeFlat;
        frame.AddrStack.Offset = sp;
        frame.AddrStack.Mode = AddrModeFlat;
        for _ in 0..48 {
            let ok = StackWalk64(
                machine,
                process,
                GetCurrentThread(),
                &mut frame,
                (&mut context as *mut CONTEXT).cast(),
                None,
                Some(function_table_access),
                Some(module_base),
                None,
            );
            if !ok.as_bool() || frame.AddrPC.Offset == 0 {
                break;
            }
            out.push(format!("  {}", locate(frame.AddrPC.Offset)));
        }
    }
    out
}
