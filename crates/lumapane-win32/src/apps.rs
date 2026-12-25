//! Running application enumeration and 32x32 PNG Base64 icon extraction with strict GDI RAII cleanup.

use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::mem::size_of;
use std::ptr;
use std::thread;
use std::time::{Duration, Instant};

use base64::Engine as _;
use lumapane_core::{HotkeyOwnerCaptureResult, HwndId, RunningAppInfo};
use png::{BitDepth, ColorType, Encoder};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, BOOL, HANDLE, HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GdiFlush, SelectObject,
    BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP, HBRUSH, HDC, HGDIOBJ,
};
use windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES;
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::UI::Shell::{SHGetFileInfoW, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON};
use windows::Win32::UI::WindowsAndMessaging::{
    DestroyIcon, DrawIconEx, EnumWindows, GetClassLongPtrW, GetForegroundWindow, LoadIconW,
    SendMessageTimeoutW, DI_NORMAL, GCLP_HICON, GCLP_HICONSM, HICON, ICON_BIG, ICON_SMALL,
    ICON_SMALL2, IDI_APPLICATION, SMTO_ABORTIFHUNG, WM_GETICON,
};

use crate::dpi::{hwnd_from_id, id_from_hwnd};
use crate::window::{
    enumerate_visible_top_level_windows, get_window_class_name, get_window_pid,
    get_window_process_info, get_window_rect_raw, get_window_title, is_valid_window,
    is_window_cloaked, is_window_visible, LUMAPANE_OVERLAY_CLASS_PREFIX,
};

const ICON_SIZE_PX: i32 = 32;
const ICON_PIXEL_COUNT: usize = (ICON_SIZE_PX as usize) * (ICON_SIZE_PX as usize);
const ICON_BYTE_LEN: usize = ICON_PIXEL_COUNT * 4;
const ICON_QUERY_TIMEOUT_MS: u32 = 100;

/// RAII wrapper for an `HICON`, calling `DestroyIcon` on drop only when caller-owned.
struct IconHandle {
    raw: HICON,
    owned: bool,
}

impl IconHandle {
    fn owned(raw: HICON) -> Option<Self> {
        if raw.is_invalid() {
            None
        } else {
            Some(Self { raw, owned: true })
        }
    }

    fn borrowed(raw: HICON) -> Option<Self> {
        if raw.is_invalid() {
            None
        } else {
            Some(Self { raw, owned: false })
        }
    }
}

impl Drop for IconHandle {
    fn drop(&mut self) {
        if self.owned && !self.raw.is_invalid() {
            unsafe {
                let _ = DestroyIcon(self.raw);
            }
        }
    }
}

/// RAII wrapper for a GDI memory `HDC`.
struct OwnedMemoryDc(HDC);

impl OwnedMemoryDc {
    fn create_compatible() -> Option<Self> {
        let hdc = unsafe { CreateCompatibleDC(HDC::default()) };
        if hdc.is_invalid() {
            None
        } else {
            Some(Self(hdc))
        }
    }

    fn raw(&self) -> HDC {
        self.0
    }
}

impl Drop for OwnedMemoryDc {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = DeleteDC(self.0);
            }
        }
    }
}

/// RAII wrapper for a top-down 32-bit BGRA `HBITMAP` created via `CreateDIBSection`.
struct OwnedDibSection {
    bitmap: HBITMAP,
    bits: *mut u8,
}

impl OwnedDibSection {
    fn create_top_down_bgra(hdc: HDC, width: i32, height: i32) -> Option<Self> {
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let mut bits_ptr: *mut c_void = ptr::null_mut();
        let bitmap =
            unsafe { CreateDIBSection(hdc, &bmi, DIB_RGB_COLORS, &mut bits_ptr, None, 0).ok()? };

        if bitmap.is_invalid() || bits_ptr.is_null() {
            if !bitmap.is_invalid() {
                unsafe {
                    let _ = DeleteObject(HGDIOBJ(bitmap.0));
                }
            }
            return None;
        }

        Some(Self {
            bitmap,
            bits: bits_ptr.cast::<u8>(),
        })
    }

    fn handle(&self) -> HBITMAP {
        self.bitmap
    }

    fn bits_mut_ptr(&self) -> *mut u8 {
        self.bits
    }
}

impl Drop for OwnedDibSection {
    fn drop(&mut self) {
        if !self.bitmap.is_invalid() {
            unsafe {
                let _ = DeleteObject(HGDIOBJ(self.bitmap.0));
            }
        }
    }
}

/// RAII guard restoring the previous GDI object into `hdc` before the bitmap or DC is destroyed.
struct SelectedGdiObject {
    hdc: HDC,
    previous: HGDIOBJ,
}

impl SelectedGdiObject {
    fn select(hdc: HDC, object: HGDIOBJ) -> Option<Self> {
        let previous = unsafe { SelectObject(hdc, object) };
        if previous.is_invalid() {
            None
        } else {
            Some(Self { hdc, previous })
        }
    }
}

impl Drop for SelectedGdiObject {
    fn drop(&mut self) {
        if !self.hdc.is_invalid() && !self.previous.is_invalid() {
            unsafe {
                let _ = SelectObject(self.hdc, self.previous);
            }
        }
    }
}

/// Extracts a 32x32 PNG `data:image/png;base64,...` icon for a window or its executable path.
#[must_use]
pub fn extract_window_or_exe_icon_data_url(hwnd: HwndId, exe_path: &str) -> Option<String> {
    let icon = resolve_icon_handle(hwnd, exe_path)?;
    render_icon_to_png_data_url(icon.raw)
}

/// Extracts a 32x32 top-down premultiplied BGRA (`4096`-byte) icon buffer suitable for
/// `ID2D1RenderTarget::CreateBitmap` (`DXGI_FORMAT_B8G8R8A8_UNORM` + `D2D1_ALPHA_MODE_PREMULTIPLIED`).
#[must_use]
pub fn extract_window_or_exe_icon_premultiplied_bgra32(
    hwnd: HwndId,
    exe_path: &str,
) -> Option<Vec<u8>> {
    let icon = resolve_icon_handle(hwnd, exe_path)?;
    let straight_bgra = render_icon_to_straight_bgra32(icon.raw)?;
    Some(premultiply_straight_bgra(&straight_bgra))
}

fn resolve_icon_handle(hwnd: HwndId, exe_path: &str) -> Option<IconHandle> {
    if !exe_path.is_empty() {
        let wide_path: Vec<u16> = exe_path.encode_utf16().chain(std::iter::once(0)).collect();
        let mut shfi = SHFILEINFOW::default();
        let res = unsafe {
            SHGetFileInfoW(
                PCWSTR(wide_path.as_ptr()),
                FILE_FLAGS_AND_ATTRIBUTES(0),
                Some(&mut shfi),
                size_of::<SHFILEINFOW>() as u32,
                SHGFI_ICON | SHGFI_LARGEICON,
            )
        };
        if res != 0 {
            if let Some(owned) = IconHandle::owned(shfi.hIcon) {
                return Some(owned);
            }
        }
    }

    if is_valid_window(hwnd) {
        let raw_hwnd = hwnd_from_id(hwnd);
        for icon_slot in [ICON_BIG, ICON_SMALL2, ICON_SMALL] {
            let mut result: usize = 0;
            let sent = unsafe {
                SendMessageTimeoutW(
                    raw_hwnd,
                    WM_GETICON,
                    WPARAM(icon_slot as usize),
                    LPARAM(0),
                    SMTO_ABORTIFHUNG,
                    ICON_QUERY_TIMEOUT_MS,
                    Some(&mut result),
                )
            };
            if sent.0 != 0 && result != 0 {
                if let Some(borrowed) = IconHandle::borrowed(HICON(result as *mut c_void)) {
                    return Some(borrowed);
                }
            }
        }

        for class_slot in [GCLP_HICON, GCLP_HICONSM] {
            let raw_icon = unsafe { GetClassLongPtrW(raw_hwnd, class_slot) };
            if raw_icon != 0 {
                if let Some(borrowed) = IconHandle::borrowed(HICON(raw_icon as *mut c_void)) {
                    return Some(borrowed);
                }
            }
        }
    }

    let fallback = unsafe { LoadIconW(None, IDI_APPLICATION) }.ok()?;
    IconHandle::borrowed(fallback)
}

fn render_icon_to_straight_bgra32(hicon: HICON) -> Option<Vec<u8>> {
    // Declaration order guarantees Drop runs in reverse: SelectedGdiObject -> OwnedDibSection -> OwnedMemoryDc.
    let mem_dc = OwnedMemoryDc::create_compatible()?;
    let dib = OwnedDibSection::create_top_down_bgra(mem_dc.raw(), ICON_SIZE_PX, ICON_SIZE_PX)?;
    let _selected = SelectedGdiObject::select(mem_dc.raw(), HGDIOBJ(dib.handle().0))?;

    unsafe {
        ptr::write_bytes(dib.bits_mut_ptr(), 0, ICON_BYTE_LEN);
        DrawIconEx(
            mem_dc.raw(),
            0,
            0,
            hicon,
            ICON_SIZE_PX,
            ICON_SIZE_PX,
            0,
            HBRUSH::default(),
            DI_NORMAL,
        )
        .ok()?;
        let _ = GdiFlush();
    }

    let raw_bgra = unsafe { std::slice::from_raw_parts(dib.bits_mut_ptr(), ICON_BYTE_LEN) };
    Some(normalize_straight_bgra_with_legacy_alpha_fixup(raw_bgra))
}

fn render_icon_to_png_data_url(hicon: HICON) -> Option<String> {
    let straight_bgra = render_icon_to_straight_bgra32(hicon)?;
    let rgba = convert_straight_bgra_to_rgba(&straight_bgra);

    let png_bytes = encode_rgba_png(&rgba, ICON_SIZE_PX as u32, ICON_SIZE_PX as u32)?;
    let encoded = base64::engine::general_purpose::STANDARD.encode(&png_bytes);
    Some(format!("data:image/png;base64,{encoded}"))
}

fn normalize_straight_bgra_with_legacy_alpha_fixup(bgra: &[u8]) -> Vec<u8> {
    let mut normalized = bgra.to_vec();
    let all_alpha_zero = normalized.as_chunks::<4>().0.iter().all(|px| px[3] == 0);

    if all_alpha_zero {
        for px in normalized.as_chunks_mut::<4>().0 {
            if px[0] != 0 || px[1] != 0 || px[2] != 0 {
                px[3] = 255;
            }
        }
    }

    normalized
}

fn convert_straight_bgra_to_rgba(straight_bgra: &[u8]) -> Vec<u8> {
    let mut rgba = vec![0u8; straight_bgra.len()];
    for (src, dst) in straight_bgra
        .as_chunks::<4>()
        .0
        .iter()
        .zip(rgba.as_chunks_mut::<4>().0.iter_mut())
    {
        dst[0] = src[2];
        dst[1] = src[1];
        dst[2] = src[0];
        dst[3] = src[3];
    }
    rgba
}

fn premultiply_straight_bgra(straight_bgra: &[u8]) -> Vec<u8> {
    let mut premul = vec![0u8; straight_bgra.len()];
    for (src, dst) in straight_bgra
        .as_chunks::<4>()
        .0
        .iter()
        .zip(premul.as_chunks_mut::<4>().0.iter_mut())
    {
        let alpha = u16::from(src[3]);
        dst[0] = ((u16::from(src[0]) * alpha + 127) / 255) as u8;
        dst[1] = ((u16::from(src[1]) * alpha + 127) / 255) as u8;
        dst[2] = ((u16::from(src[2]) * alpha + 127) / 255) as u8;
        dst[3] = src[3];
    }
    premul
}

#[cfg(test)]
fn convert_bgra_to_rgba_with_legacy_alpha_fixup(bgra: &[u8]) -> Vec<u8> {
    let straight = normalize_straight_bgra_with_legacy_alpha_fixup(bgra);
    convert_straight_bgra_to_rgba(&straight)
}

fn encode_rgba_png(rgba: &[u8], width: u32, height: u32) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    {
        let mut encoder = Encoder::new(&mut out, width, height);
        encoder.set_color(ColorType::Rgba);
        encoder.set_depth(BitDepth::Eight);
        let mut writer = encoder.write_header().ok()?;
        writer.write_image_data(rgba).ok()?;
    }
    Some(out)
}

/// Enumerates visible titled top-level desktop windows with process metadata and cached PNG icons.
#[must_use]
pub fn enumerate_running_apps(excluded_pid: Option<u32>) -> Vec<RunningAppInfo> {
    let windows = enumerate_visible_top_level_windows(excluded_pid);
    let mut icon_cache: HashMap<String, Option<String>> = HashMap::new();
    let mut apps = Vec::with_capacity(windows.len());

    for hwnd in windows {
        let title = get_window_title(hwnd);
        if title.trim().is_empty() {
            continue;
        }

        let Some(proc_info) = get_window_process_info(hwnd) else {
            continue;
        };

        let class_name = get_window_class_name(hwnd);
        let icon_data_url = if proc_info.exe_path.is_empty() {
            extract_window_or_exe_icon_data_url(hwnd, "")
        } else {
            let cache_key = proc_info.exe_path.to_lowercase();
            if let Some(cached) = icon_cache.get(&cache_key) {
                cached.clone()
            } else {
                let extracted = extract_window_or_exe_icon_data_url(hwnd, &proc_info.exe_path);
                icon_cache.insert(cache_key, extracted.clone());
                extracted
            }
        };

        apps.push(RunningAppInfo {
            hwnd,
            pid: proc_info.pid,
            exe_name: proc_info.exe_name,
            class_name,
            title,
            icon_data_url,
            active_profile_snapshot: None,
        });
    }

    apps
}

/// RAII wrapper for Win32 `CreateToolhelp32Snapshot` handles.
struct SnapshotHandle(HANDLE);

impl Drop for SnapshotHandle {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: Handle was returned by `CreateToolhelp32Snapshot` and owned exclusively here.
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

fn wide_cstr_to_string(buf: &[u16]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
}

/// Enumerates all currently running process executable names (including hidden tray daemons and
/// elevated processes) using read-only `CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)`.
#[must_use]
pub fn enumerate_running_process_names() -> Vec<String> {
    // SAFETY: Standard read-only Win32 process snapshot requiring no elevation or OpenProcess.
    let Ok(raw_handle) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else {
        return Vec::new();
    };
    let handle = SnapshotHandle(raw_handle);
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };

    let mut seen_lower: HashSet<String> = HashSet::new();
    let mut names = Vec::new();

    // SAFETY: `handle.0` is a valid ToolHelp snapshot and `entry.dwSize` is initialized.
    if unsafe { Process32FirstW(handle.0, &mut entry) }.is_ok() {
        loop {
            let exe = wide_cstr_to_string(&entry.szExeFile);
            let trimmed = exe.trim();
            if !trimmed.is_empty() && seen_lower.insert(trimmed.to_ascii_lowercase()) {
                names.push(trimmed.to_string());
            }
            // SAFETY: Iterating next entry from the same valid snapshot.
            if unsafe { Process32NextW(handle.0, &mut entry) }.is_err() {
                break;
            }
        }
    }

    names
}

/// Resolves a process executable name by PID via `CreateToolhelp32Snapshot`, working even across
/// UIPI boundaries where `OpenProcess` returns `ACCESS_DENIED`.
#[must_use]
pub fn resolve_exe_name_by_pid(target_pid: u32) -> Option<String> {
    if target_pid == 0 {
        return None;
    }
    // SAFETY: Standard read-only Win32 process snapshot.
    let raw_handle = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }.ok()?;
    let handle = SnapshotHandle(raw_handle);
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };

    // SAFETY: `handle.0` is valid and `entry.dwSize` is initialized.
    if unsafe { Process32FirstW(handle.0, &mut entry) }.is_ok() {
        loop {
            if entry.th32ProcessID == target_pid {
                let exe = wide_cstr_to_string(&entry.szExeFile);
                let trimmed = exe.trim();
                if !trimmed.is_empty() {
                    return Some(trimmed.to_string());
                }
                return None;
            }
            // SAFETY: Iterating next entry from the same valid snapshot.
            if unsafe { Process32NextW(handle.0, &mut entry) }.is_err() {
                break;
            }
        }
    }

    None
}

fn is_owner_capture_noise_class(class_name: &str) -> bool {
    let trimmed = class_name.trim();
    if trimmed.is_empty() {
        return false;
    }
    if trimmed.starts_with(LUMAPANE_OVERLAY_CLASS_PREFIX) {
        return true;
    }
    matches!(
        trimmed,
        "Shell_TrayWnd"
            | "Shell_SecondaryTrayWnd"
            | "Progman"
            | "WorkerW"
            | "NotifyIconOverflowWindow"
            | "TopLevelWindowForOverflowXamlIsland"
            | "tooltips_class32"
            | "SysShadow"
            | "IME"
            | "MSCTFIME UI"
            | "CiceroUIWndFrame"
            | "EdgeUiInputTopWndClass"
            | "MultitaskingViewFrame"
    )
}

struct VisibleSnapshotCtx {
    excluded_pid: u32,
    hwnds: Vec<HwndId>,
}

unsafe extern "system" fn collect_visible_non_excluded_hwnds(hwnd: HWND, lparam: LPARAM) -> BOOL {
    if lparam.0 == 0 {
        return BOOL(0);
    }
    let ctx = &mut *(lparam.0 as *mut VisibleSnapshotCtx);
    let id = id_from_hwnd(hwnd);
    if !is_window_visible(id) || is_window_cloaked(id) {
        return BOOL(1);
    }
    if let Some(pid) = get_window_pid(id) {
        if pid == ctx.excluded_pid {
            return BOOL(1);
        }
    }
    if let Ok(rect) = get_window_rect_raw(id) {
        if rect.width() < 16 || rect.height() < 16 {
            return BOOL(1);
        }
    }
    ctx.hwnds.push(id);
    BOOL(1)
}

fn snapshot_external_visible_windows(excluded_pid: u32) -> Vec<HwndId> {
    let mut ctx = VisibleSnapshotCtx {
        excluded_pid,
        hwnds: Vec::new(),
    };
    let lparam = LPARAM((&mut ctx as *mut VisibleSnapshotCtx) as isize);
    // SAFETY: `ctx` lives for the entire synchronous duration of `EnumWindows`.
    let _ = unsafe { EnumWindows(Some(collect_visible_non_excluded_hwnds), lparam) };
    ctx.hwnds
}

fn build_captured_owner_result(hwnd: HwndId, signal: &str) -> Option<HotkeyOwnerCaptureResult> {
    if !is_valid_window(hwnd) {
        return None;
    }
    let class_name = get_window_class_name(hwnd);
    if is_owner_capture_noise_class(&class_name) {
        return None;
    }
    let pid = get_window_pid(hwnd)?;
    let proc_info = get_window_process_info(hwnd);
    let exe_name = proc_info
        .as_ref()
        .map(|info| info.exe_name.clone())
        .or_else(|| resolve_exe_name_by_pid(pid));
    let exe_path = proc_info
        .as_ref()
        .map(|info| info.exe_path.as_str())
        .unwrap_or("");
    let icon_data_url = extract_window_or_exe_icon_data_url(hwnd, exe_path);
    let title = get_window_title(hwnd);
    let window_title = if title.trim().is_empty() {
        None
    } else {
        Some(title)
    };

    Some(HotkeyOwnerCaptureResult {
        detected: true,
        exe_name,
        window_title,
        class_name: if class_name.is_empty() {
            None
        } else {
            Some(class_name)
        },
        pid: Some(pid),
        icon_data_url,
        signal: Some(signal.to_string()),
        message: None,
    })
}

/// Observes foreground focus switches and newly appearing visible top-level windows/overlays for
/// up to `timeout_ms` to identify which external application reacted to a user-pressed hotkey.
///
/// Uses only read-only Win32 inspection APIs (`GetForegroundWindow`, `EnumWindows`,
/// `CreateToolhelp32Snapshot`) with zero global keyboard hooks and zero DLL injection.
#[must_use]
pub fn capture_foreground_or_popup_owner(
    excluded_pid: u32,
    timeout_ms: u64,
) -> HotkeyOwnerCaptureResult {
    let bounded_timeout = Duration::from_millis(timeout_ms.clamp(250, 10_000));
    let poll_interval = Duration::from_millis(25);

    // SAFETY: `GetForegroundWindow` is a read-only Win32 query.
    let initial_fg = id_from_hwnd(unsafe { GetForegroundWindow() });
    let initial_visible: HashSet<isize> = snapshot_external_visible_windows(excluded_pid)
        .into_iter()
        .map(|id| id.0)
        .collect();

    let deadline = Instant::now() + bounded_timeout;
    while Instant::now() < deadline {
        thread::sleep(poll_interval);

        // 1. Check for foreground window switch away from our own process.
        // SAFETY: Read-only Win32 query.
        let fg = id_from_hwnd(unsafe { GetForegroundWindow() });
        if fg.0 != 0 && fg != initial_fg {
            if let Some(pid) = get_window_pid(fg) {
                if pid != excluded_pid {
                    if let Some(captured) = build_captured_owner_result(fg, "foreground") {
                        return captured;
                    }
                }
            }
        }

        // 2. Check for brand-new visible external popup/overlay windows (e.g. screenshot or GPU overlays).
        for hwnd in snapshot_external_visible_windows(excluded_pid) {
            if initial_visible.contains(&hwnd.0) {
                continue;
            }
            if let Some(captured) = build_captured_owner_result(hwnd, "popup") {
                return captured;
            }
        }
    }

    HotkeyOwnerCaptureResult {
        detected: false,
        exe_name: None,
        window_title: None,
        class_name: None,
        pid: None,
        icon_data_url: None,
        signal: None,
        message: Some(
            "在等待时间内未检测到外部窗口弹出或前台焦点切换。占用该热键的软件可能在后台静默响应（如切歌、静音或后台录屏），请结合上方进程线索或排查系统托盘程序。"
                .to_string(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bgra_to_rgba_preserves_alpha_and_fixes_legacy_zero_alpha_icons() {
        let modern = [10u8, 20, 30, 128, 0, 0, 0, 0];
        assert_eq!(
            convert_bgra_to_rgba_with_legacy_alpha_fixup(&modern),
            vec![30, 20, 10, 128, 0, 0, 0, 0]
        );

        let legacy = [10u8, 20, 30, 0, 0, 0, 0, 0];
        assert_eq!(
            convert_bgra_to_rgba_with_legacy_alpha_fixup(&legacy),
            vec![30, 20, 10, 255, 0, 0, 0, 0]
        );
    }

    #[test]
    fn png_encoder_writes_valid_png_signature() {
        let rgba = vec![255u8; 4 * 4 * 4];
        let encoded = encode_rgba_png(&rgba, 4, 4).expect("png encoding should succeed");
        assert!(encoded.starts_with(b"\x89PNG\r\n\x1a\n"));
    }

    #[test]
    fn premultiply_bgra_scales_channels_accurately_and_handles_legacy_alpha() {
        let modern_raw = [100u8, 200, 50, 128, 255, 128, 64, 255, 90, 90, 90, 0];
        let normalized = normalize_straight_bgra_with_legacy_alpha_fixup(&modern_raw);
        let premul = premultiply_straight_bgra(&normalized);
        assert_eq!(
            premul,
            vec![
                50, 100, 25, 128, // (c * 128 + 127) / 255
                255, 128, 64, 255, // opaque identity
                0, 0, 0, 0 // transparent zeroed
            ]
        );

        let legacy_raw = [40u8, 80, 160, 0, 0, 0, 0, 0];
        let legacy_norm = normalize_straight_bgra_with_legacy_alpha_fixup(&legacy_raw);
        let legacy_premul = premultiply_straight_bgra(&legacy_norm);
        assert_eq!(legacy_premul, vec![40, 80, 160, 255, 0, 0, 0, 0]);
    }

    #[test]
    fn toolhelp_process_enumeration_and_pid_resolution_include_current_process() {
        let current_pid = std::process::id();
        let resolved =
            resolve_exe_name_by_pid(current_pid).expect("current process PID should resolve");
        assert!(resolved.to_ascii_lowercase().ends_with(".exe"));

        let names = enumerate_running_process_names();
        assert!(!names.is_empty());
        assert!(
            names
                .iter()
                .any(|name| name.eq_ignore_ascii_case(&resolved)),
            "expected running process list to contain current process {resolved}"
        );
    }

    #[test]
    fn owner_capture_noise_filter_skips_shell_and_lumapane_overlays() {
        assert!(is_owner_capture_noise_class("Shell_TrayWnd"));
        assert!(is_owner_capture_noise_class("tooltips_class32"));
        assert!(is_owner_capture_noise_class("LumaPane.HoverToolbar"));
        assert!(!is_owner_capture_noise_class("WeChatMainWndForPC"));
        assert!(!is_owner_capture_noise_class("ScreenClippingHost"));
    }
}
