//! Monitor enumeration and DPI queries.

use crate::bindings::*;
use crate::wide::from_wide;
use windows_core::BOOL;

pub use crate::bindings::HMONITOR;

#[derive(Clone, Debug)]
pub struct MonitorInfo {
    pub handle: HMONITOR,
    /// GDI device name such as `\\.\DISPLAY1`.
    pub device_name: String,
    /// Full monitor rectangle in virtual-screen pixels.
    pub bounds: RECT,
    /// Work area (excluding taskbar) in virtual-screen pixels.
    pub work_area: RECT,
    /// Effective DPI (96 = 100%).
    pub dpi: u32,
    pub primary: bool,
    /// Current display refresh rate in Hz, or `None` if unavailable or reported as 0/1 (hardware default).
    pub refresh_hz: Option<u32>,
}

impl MonitorInfo {
    pub fn scale(&self) -> f32 {
        self.dpi.max(1) as f32 / USER_DEFAULT_SCREEN_DPI as f32
    }
}

pub fn enumerate() -> Vec<MonitorInfo> {
    let mut monitors: Vec<MonitorInfo> = Vec::new();
    // SAFETY: the callback only runs during this call and receives a pointer to `monitors`.
    unsafe {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(enum_proc),
            LPARAM(&mut monitors as *mut Vec<MonitorInfo> as isize),
        );
    }
    monitors
}

unsafe extern "system" fn enum_proc(
    monitor: HMONITOR,
    _hdc: HDC,
    _rect: *mut RECT,
    data: LPARAM,
) -> BOOL {
    // SAFETY: `data` is the `Vec` pointer passed by `enumerate` on this same thread.
    let monitors = unsafe { &mut *(data.0 as *mut Vec<MonitorInfo>) };
    if let Some(info) = query(monitor) {
        monitors.push(info);
    }
    BOOL(1)
}

/// Queries a single monitor handle.
pub fn query(monitor: HMONITOR) -> Option<MonitorInfo> {
    let mut info = MONITORINFOEXW {
        Base: MONITORINFO {
            cbSize: size_of::<MONITORINFOEXW>() as u32,
            ..Default::default()
        },
        szDevice: [0; 32],
    };
    // SAFETY: `info.cbSize` announces the EX layout; out-pointers reference locals.
    unsafe {
        if !GetMonitorInfoW(monitor, (&mut info as *mut MONITORINFOEXW).cast()).as_bool() {
            return None;
        }
        let mut dpi_x = USER_DEFAULT_SCREEN_DPI as u32;
        let mut dpi_y = dpi_x;
        let hr = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y);
        if hr.is_err() || dpi_x == 0 {
            tracing::debug!(
                hresult = ?hr,
                dpi_x,
                "GetDpiForMonitor failed or returned 0; falling back to default DPI"
            );
            dpi_x = USER_DEFAULT_SCREEN_DPI as u32;
        }
        let refresh_hz = query_refresh_hz(&info.szDevice);
        Some(MonitorInfo {
            handle: monitor,
            device_name: from_wide(&info.szDevice),
            bounds: info.Base.rcMonitor,
            work_area: info.Base.rcWork,
            dpi: dpi_x,
            primary: info.Base.dwFlags & MONITORINFOF_PRIMARY as u32 != 0,
            refresh_hz,
        })
    }
}

const ENUM_CURRENT_SETTINGS: u32 = -1i32 as u32;

#[repr(C)]
#[derive(Clone, Copy)]
struct DevModeW {
    dm_device_name: [u16; 32],
    dm_spec_version: u16,
    dm_driver_version: u16,
    dm_size: u16,
    dm_driver_extra: u16,
    dm_fields: u32,
    _union_display_or_printer: [u32; 4],
    dm_color: i16,
    dm_duplex: i16,
    dm_y_resolution: i16,
    dm_tt_option: i16,
    dm_collate: i16,
    dm_form_name: [u16; 32],
    dm_log_pixels: u16,
    dm_bits_per_pel: u32,
    dm_pels_width: u32,
    dm_pels_height: u32,
    dm_display_flags: u32,
    dm_display_frequency: u32,
    dm_icm_method: u32,
    dm_icm_intent: u32,
    dm_media_type: u32,
    dm_dither_type: u32,
    dm_reserved1: u32,
    dm_reserved2: u32,
    dm_panning_width: u32,
    dm_panning_height: u32,
}

const _: () = {
    assert!(size_of::<DevModeW>() == 220);
    assert!(core::mem::offset_of!(DevModeW, dm_size) == 68);
    assert!(core::mem::offset_of!(DevModeW, dm_display_frequency) == 184);
};

windows_core::link!("user32.dll" "system" fn EnumDisplaySettingsW(
    lpszdevicename: windows_core::PCWSTR,
    imodenum: u32,
    lpdevmode: *mut DevModeW,
) -> BOOL);

fn normalize_refresh_hz(raw: u32) -> Option<u32> {
    if raw <= 1 { None } else { Some(raw) }
}

fn query_refresh_hz(device_name: &[u16; 32]) -> Option<u32> {
    let mut mode: DevModeW = unsafe { core::mem::zeroed() };
    mode.dm_size = size_of::<DevModeW>() as u16;
    // SAFETY: `device_name` is a NUL-terminated buffer from `MONITORINFOEXW::szDevice`,
    // and `mode.dm_size` is initialized to the exact `DEVMODEW` size.
    let ok = unsafe {
        EnumDisplaySettingsW(
            windows_core::PCWSTR(device_name.as_ptr()),
            ENUM_CURRENT_SETTINGS,
            &mut mode,
        )
    };
    if !ok.as_bool() {
        return None;
    }
    normalize_refresh_hz(mode.dm_display_frequency)
}

#[cfg(test)]
mod tests {
    use super::normalize_refresh_hz;

    #[test]
    fn refresh_hz_filters_default_placeholders() {
        assert_eq!(normalize_refresh_hz(0), None);
        assert_eq!(normalize_refresh_hz(1), None);
        assert_eq!(normalize_refresh_hz(60), Some(60));
        assert_eq!(normalize_refresh_hz(144), Some(144));
    }
}

pub fn monitor_from_window(hwnd: HWND) -> HMONITOR {
    // SAFETY: plain FFI call.
    unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST as u32) }
}

pub fn monitor_from_point(x: i32, y: i32) -> HMONITOR {
    // SAFETY: plain FFI call.
    unsafe { MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST as u32) }
}

pub fn dpi_for_window(hwnd: HWND) -> u32 {
    // SAFETY: plain FFI call.
    unsafe { GetDpiForWindow(hwnd) }
}

pub fn system_dpi() -> u32 {
    // SAFETY: plain FFI call.
    unsafe { GetDpiForSystem() }
}
