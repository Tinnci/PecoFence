pub mod accessibility;
pub mod clipboard;
pub mod dispatcher;
pub mod dragdrop;
mod ole;

pub use self::ole::*;

/// Copies a NUL-terminated COM-allocated `PWSTR` into a `String` and frees it with `CoTaskMemFree`.
pub(crate) fn take_co_task_mem_string(pwstr: windows_core::PWSTR) -> String {
    if pwstr.is_null() {
        return String::new();
    }
    // SAFETY: caller passes a NUL-terminated string allocated with CoTaskMemAlloc; freed once.
    unsafe {
        let s = pwstr.to_string().unwrap_or_default();
        crate::bindings::CoTaskMemFree(pwstr.0.cast());
        s
    }
}
