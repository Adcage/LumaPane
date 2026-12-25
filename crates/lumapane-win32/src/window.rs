//! Authoritative DWM window geometry, cloaking, rounded corners, caption hitboxes,
//! process metadata, eligibility filtering, fullscreen detection, and Z-order enumeration.

use std::ffi::c_void;
use std::mem::size_of;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use lumapane_core::{normalize_exe_name, HwndId, RectI32};
use windows::core::{s, w, PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    CloseHandle, BOOL, ERROR_INSUFFICIENT_BUFFER, HANDLE, LPARAM, RECT,
};
use windows::Win32::Graphics::Dwm::{
    DwmGetColorizationColor, DwmGetWindowAttribute, DWMWA_CAPTION_BUTTON_BOUNDS, DWMWA_CLOAKED,
    DWMWA_EXTENDED_FRAME_BOUNDS, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND,
    DWMWCP_ROUNDSMALL, DWM_WINDOW_CORNER_PREFERENCE,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::System::Registry::{
    RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE,
    REG_DWORD, REG_VALUE_TYPE,
};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_TIP, NIIF_WARNING, NIM_ADD, NIM_DELETE,
    NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, EnumWindows, GetAncestor, GetClassNameW, GetWindow,
    GetWindowLongPtrW, GetWindowRect, GetWindowTextLengthW, GetWindowTextW,
    GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, IsZoomed, LoadIconW, GA_ROOT,
    GWL_EXSTYLE, GWL_STYLE, GW_OWNER, HWND_MESSAGE, IDI_WARNING, WINDOW_EX_STYLE, WINDOW_STYLE,
    WS_CAPTION, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW,
};

use crate::dpi::{
    get_dpi_for_hwnd, get_monitor_bounds_for_hwnd, hwnd_from_id, id_from_hwnd, scale_dip_to_px,
    scale_dip_to_px_f32,
};
use crate::error::{Win32Error, Win32Result};

/// Class name prefix reserved for LumaPane native overlay windows.
pub const LUMAPANE_OVERLAY_CLASS_PREFIX: &str = "LumaPane.";

const WINDOWS_11_MIN_BUILD: u32 = 22_000;

static OS_BUILD_NUMBER: OnceLock<u32> = OnceLock::new();

#[repr(C)]
struct RtlOsVersionInfoW {
    dw_os_version_info_size: u32,
    dw_major_version: u32,
    dw_minor_version: u32,
    dw_build_number: u32,
    dw_platform_id: u32,
    sz_csd_version: [u16; 128],
}

type RtlGetVersionFn = unsafe extern "system" fn(*mut RtlOsVersionInfoW) -> i32;

/// RAII wrapper ensuring Win32 kernel `HANDLE`s are always closed via `CloseHandle`.
struct OwnedHandle(HANDLE);

impl OwnedHandle {
    fn raw(&self) -> HANDLE {
        self.0
    }
}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

/// Rounded corner profile reported for a top-level window on Windows 11+.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WindowCornerKind {
    /// Standard Windows 11 window corner radius (8 DIP).
    RoundDefault,
    /// Compact corner radius requested via `DWMWCP_ROUNDSMALL` (4 DIP).
    RoundSmall,
    /// Square corners (Windows 10, maximized window, `DWMWCP_DONOTROUND`, or disabled adaptation).
    Square,
}

impl WindowCornerKind {
    /// Converts this corner profile to physical pixel radius at `dpi`.
    #[must_use]
    pub fn radius_px(self, dpi: u32) -> f32 {
        match self {
            Self::RoundDefault => scale_dip_to_px_f32(8.0, dpi),
            Self::RoundSmall => scale_dip_to_px_f32(4.0, dpi),
            Self::Square => 0.0,
        }
    }
}

/// Process ownership metadata resolved for a window handle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowProcessInfo {
    /// Owning process identifier.
    pub pid: u32,
    /// Lowercase normalized executable filename (e.g. `"notepad.exe"`).
    pub exe_name: String,
    /// Full Win32 filesystem path to the owning executable image.
    pub exe_path: String,
}

/// Returns `true` if `hwnd` is non-null and currently refers to an existing Win32 window.
#[must_use]
pub fn is_valid_window(hwnd: HwndId) -> bool {
    hwnd.raw() != 0 && unsafe { IsWindow(hwnd_from_id(hwnd)).as_bool() }
}

/// Returns `true` if `hwnd` is valid and has the `WS_VISIBLE` flag set.
#[must_use]
pub fn is_window_visible(hwnd: HwndId) -> bool {
    is_valid_window(hwnd) && unsafe { IsWindowVisible(hwnd_from_id(hwnd)).as_bool() }
}

/// Returns `true` if `hwnd` is valid and currently minimized (`IsIconic`).
#[must_use]
pub fn is_window_minimized(hwnd: HwndId) -> bool {
    is_valid_window(hwnd) && unsafe { IsIconic(hwnd_from_id(hwnd)).as_bool() }
}

/// Returns `true` if `hwnd` is valid and currently maximized (`IsZoomed`).
#[must_use]
pub fn is_window_maximized(hwnd: HwndId) -> bool {
    is_valid_window(hwnd) && unsafe { IsZoomed(hwnd_from_id(hwnd)).as_bool() }
}

/// Queries the raw Win32 `GetWindowRect` (which includes invisible DWM drop-shadow borders).
pub fn get_window_rect_raw(hwnd: HwndId) -> Win32Result<RectI32> {
    if !is_valid_window(hwnd) {
        return Err(Win32Error::InvalidWindow(hwnd));
    }

    let mut rect = RECT::default();
    unsafe { GetWindowRect(hwnd_from_id(hwnd), &mut rect) }.map_err(|source| {
        Win32Error::WinApi {
            context: "GetWindowRect",
            source,
        }
    })?;

    Ok(rect_from_win32(rect))
}

/// Queries the visible DWM extended frame bounds without invisible resize shadows,
/// falling back to [`get_window_rect_raw`] if DWM cannot provide a valid rectangle.
pub fn get_extended_frame_bounds(hwnd: HwndId) -> Win32Result<RectI32> {
    if !is_valid_window(hwnd) {
        return Err(Win32Error::InvalidWindow(hwnd));
    }

    let mut rect = RECT::default();
    let dwm_result = unsafe {
        DwmGetWindowAttribute(
            hwnd_from_id(hwnd),
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&mut rect as *mut RECT).cast::<c_void>(),
            size_of::<RECT>() as u32,
        )
    };

    if dwm_result.is_ok() {
        let converted = rect_from_win32(rect);
        if converted.width() > 0 && converted.height() > 0 {
            return Ok(converted);
        }
    }

    get_window_rect_raw(hwnd)
}

/// Returns `true` if DWM marks `hwnd` as cloaked (e.g. UWP background window or another virtual desktop).
#[must_use]
pub fn is_window_cloaked(hwnd: HwndId) -> bool {
    if !is_valid_window(hwnd) {
        return false;
    }

    let mut cloaked: u32 = 0;
    let dwm_result = unsafe {
        DwmGetWindowAttribute(
            hwnd_from_id(hwnd),
            DWMWA_CLOAKED,
            (&mut cloaked as *mut u32).cast::<c_void>(),
            size_of::<u32>() as u32,
        )
    };

    dwm_result.is_ok() && cloaked != 0
}

/// Queries the true Windows build number via `ntdll.dll!RtlGetVersion` (cached once)
/// and returns `true` on Windows 11 (build 22000) or newer.
#[must_use]
pub fn is_windows_11_or_newer() -> bool {
    let build = *OS_BUILD_NUMBER.get_or_init(query_os_build_number);
    build >= WINDOWS_11_MIN_BUILD
}

fn query_os_build_number() -> u32 {
    unsafe {
        let Ok(ntdll) = GetModuleHandleW(w!("ntdll.dll")) else {
            return 0;
        };
        let Some(proc_addr) = GetProcAddress(ntdll, s!("RtlGetVersion")) else {
            return 0;
        };
        let rtl_get_version: RtlGetVersionFn = std::mem::transmute(proc_addr);

        let mut info = RtlOsVersionInfoW {
            dw_os_version_info_size: size_of::<RtlOsVersionInfoW>() as u32,
            dw_major_version: 0,
            dw_minor_version: 0,
            dw_build_number: 0,
            dw_platform_id: 0,
            sz_csd_version: [0; 128],
        };

        if rtl_get_version(&mut info) == 0 {
            info.dw_build_number
        } else {
            0
        }
    }
}

/// Determines the corner rounding profile for `hwnd` so overlays align with Windows 11 window frames.
#[must_use]
pub fn query_window_corner_kind(hwnd: HwndId, adapt_rounded: bool) -> WindowCornerKind {
    if !adapt_rounded
        || !is_valid_window(hwnd)
        || is_window_maximized(hwnd)
        || !is_windows_11_or_newer()
    {
        return WindowCornerKind::Square;
    }

    let mut preference = DWM_WINDOW_CORNER_PREFERENCE::default();
    let dwm_result = unsafe {
        DwmGetWindowAttribute(
            hwnd_from_id(hwnd),
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&mut preference as *mut DWM_WINDOW_CORNER_PREFERENCE).cast::<c_void>(),
            size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
        )
    };

    if dwm_result.is_err() {
        return WindowCornerKind::RoundDefault;
    }

    match preference {
        DWMWCP_DONOTROUND => WindowCornerKind::Square,
        DWMWCP_ROUNDSMALL => WindowCornerKind::RoundSmall,
        _ => WindowCornerKind::RoundDefault,
    }
}

/// Computes the screen-space bounding box of a window's caption minimize button
/// (using `DWMWA_CAPTION_BUTTON_BOUNDS` with a DPI-scaled fallback for custom titlebars).
pub fn get_caption_minimize_rect(hwnd: HwndId) -> Win32Result<RectI32> {
    let bounds = get_extended_frame_bounds(hwnd)?;
    let raw = get_window_rect_raw(hwnd)?;
    let dpi = get_dpi_for_hwnd(hwnd);

    let mut caption_rect = RECT::default();
    let dwm_result = unsafe {
        DwmGetWindowAttribute(
            hwnd_from_id(hwnd),
            DWMWA_CAPTION_BUTTON_BOUNDS,
            (&mut caption_rect as *mut RECT).cast::<c_void>(),
            size_of::<RECT>() as u32,
        )
    };

    if dwm_result.is_ok()
        && caption_rect.right > caption_rect.left
        && caption_rect.bottom > caption_rect.top
    {
        let screen_left = raw.left.saturating_add(caption_rect.left);
        let screen_top = raw.top.saturating_add(caption_rect.top);
        let screen_right = raw.left.saturating_add(caption_rect.right);
        let screen_bottom = raw.top.saturating_add(caption_rect.bottom);
        let cluster_width = screen_right.saturating_sub(screen_left);
        let minimize_width = (cluster_width / 3).max(scale_dip_to_px(36.0, dpi));

        return Ok(RectI32::new(
            screen_left,
            screen_top,
            screen_left.saturating_add(minimize_width),
            screen_bottom,
        ));
    }

    let fallback_left = bounds.right.saturating_sub(scale_dip_to_px(145.0, dpi));
    let fallback_right = bounds.right.saturating_sub(scale_dip_to_px(92.0, dpi));
    let fallback_bottom = bounds
        .top
        .saturating_add(scale_dip_to_px(32.0, dpi))
        .min(bounds.bottom);

    Ok(RectI32::new(
        fallback_left,
        bounds.top,
        fallback_right,
        fallback_bottom,
    ))
}

/// Reads the Win32 class name of `hwnd`, returning an empty string on failure.
#[must_use]
pub fn get_window_class_name(hwnd: HwndId) -> String {
    if !is_valid_window(hwnd) {
        return String::new();
    }

    let mut buf = [0u16; 257];
    let len = unsafe { GetClassNameW(hwnd_from_id(hwnd), &mut buf) };
    if len <= 0 {
        return String::new();
    }

    let clamped = (len as usize).min(buf.len());
    String::from_utf16_lossy(&buf[..clamped])
}

/// Reads the title text of `hwnd`, returning an empty string if untitled or invalid.
#[must_use]
pub fn get_window_title(hwnd: HwndId) -> String {
    if !is_valid_window(hwnd) {
        return String::new();
    }

    let raw = hwnd_from_id(hwnd);
    let len = unsafe { GetWindowTextLengthW(raw) };
    if len <= 0 {
        return String::new();
    }

    let mut buf = vec![0u16; (len as usize).saturating_add(1)];
    let copied = unsafe { GetWindowTextW(raw, &mut buf) };
    if copied <= 0 {
        return String::new();
    }

    let clamped = (copied as usize).min(buf.len());
    String::from_utf16_lossy(&buf[..clamped])
}

/// Returns the owning process ID for `hwnd` without opening the target process handle.
///
/// Useful when distinguishing a recycled HWND (PID changed) from a live higher-integrity
/// window whose `OpenProcess` query fails due to Windows UIPI.
#[must_use]
pub fn get_window_pid(hwnd: HwndId) -> Option<u32> {
    if !is_valid_window(hwnd) {
        return None;
    }

    let mut pid: u32 = 0;
    unsafe {
        GetWindowThreadProcessId(hwnd_from_id(hwnd), Some(&mut pid));
    }
    (pid != 0).then_some(pid)
}

/// Resolves the PID, full executable path, and normalized executable filename for `hwnd`.
#[must_use]
pub fn get_window_process_info(hwnd: HwndId) -> Option<WindowProcessInfo> {
    let pid = get_window_pid(hwnd)?;

    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }
        .ok()
        .map(OwnedHandle)?;

    let mut buf = vec![0u16; 1024];
    loop {
        let mut size = buf.len() as u32;
        let query_res = unsafe {
            QueryFullProcessImageNameW(
                handle.raw(),
                PROCESS_NAME_WIN32,
                PWSTR(buf.as_mut_ptr()),
                &mut size,
            )
        };

        match query_res {
            Ok(()) => {
                let clamped = (size as usize).min(buf.len());
                let exe_path = String::from_utf16_lossy(&buf[..clamped]);
                let exe_name = normalize_exe_name(&exe_path);
                return Some(WindowProcessInfo {
                    pid,
                    exe_name,
                    exe_path,
                });
            }
            Err(err) if err.code() == ERROR_INSUFFICIENT_BUFFER.to_hresult() => {
                if buf.len() >= 32_768 {
                    return None;
                }
                buf.resize(buf.len() * 2, 0);
            }
            Err(_) => return None,
        }
    }
}

/// Returns `true` if `class_name` belongs to Windows shell infrastructure or LumaPane overlays.
#[must_use]
pub fn is_shell_or_system_blacklisted_class(class_name: &str) -> bool {
    matches!(
        class_name,
        "Progman"
            | "WorkerW"
            | "Shell_TrayWnd"
            | "Shell_SecondaryTrayWnd"
            | "MultitaskingViewFrame"
            | "Windows.UI.Core.CoreWindow"
            | "XamlExplorerHostIslandWindow"
            | "NotifyIconOverflowWindow"
            | "TaskListThumbnailWnd"
    ) || class_name.starts_with(LUMAPANE_OVERLAY_CLASS_PREFIX)
}

/// Evaluates whether `hwnd` is a valid, visible, non-cloaked top-level desktop target window,
/// optionally excluding windows belonging to `excluded_pid`.
#[must_use]
pub fn is_eligible_target_window_with_pid_policy(hwnd: HwndId, excluded_pid: Option<u32>) -> bool {
    if !is_valid_window(hwnd) || !is_window_visible(hwnd) || is_window_cloaked(hwnd) {
        return false;
    }

    let raw = hwnd_from_id(hwnd);

    if let Some(excluded) = excluded_pid {
        let mut pid: u32 = 0;
        unsafe {
            GetWindowThreadProcessId(raw, Some(&mut pid));
        }
        if pid == 0 || pid == excluded {
            return false;
        }
    }

    let root = unsafe { GetAncestor(raw, GA_ROOT) };
    if root != raw {
        return false;
    }

    let ex_style = unsafe { GetWindowLongPtrW(raw, GWL_EXSTYLE) } as u32;
    let has_app_window = (ex_style & WS_EX_APPWINDOW.0) != 0;
    let has_tool_window = (ex_style & WS_EX_TOOLWINDOW.0) != 0;
    if has_tool_window && !has_app_window {
        return false;
    }

    let owner = unsafe { GetWindow(raw, GW_OWNER) }.unwrap_or_default();
    if !owner.0.is_null() && !has_app_window {
        return false;
    }

    let class_name = get_window_class_name(hwnd);
    if class_name.is_empty() || is_shell_or_system_blacklisted_class(&class_name) {
        return false;
    }

    let Ok(bounds) = get_extended_frame_bounds(hwnd) else {
        return false;
    };

    bounds.width() > 0 && bounds.height() > 0
}

/// Production eligibility check excluding LumaPane's own process (`current_pid`).
#[must_use]
pub fn is_eligible_target_window(hwnd: HwndId, current_pid: u32) -> bool {
    is_eligible_target_window_with_pid_policy(hwnd, Some(current_pid))
}

/// Returns `true` if `class_name` or `exe_name` identifies a known Windows screenshot capture overlay.
#[must_use]
pub fn is_screenshot_capture_signature(class_name: &str, exe_name: &str) -> bool {
    if matches!(
        class_name,
        "ScreenClippingHost" | "WeChatCapture" | "QQScreenshot" | "SnipasteSnipWnd"
    ) {
        return true;
    }

    let normalized_exe = exe_name.trim().to_ascii_lowercase();
    matches!(
        normalized_exe.as_str(),
        "screenclippinghost.exe"
            | "snippingtool.exe"
            | "snipaste.exe"
            | "pixpin.exe"
            | "sharex.exe"
            | "flameshot.exe"
            | "fscapture.exe"
            | "picpick.exe"
    )
}

/// Returns `true` if `hwnd` belongs to a known Windows screenshot capture overlay window.
#[must_use]
pub fn is_screenshot_capture_window(hwnd: HwndId) -> bool {
    if !is_valid_window(hwnd) {
        return false;
    }
    let class_name = get_window_class_name(hwnd);
    if is_screenshot_capture_signature(&class_name, "") {
        return true;
    }
    get_window_process_info(hwnd)
        .is_some_and(|info| is_screenshot_capture_signature(&class_name, &info.exe_name))
}

/// Returns `true` if `hwnd` is a visible, non-shell window covering its monitor's entire display area
/// (excluding normal maximized windows bounded by a visible taskbar).
#[must_use]
pub fn is_window_fullscreen(hwnd: HwndId) -> bool {
    if !is_valid_window(hwnd)
        || !is_window_visible(hwnd)
        || is_window_minimized(hwnd)
        || is_window_cloaked(hwnd)
    {
        return false;
    }

    let class_name = get_window_class_name(hwnd);
    if class_name.is_empty() || is_shell_or_system_blacklisted_class(&class_name) {
        return false;
    }

    let Ok(bounds) = get_extended_frame_bounds(hwnd) else {
        return false;
    };
    let Ok(mon) = get_monitor_bounds_for_hwnd(hwnd) else {
        return false;
    };

    let covers_monitor = bounds.left <= mon.monitor_rect.left
        && bounds.top <= mon.monitor_rect.top
        && bounds.right >= mon.monitor_rect.right
        && bounds.bottom >= mon.monitor_rect.bottom;
    if !covers_monitor {
        return false;
    }

    if is_window_maximized(hwnd) {
        let has_visible_taskbar = mon.work_rect != mon.monitor_rect;
        let style = unsafe { GetWindowLongPtrW(hwnd_from_id(hwnd), GWL_STYLE) } as u32;
        let has_caption = (style & WS_CAPTION.0) == WS_CAPTION.0;
        if has_visible_taskbar || has_caption {
            return false;
        }
    }

    true
}

struct EnumWindowsState {
    excluded_pid: Option<u32>,
    results: Vec<HwndId>,
}

unsafe extern "system" fn enum_visible_windows_proc(
    hwnd: windows::Win32::Foundation::HWND,
    lparam: LPARAM,
) -> BOOL {
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let Some(state) = (lparam.0 as *mut EnumWindowsState).as_mut() else {
            return BOOL(0);
        };
        let id = id_from_hwnd(hwnd);
        if is_eligible_target_window_with_pid_policy(id, state.excluded_pid) {
            state.results.push(id);
        }
        BOOL(1)
    }));

    result.unwrap_or(BOOL(0))
}

/// Enumerates all eligible visible non-cloaked top-level windows in top-to-bottom Z-order.
#[must_use]
pub fn enumerate_visible_top_level_windows(excluded_pid: Option<u32>) -> Vec<HwndId> {
    let mut state = EnumWindowsState {
        excluded_pid,
        results: Vec::new(),
    };

    let lparam = LPARAM((&mut state as *mut EnumWindowsState) as isize);
    let _ = unsafe { EnumWindows(Some(enum_visible_windows_proc), lparam) };
    state.results
}

const fn rect_from_win32(rect: RECT) -> RectI32 {
    RectI32::new(rect.left, rect.top, rect.right, rect.bottom)
}

fn copy_utf16_truncated<const N: usize>(src: &str, dst: &mut [u16; N]) {
    if N == 0 {
        return;
    }
    dst.fill(0);
    let max_units = N - 1;
    for (idx, unit) in src.encode_utf16().take(max_units).enumerate() {
        dst[idx] = unit;
    }
}

/// Displays a non-blocking Windows system tray balloon / Action Center warning notification
/// on a short-lived background helper thread, cleaning up its temporary notify icon after 8 seconds.
pub fn show_tray_balloon_notification(title: &str, body: &str) {
    let title_owned = title.to_string();
    let body_owned = body.to_string();

    let _ = std::thread::Builder::new()
        .name("lumapane-tray-balloon".to_string())
        .spawn(move || {
            let Ok(hwnd) = (unsafe {
                CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    w!("STATIC"),
                    w!("LumaPaneTrayNotice"),
                    WINDOW_STYLE(0),
                    0,
                    0,
                    0,
                    0,
                    HWND_MESSAGE,
                    None,
                    None,
                    None,
                )
            }) else {
                return;
            };

            let mut nid = NOTIFYICONDATAW {
                cbSize: size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: hwnd,
                uID: 0x4C50_0001,
                uFlags: NIF_ICON | NIF_TIP | NIF_INFO,
                dwInfoFlags: NIIF_WARNING,
                ..Default::default()
            };

            if let Ok(icon) = unsafe { LoadIconW(None, IDI_WARNING) } {
                nid.hIcon = icon;
            }
            copy_utf16_truncated("LumaPane", &mut nid.szTip);
            copy_utf16_truncated(&title_owned, &mut nid.szInfoTitle);
            copy_utf16_truncated(&body_owned, &mut nid.szInfo);

            let added = unsafe { Shell_NotifyIconW(NIM_ADD, &nid).as_bool() };
            if added {
                std::thread::sleep(std::time::Duration::from_secs(8));
                unsafe {
                    let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
                }
            }

            unsafe {
                let _ = DestroyWindow(hwnd);
            }
        });
}

/// Active Windows theme preference and accent color snapshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SystemAppearance {
    /// `true` when Windows Apps theme is dark (`AppsUseLightTheme == 0`).
    pub apps_dark_mode: bool,
    /// Active Windows theme accent color as `(R, G, B)`.
    pub accent_rgb: (u8, u8, u8),
}

/// Fallback Windows accent blue used when registry and DWM color queries are unavailable.
pub const DEFAULT_ACCENT_RGB: (u8, u8, u8) = (0x1D, 0x4E, 0xD8);

impl Default for SystemAppearance {
    fn default() -> Self {
        Self {
            apps_dark_mode: true,
            accent_rgb: DEFAULT_ACCENT_RGB,
        }
    }
}

const SYSTEM_APPEARANCE_CACHE_TTL: Duration = Duration::from_secs(2);
static SYSTEM_APPEARANCE_CACHE: OnceLock<Mutex<Option<(Instant, SystemAppearance)>>> =
    OnceLock::new();

#[must_use]
fn parse_abgr_dword_rgb(abgr: u32) -> (u8, u8, u8) {
    let r = (abgr & 0xFF) as u8;
    let g = ((abgr >> 8) & 0xFF) as u8;
    let b = ((abgr >> 16) & 0xFF) as u8;
    (r, g, b)
}

#[must_use]
fn parse_argb_dword_rgb(argb: u32) -> (u8, u8, u8) {
    let r = ((argb >> 16) & 0xFF) as u8;
    let g = ((argb >> 8) & 0xFF) as u8;
    let b = (argb & 0xFF) as u8;
    (r, g, b)
}

fn read_hkcu_dword(subkey: PCWSTR, value_name: PCWSTR) -> Option<u32> {
    let mut hkey = HKEY::default();
    let open_status =
        unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, subkey, 0, KEY_QUERY_VALUE, &mut hkey) };
    if open_status.is_err() || hkey.is_invalid() {
        return None;
    }

    let mut value_type = REG_VALUE_TYPE(0);
    let mut data: u32 = 0;
    let mut data_len = size_of::<u32>() as u32;
    let query_status = unsafe {
        RegQueryValueExW(
            hkey,
            value_name,
            None,
            Some(&mut value_type),
            Some((&mut data as *mut u32).cast::<u8>()),
            Some(&mut data_len),
        )
    };
    unsafe {
        let _ = RegCloseKey(hkey);
    }

    if query_status.is_ok() && value_type == REG_DWORD && data_len as usize == size_of::<u32>() {
        Some(data)
    } else {
        None
    }
}

/// Directly queries Windows dark/light app theme (`AppsUseLightTheme`) and system accent color.
#[must_use]
pub fn query_system_appearance() -> SystemAppearance {
    let apps_dark_mode = read_hkcu_dword(
        w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
        w!("AppsUseLightTheme"),
    )
    .map(|v| v == 0)
    .unwrap_or(true);

    let accent_rgb = read_hkcu_dword(
        w!(r"Software\Microsoft\Windows\DWM"),
        w!("AccentColor"),
    )
    .map(parse_abgr_dword_rgb)
    .or_else(|| {
        let mut colorization: u32 = 0;
        let mut opaque_blend = BOOL(0);
        unsafe { DwmGetColorizationColor(&mut colorization, &mut opaque_blend) }
            .ok()
            .map(|()| parse_argb_dword_rgb(colorization))
    })
    .unwrap_or(DEFAULT_ACCENT_RGB);

    SystemAppearance {
        apps_dark_mode,
        accent_rgb,
    }
}

/// Returns [`query_system_appearance`] with a short 2-second TTL cache so 60 FPS overlay
/// redraw loops do not hit the registry on every tick.
#[must_use]
pub fn query_system_appearance_cached() -> SystemAppearance {
    let cache = SYSTEM_APPEARANCE_CACHE.get_or_init(|| Mutex::new(None));
    let now = Instant::now();
    if let Ok(mut guard) = cache.lock() {
        if let Some((fetched_at, cached)) = *guard {
            if now.saturating_duration_since(fetched_at) < SYSTEM_APPEARANCE_CACHE_TTL {
                return cached;
            }
        }
        let fresh = query_system_appearance();
        *guard = Some((now, fresh));
        fresh
    } else {
        query_system_appearance()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_accent_dword_parsers_decode_abgr_and_argb_accurately() {
        assert_eq!(parse_abgr_dword_rgb(0xFF_D8_4E_1D), (0x1D, 0x4E, 0xD8));
        assert_eq!(parse_argb_dword_rgb(0xFF_1D_4E_D8), (0x1D, 0x4E, 0xD8));
    }

    #[test]
    fn query_system_appearance_returns_valid_snapshot() {
        let a = query_system_appearance();
        let b = query_system_appearance_cached();
        assert_eq!(a.apps_dark_mode, b.apps_dark_mode);
    }

    #[test]
    fn blacklisted_classes_cover_shell_and_lumapane_overlays() {
        assert!(is_shell_or_system_blacklisted_class("Progman"));
        assert!(is_shell_or_system_blacklisted_class("Shell_TrayWnd"));
        assert!(is_shell_or_system_blacklisted_class("LumaPane.Border"));
        assert!(!is_shell_or_system_blacklisted_class("Notepad"));
    }

    #[test]
    fn corner_radius_scales_with_dpi() {
        assert_eq!(WindowCornerKind::Square.radius_px(96), 0.0);
        assert!((WindowCornerKind::RoundSmall.radius_px(96) - 4.0).abs() < f32::EPSILON);
        assert!((WindowCornerKind::RoundDefault.radius_px(96) - 8.0).abs() < f32::EPSILON);
        assert!((WindowCornerKind::RoundDefault.radius_px(144) - 12.0).abs() < f32::EPSILON);
    }

    #[test]
    fn enum_callback_returns_false_on_null_lparam() {
        let res = unsafe {
            enum_visible_windows_proc(windows::Win32::Foundation::HWND::default(), LPARAM(0))
        };
        assert_eq!(res, BOOL(0));
    }
}
