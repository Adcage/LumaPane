//! Per-Monitor DPI v2 scaling helpers and monitor / virtual-screen geometry queries.

use std::ffi::c_void;
use std::mem::size_of;

use lumapane_core::{HwndId, RectI32};
use windows::core::Error as WinError;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};

use crate::error::{Win32Error, Win32Result};
use crate::window::is_valid_window;

/// Standard Windows 100% scale baseline DPI (96 DPI).
pub const BASE_DPI: u32 = 96;

/// Converts a platform-neutral [`HwndId`] into a Win32 [`HWND`].
#[must_use]
pub fn hwnd_from_id(id: HwndId) -> HWND {
    HWND(id.raw() as *mut c_void)
}

/// Converts a Win32 [`HWND`] into a platform-neutral [`HwndId`].
#[must_use]
pub fn id_from_hwnd(hwnd: HWND) -> HwndId {
    HwndId::from_raw(hwnd.0 as isize)
}

/// Queries the effective DPI for `hwnd`, falling back to [`BASE_DPI`] if unavailable.
#[must_use]
pub fn get_dpi_for_hwnd(hwnd: HwndId) -> u32 {
    if hwnd.raw() == 0 {
        return BASE_DPI;
    }
    let dpi = unsafe { GetDpiForWindow(hwnd_from_id(hwnd)) };
    if dpi == 0 {
        BASE_DPI
    } else {
        dpi
    }
}

/// Scales a device-independent pixel (DIP) value to physical pixels at `dpi` as `f32`.
#[must_use]
pub fn scale_dip_to_px_f32(dip: f32, dpi: u32) -> f32 {
    (dip * (dpi as f32)) / (BASE_DPI as f32)
}

/// Scales a device-independent pixel (DIP) value to rounded physical pixels at `dpi`.
#[must_use]
pub fn scale_dip_to_px(dip: f32, dpi: u32) -> i32 {
    scale_dip_to_px_f32(dip, dpi).round() as i32
}

/// Full display and usable desktop work-area bounds of a monitor in virtual screen coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MonitorBounds {
    /// Complete monitor area including taskbar space.
    pub monitor_rect: RectI32,
    /// Work area excluding docked taskbars and appbars.
    pub work_rect: RectI32,
}

/// Queries the nearest monitor bounds and work area for a valid window handle.
pub fn get_monitor_bounds_for_hwnd(hwnd: HwndId) -> Win32Result<MonitorBounds> {
    if !is_valid_window(hwnd) {
        return Err(Win32Error::InvalidWindow(hwnd));
    }

    let hmonitor = unsafe { MonitorFromWindow(hwnd_from_id(hwnd), MONITOR_DEFAULTTONEAREST) };
    if hmonitor.is_invalid() {
        return Err(Win32Error::WinApi {
            context: "MonitorFromWindow",
            source: WinError::from_win32(),
        });
    }

    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };

    let ok = unsafe { GetMonitorInfoW(hmonitor, &mut info).as_bool() };
    if !ok {
        return Err(Win32Error::WinApi {
            context: "GetMonitorInfoW",
            source: WinError::from_win32(),
        });
    }

    Ok(MonitorBounds {
        monitor_rect: RectI32::new(
            info.rcMonitor.left,
            info.rcMonitor.top,
            info.rcMonitor.right,
            info.rcMonitor.bottom,
        ),
        work_rect: RectI32::new(
            info.rcWork.left,
            info.rcWork.top,
            info.rcWork.right,
            info.rcWork.bottom,
        ),
    })
}

/// Returns the bounding rectangle spanning all active monitors in virtual desktop coordinates.
#[must_use]
pub fn get_virtual_screen_bounds() -> RectI32 {
    let x = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
    let y = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) };
    let width = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) };
    let height = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) };

    RectI32::new(x, y, x.saturating_add(width), y.saturating_add(height))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_dip_converts_accurately_across_dpis() {
        assert_eq!(scale_dip_to_px(10.0, BASE_DPI), 10);
        assert_eq!(scale_dip_to_px(10.0, 120), 13);
        assert_eq!(scale_dip_to_px(10.0, 144), 15);
        assert_eq!(scale_dip_to_px(10.0, 192), 20);
        assert!((scale_dip_to_px_f32(8.0, 144) - 12.0).abs() < f32::EPSILON);
    }

    #[test]
    fn hwnd_roundtrip_preserves_raw_value() {
        let id = HwndId::from_raw(0x1234_5678);
        assert_eq!(id_from_hwnd(hwnd_from_id(id)), id);
        assert_eq!(get_dpi_for_hwnd(HwndId::from_raw(0)), BASE_DPI);
    }
}
