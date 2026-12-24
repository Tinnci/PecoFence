//! Process memory statistics, using the two counters that matter:
//! private working set (what Task Manager shows) and private commit.

use crate::bindings::*;
use windows_core::Result;

#[derive(Clone, Copy, Debug, Default)]
pub struct MemoryStats {
    /// Private working set in bytes (Task Manager "Memory (active private working set)").
    pub private_working_set: usize,
    /// Total working set in bytes (private + shared pages resident).
    pub working_set: usize,
    /// Peak working set in bytes.
    pub peak_working_set: usize,
    /// Private commit charge in bytes (`PrivateUsage`).
    pub private_commit: usize,
    /// Shared commit in bytes (section objects, incl. GPU shared surfaces).
    pub shared_commit: u64,
    /// Page fault count since process start.
    pub page_faults: u32,
}

impl MemoryStats {
    pub fn current() -> Result<Self> {
        let mut counters = PROCESS_MEMORY_COUNTERS_EX2 {
            cb: size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32,
            ..Default::default()
        };
        // SAFETY: the EX2 structure is a prefix-compatible superset of PROCESS_MEMORY_COUNTERS
        // and `cb` tells the API how much we can receive.
        unsafe {
            GetProcessMemoryInfo(
                GetCurrentProcess(),
                (&mut counters as *mut PROCESS_MEMORY_COUNTERS_EX2).cast(),
                counters.cb,
            )
            .ok()?;
        }
        Ok(Self {
            private_working_set: if counters.PrivateWorkingSetSize == 0 {
                private_pages_in_working_set().unwrap_or(0)
            } else {
                counters.PrivateWorkingSetSize
            },
            working_set: counters.WorkingSetSize,
            peak_working_set: counters.PeakWorkingSetSize,
            private_commit: counters.PrivateUsage,
            shared_commit: counters.SharedCommitUsage,
            page_faults: counters.PageFaultCount,
        })
    }

    pub fn summary(&self) -> String {
        const MB: f64 = 1024.0 * 1024.0;
        format!(
            "private WS {:.1} MB | WS {:.1} MB (peak {:.1}) | private commit {:.1} MB | shared commit {:.1} MB",
            self.private_working_set as f64 / MB,
            self.working_set as f64 / MB,
            self.peak_working_set as f64 / MB,
            self.private_commit as f64 / MB,
            self.shared_commit as f64 / MB,
        )
    }
}

/// The private working set counted page by page (`QueryWorkingSet`): the resident pages no
/// other process shares, 4 KB each.
fn private_pages_in_working_set() -> Option<usize> {
    const SHARED_BIT: usize = 1 << 8;
    const ERROR_BAD_LENGTH: u32 = 24;
    // Entry 0 is the number of entries, then one PSAPI_WORKING_SET_BLOCK per page.
    let mut buf: Vec<usize> = vec![0; 1 + 16 * 1024];
    for _ in 0..4 {
        // SAFETY: `buf` is writable for the byte length passed.
        let ok = unsafe {
            QueryWorkingSet(
                GetCurrentProcess(),
                buf.as_mut_ptr().cast(),
                (buf.len() * size_of::<usize>()) as u32,
            )
        };
        if ok.as_bool() {
            let n = buf[0].min(buf.len() - 1);
            let private = buf[1..1 + n]
                .iter()
                .filter(|e| *e & SHARED_BIT == 0)
                .count();
            return Some(private * 4096);
        }
        // SAFETY: plain FFI call.
        if unsafe { GetLastError() } != ERROR_BAD_LENGTH {
            return None;
        }
        // Too small: entry 0 says how many pages there are now.
        buf = vec![0; buf[0].max(buf.len()) + 4096];
    }
    None
}

/// System-wide physical memory and commit-limit statistics from `GlobalMemoryStatusEx`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SystemMemoryStats {
    /// Approximate percentage of physical memory in use (`0..=100`).
    pub memory_load_percent: u32,
    /// Total actual physical memory in bytes.
    pub total_phys_bytes: u64,
    /// Available physical memory in bytes.
    pub avail_phys_bytes: u64,
    /// Current committed memory limit in bytes (RAM + pagefile).
    pub total_page_file_bytes: u64,
    /// Maximum amount of memory available to commit in bytes.
    pub avail_page_file_bytes: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
#[allow(non_snake_case)]
struct MEMORYSTATUSEX {
    dwLength: u32,
    dwMemoryLoad: u32,
    ullTotalPhys: u64,
    ullAvailPhys: u64,
    ullTotalPageFile: u64,
    ullAvailPageFile: u64,
    ullTotalVirtual: u64,
    ullAvailVirtual: u64,
    ullAvailExtendedVirtual: u64,
}

windows_core::link!("kernel32.dll" "system" fn GlobalMemoryStatusEx(lpbuffer: *mut MEMORYSTATUSEX) -> windows_core::BOOL);

const GR_GDIOBJECTS: u32 = 0;
const GR_USEROBJECTS: u32 = 1;

windows_core::link!("user32.dll" "system" fn GetGuiResources(hprocess: HANDLE, uiflags: u32) -> u32);

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
#[allow(non_snake_case)]
struct FILETIME {
    dwLowDateTime: u32,
    dwHighDateTime: u32,
}

windows_core::link!("kernel32.dll" "system" fn GetProcessTimes(
    hprocess: HANDLE,
    lpcreationtime: *mut FILETIME,
    lpexittime: *mut FILETIME,
    lpkerneltime: *mut FILETIME,
    lpusertime: *mut FILETIME,
) -> windows_core::BOOL);

windows_core::link!("kernel32.dll" "system" fn GetProcessHandleCount(
    hprocess: HANDLE,
    pdwhandlecount: *mut u32,
) -> windows_core::BOOL);

fn filetime_to_ms(ft: FILETIME) -> u64 {
    let ticks = (u64::from(ft.dwHighDateTime) << 32) | u64::from(ft.dwLowDateTime);
    ticks / 10_000
}

/// Current process CPU times and OS handle count from `GetProcessTimes` and `GetProcessHandleCount`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ProcessPerfStats {
    /// Total kernel-mode CPU time in milliseconds.
    pub kernel_time_ms: u64,
    /// Total user-mode CPU time in milliseconds.
    pub user_time_ms: u64,
    /// Open OS handle count held by the current process.
    pub handle_count: u32,
}

impl ProcessPerfStats {
    pub fn current() -> Option<Self> {
        // SAFETY: `GetCurrentProcess()` returns the current process pseudo-handle and all
        // out-pointers reference initialized stack locals matching the Win32 ABI.
        let process = unsafe { GetCurrentProcess() };
        let mut creation = FILETIME::default();
        let mut exit = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        let mut handle_count = 0u32;
        let times_ok = unsafe {
            GetProcessTimes(process, &mut creation, &mut exit, &mut kernel, &mut user)
        };
        let handles_ok = unsafe { GetProcessHandleCount(process, &mut handle_count) };
        if !times_ok.as_bool() && !handles_ok.as_bool() {
            return None;
        }
        Some(Self {
            kernel_time_ms: if times_ok.as_bool() {
                filetime_to_ms(kernel)
            } else {
                0
            },
            user_time_ms: if times_ok.as_bool() {
                filetime_to_ms(user)
            } else {
                0
            },
            handle_count: if handles_ok.as_bool() {
                handle_count
            } else {
                0
            },
        })
    }
}

/// Current process GUI resource handle counts from `GetGuiResources`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GuiResourceCounts {
    /// Count of GDI objects held by the current process (`GR_GDIOBJECTS`).
    pub gdi_handles: u32,
    /// Count of USER objects held by the current process (`GR_USEROBJECTS`).
    pub user_handles: u32,
}

impl GuiResourceCounts {
    pub fn current() -> Option<Self> {
        // SAFETY: `GetCurrentProcess()` returns the current process pseudo-handle and
        // `GetGuiResources` takes plain scalar flags.
        let process = unsafe { GetCurrentProcess() };
        let gdi_handles = unsafe { GetGuiResources(process, GR_GDIOBJECTS) };
        let user_handles = unsafe { GetGuiResources(process, GR_USEROBJECTS) };
        if gdi_handles == 0 && user_handles == 0 {
            return None;
        }
        Some(Self {
            gdi_handles,
            user_handles,
        })
    }
}

impl SystemMemoryStats {
    pub fn current() -> Option<Self> {
        let mut status = MEMORYSTATUSEX {
            dwLength: size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        // SAFETY: `status` is a `#[repr(C)]` `MEMORYSTATUSEX` initialized with its exact size.
        let ok = unsafe { GlobalMemoryStatusEx(&mut status) };
        if !ok.as_bool() {
            return None;
        }
        Some(Self {
            memory_load_percent: status.dwMemoryLoad,
            total_phys_bytes: status.ullTotalPhys,
            avail_phys_bytes: status.ullAvailPhys,
            total_page_file_bytes: status.ullTotalPageFile,
            avail_page_file_bytes: status.ullAvailPageFile,
        })
    }

    /// Bytes currently committed (`total_page_file_bytes - avail_page_file_bytes`, saturating).
    pub fn commit_used_bytes(&self) -> u64 {
        self.total_page_file_bytes
            .saturating_sub(self.avail_page_file_bytes)
    }

    /// Percentage of the system commit limit currently used, or `None` when total is zero.
    pub fn commit_percent(&self) -> Option<f64> {
        if self.total_page_file_bytes == 0 {
            return None;
        }
        Some(self.commit_used_bytes() as f64 * 100.0 / self.total_page_file_bytes as f64)
    }
}

#[cfg(test)]
mod tests {
    use super::{FILETIME, MEMORYSTATUSEX, SystemMemoryStats, filetime_to_ms};

    #[test]
    fn filetime_to_ms_converts_100ns_intervals() {
        assert_eq!(
            filetime_to_ms(FILETIME {
                dwLowDateTime: 0,
                dwHighDateTime: 0,
            }),
            0
        );
        // 10_000 ticks = 1 ms; 25_999 ticks truncates to 2 ms.
        assert_eq!(
            filetime_to_ms(FILETIME {
                dwLowDateTime: 10_000,
                dwHighDateTime: 0,
            }),
            1
        );
        assert_eq!(
            filetime_to_ms(FILETIME {
                dwLowDateTime: 25_999,
                dwHighDateTime: 0,
            }),
            2
        );
        // High dword contribution: 1 << 32 ticks = 4_294_967_296 / 10_000 = 429_496 ms.
        assert_eq!(
            filetime_to_ms(FILETIME {
                dwLowDateTime: 0,
                dwHighDateTime: 1,
            }),
            429_496
        );
    }

    #[test]
    fn query_working_set_counts_resident_private_pages() {
        assert!(super::private_pages_in_working_set().unwrap() > 0);
    }

    #[test]
    fn memory_status_ex_layout_matches_win32() {
        assert_eq!(size_of::<MEMORYSTATUSEX>(), 64);
    }

    #[test]
    fn commit_math_handles_normal_full_saturating_and_zero() {
        let s = SystemMemoryStats {
            memory_load_percent: 50,
            total_phys_bytes: 16 * 1024,
            avail_phys_bytes: 8 * 1024,
            total_page_file_bytes: 2000,
            avail_page_file_bytes: 500,
        };
        assert_eq!(s.commit_used_bytes(), 1500);
        assert_eq!(s.commit_percent(), Some(75.0));

        let full = SystemMemoryStats {
            total_page_file_bytes: 2000,
            avail_page_file_bytes: 0,
            ..Default::default()
        };
        assert_eq!(full.commit_used_bytes(), 2000);
        assert_eq!(full.commit_percent(), Some(100.0));

        let saturating = SystemMemoryStats {
            total_page_file_bytes: 1000,
            avail_page_file_bytes: 1500,
            ..Default::default()
        };
        assert_eq!(saturating.commit_used_bytes(), 0);
        assert_eq!(saturating.commit_percent(), Some(0.0));

        let zero = SystemMemoryStats::default();
        assert_eq!(zero.commit_used_bytes(), 0);
        assert_eq!(zero.commit_percent(), None);
    }
}
