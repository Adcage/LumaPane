//! Running application enumeration and 32x32 PNG Base64 icon extraction with strict GDI RAII cleanup.

use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::size_of;
use std::ptr;

use base64::Engine as _;
use lumapane_core::{HwndId, RunningAppInfo};
use png::{BitDepth, ColorType, Encoder};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GdiFlush, SelectObject,
    BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP, HBRUSH, HDC, HGDIOBJ,
};
use windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES;
use windows::Win32::UI::Shell::{SHGetFileInfoW, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON};
use windows::Win32::UI::WindowsAndMessaging::{
    DestroyIcon, DrawIconEx, GetClassLongPtrW, LoadIconW, SendMessageTimeoutW, DI_NORMAL,
    GCLP_HICON, GCLP_HICONSM, HICON, ICON_BIG, ICON_SMALL, ICON_SMALL2, IDI_APPLICATION,
    SMTO_ABORTIFHUNG, WM_GETICON,
};

use crate::dpi::hwnd_from_id;
use crate::window::{
    enumerate_visible_top_level_windows, get_window_class_name, get_window_process_info,
    get_window_title, is_valid_window,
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
    let all_alpha_zero = normalized.chunks_exact(4).all(|px| px[3] == 0);

    if all_alpha_zero {
        for px in normalized.chunks_exact_mut(4) {
            if px[0] != 0 || px[1] != 0 || px[2] != 0 {
                px[3] = 255;
            }
        }
    }

    normalized
}

fn convert_straight_bgra_to_rgba(straight_bgra: &[u8]) -> Vec<u8> {
    let mut rgba = vec![0u8; straight_bgra.len()];
    for (src, dst) in straight_bgra.chunks_exact(4).zip(rgba.chunks_exact_mut(4)) {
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
        .chunks_exact(4)
        .zip(premul.chunks_exact_mut(4))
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
        });
    }

    apps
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
}
