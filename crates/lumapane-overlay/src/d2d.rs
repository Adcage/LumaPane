//! Single-threaded Direct2D + DirectWrite context and 32-bit premultiplied BGRA DIB surface.
//!
//! Renders exact 1:1 physical-pixel vector overlays (`dpiX = 96.0`, `dpiY = 96.0`) onto a
//! reusable top-down memory DIB section suitable for `UpdateLayeredWindow`.

use std::ffi::c_void;
use std::mem::size_of;
use std::ptr;
use std::slice;

use lumapane_core::{parse_hex_rgb, CoreError};
use lumapane_win32::{Win32Error, Win32Result};
use tracing::{debug, trace, warn};
use windows::core::{w, Error as WinError, PCWSTR};
use windows::Win32::Foundation::{D2DERR_RECREATE_TARGET, RECT};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1DCRenderTarget, ID2D1Factory1, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    D2D1_FEATURE_LEVEL_DEFAULT, D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_DEFAULT,
    D2D1_RENDER_TARGET_USAGE_NONE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_BOLD,
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER,
    DWRITE_WORD_WRAPPING_NO_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GdiFlush, SelectObject,
    BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ,
};

const MODULE_NAME: &str = "overlay::d2d";

/// Upper safety bound (16384 px per axis) preventing overflow or runaway GDI DIB allocations.
pub const MAX_DIB_DIMENSION_PX: u32 = 16_384;

const BYTES_PER_PIXEL: usize = 4;
const DEFAULT_FALLBACK_FONT: &str = "Segoe UI";

/// Converts 8-bit straight RGB channels and an alpha multiplier (`0.0..=1.0`) into [`D2D1_COLOR_F`].
///
/// Non-finite (`NaN`) alpha values resolve to `0.0`, and out-of-range values are clamped to `0.0..=1.0`.
#[must_use]
pub fn d2d_color_rgba(r: u8, g: u8, b: u8, alpha: f32) -> D2D1_COLOR_F {
    let clamped_alpha = if alpha.is_nan() {
        0.0
    } else {
        alpha.clamp(0.0, 1.0)
    };

    D2D1_COLOR_F {
        r: f32::from(r) / 255.0,
        g: f32::from(g) / 255.0,
        b: f32::from(b) / 255.0,
        a: clamped_alpha,
    }
}

/// Parses a `#RRGGBB` hexadecimal color string via [`lumapane_core::parse_hex_rgb`] and pairs it with `alpha`.
pub fn d2d_color_from_hex(hex: &str, alpha: f32) -> Win32Result<D2D1_COLOR_F> {
    let (r, g, b) = parse_hex_rgb(hex)?;
    Ok(d2d_color_rgba(r, g, b, alpha))
}

/// Physical pixel dimensions (`1..=16384` per axis) of a native Direct2D / DIB surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PixelSize {
    /// Surface width in physical pixels.
    pub width: u32,
    /// Surface height in physical pixels.
    pub height: u32,
}

impl PixelSize {
    /// Constructs a [`PixelSize`] clamped into `1..=MAX_DIB_DIMENSION_PX` on both axes.
    #[must_use]
    pub fn new_clamped(width: u32, height: u32) -> Self {
        Self {
            width: width.clamp(1, MAX_DIB_DIMENSION_PX),
            height: height.clamp(1, MAX_DIB_DIMENSION_PX),
        }
    }

    /// Validates that `width` and `height` fall within `1..=MAX_DIB_DIMENSION_PX` and do not overflow buffer size.
    pub fn validate(self) -> Win32Result<Self> {
        if self.width == 0
            || self.height == 0
            || self.width > MAX_DIB_DIMENSION_PX
            || self.height > MAX_DIB_DIMENSION_PX
        {
            return Err(CoreError::Validation {
                field: "overlay.pixelSize",
                message: format!(
                    "浮层像素尺寸 {}x{} 超出安全范围（需在 1..={} 之间）",
                    self.width, self.height, MAX_DIB_DIMENSION_PX
                ),
            }
            .into());
        }

        let _ = self.checked_byte_len()?;
        Ok(self)
    }

    fn checked_byte_len(self) -> Win32Result<usize> {
        (self.width as usize)
            .checked_mul(self.height as usize)
            .and_then(|px| px.checked_mul(BYTES_PER_PIXEL))
            .ok_or_else(|| {
                CoreError::Validation {
                    field: "overlay.pixelSize",
                    message: format!("浮层缓冲区字节长度溢出（{}x{}）", self.width, self.height),
                }
                .into()
            })
    }
}

/// RAII 32-bit top-down premultiplied BGRA DIB section paired with an owned memory `HDC`.
///
/// Guarantees strict Win32 GDI teardown ordering on resize and `Drop`:
/// restores the original stock `HGDIOBJ` into `mem_dc` **before** calling `DeleteObject(bitmap)`
/// and `DeleteDC(mem_dc)`.
pub struct PremultipliedDibSurface {
    mem_dc: HDC,
    bitmap: HBITMAP,
    prev_obj: HGDIOBJ,
    bits: *mut u8,
    byte_len: usize,
    size: PixelSize,
}

impl PremultipliedDibSurface {
    /// Allocates a new top-down 32-bpp BGRA DIB section and selects it into a fresh memory `HDC`.
    pub fn new(size: PixelSize) -> Win32Result<Self> {
        let valid_size = size.validate()?;
        let byte_len = valid_size.checked_byte_len()?;

        let mem_dc = unsafe { CreateCompatibleDC(HDC::default()) };
        if mem_dc.is_invalid() || mem_dc.0.is_null() {
            return Err(Win32Error::WinApi {
                context: "CreateCompatibleDC",
                source: WinError::from_win32(),
            });
        }

        let (bitmap, bits) = match allocate_top_down_dib(mem_dc, valid_size) {
            Ok(pair) => pair,
            Err(err) => {
                unsafe {
                    let _ = DeleteDC(mem_dc);
                }
                return Err(err);
            }
        };

        let prev_obj = unsafe { SelectObject(mem_dc, HGDIOBJ(bitmap.0)) };
        if prev_obj.is_invalid() || prev_obj.0.is_null() {
            let source = WinError::from_win32();
            unsafe {
                let _ = DeleteObject(HGDIOBJ(bitmap.0));
                let _ = DeleteDC(mem_dc);
            }
            return Err(Win32Error::WinApi {
                context: "SelectObject(DIB)",
                source,
            });
        }

        let mut surface = Self {
            mem_dc,
            bitmap,
            prev_obj,
            bits,
            byte_len,
            size: valid_size,
        };
        surface.clear_zero();
        Ok(surface)
    }

    /// Reuses the existing DIB allocation when `size` matches (clearing all bytes to `0`),
    /// or reallocates the `HBITMAP` safely without leaking GDI handles when `size` changes.
    pub fn ensure_size(&mut self, size: PixelSize) -> Win32Result<()> {
        let valid_size = size.validate()?;
        if self.size == valid_size {
            self.clear_zero();
            return Ok(());
        }

        let next_byte_len = valid_size.checked_byte_len()?;
        let (new_bitmap, new_bits) = allocate_top_down_dib(self.mem_dc, valid_size)?;

        // Restore original GDI stock object before deleting the old DIB bitmap.
        unsafe {
            let _ = SelectObject(self.mem_dc, self.prev_obj);
        }

        let next_prev = unsafe { SelectObject(self.mem_dc, HGDIOBJ(new_bitmap.0)) };
        if next_prev.is_invalid() || next_prev.0.is_null() {
            let source = WinError::from_win32();
            // Re-select old bitmap so self remains valid on failure, and free new_bitmap.
            unsafe {
                let restored = SelectObject(self.mem_dc, HGDIOBJ(self.bitmap.0));
                if !restored.is_invalid() && !restored.0.is_null() {
                    self.prev_obj = restored;
                }
                let _ = DeleteObject(HGDIOBJ(new_bitmap.0));
            }
            return Err(Win32Error::WinApi {
                context: "SelectObject(ensure_size)",
                source,
            });
        }

        let old_bitmap = self.bitmap;
        self.bitmap = new_bitmap;
        self.prev_obj = next_prev;
        self.bits = new_bits;
        self.byte_len = next_byte_len;
        self.size = valid_size;

        unsafe {
            let _ = DeleteObject(HGDIOBJ(old_bitmap.0));
        }

        self.clear_zero();
        trace!(
            module = MODULE_NAME,
            action = "resize_dib_surface",
            width = valid_size.width,
            height = valid_size.height,
            "Reallocated premultiplied BGRA DIB surface"
        );
        Ok(())
    }

    /// Zeros every byte in the premultiplied BGRA buffer (transparent `[0, 0, 0, 0]`).
    pub fn clear_zero(&mut self) {
        self.as_bytes_mut().fill(0);
    }

    /// Returns the memory `HDC` holding the currently selected DIB section.
    #[must_use]
    pub fn hdc(&self) -> HDC {
        self.mem_dc
    }

    /// Returns the underlying `HBITMAP` handle of the DIB section.
    #[must_use]
    pub fn hbitmap(&self) -> HBITMAP {
        self.bitmap
    }

    /// Returns the physical pixel dimensions of this DIB surface.
    #[must_use]
    pub fn size(&self) -> PixelSize {
        self.size
    }

    /// Returns the row stride in bytes (`width * 4`).
    #[must_use]
    pub fn stride_bytes(&self) -> usize {
        (self.size.width as usize) * BYTES_PER_PIXEL
    }

    /// Returns a read-only view of the raw top-down premultiplied BGRA pixel bytes.
    #[must_use]
    pub fn as_bytes(&self) -> &[u8] {
        // SAFETY: `self.bits` points to a valid `CreateDIBSection` allocation of `self.byte_len`
        // bytes owned exclusively by `self` until resize or `Drop`.
        unsafe { slice::from_raw_parts(self.bits, self.byte_len) }
    }

    /// Returns a mutable view of the raw top-down premultiplied BGRA pixel bytes.
    pub fn as_bytes_mut(&mut self) -> &mut [u8] {
        // SAFETY: `&mut self` guarantees unique access to the `self.byte_len` DIB section buffer.
        unsafe { slice::from_raw_parts_mut(self.bits, self.byte_len) }
    }

    /// Reads a single `[B, G, R, A]` premultiplied pixel at `(x, y)` in top-down coordinates,
    /// returning `None` if `(x, y)` lies outside `self.size()`.
    #[must_use]
    pub fn pixel_bgra(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        if x >= self.size.width || y >= self.size.height {
            return None;
        }
        let offset = ((y as usize) * (self.size.width as usize) + (x as usize)) * BYTES_PER_PIXEL;
        let bytes = self.as_bytes();
        let chunk = bytes.get(offset..offset + BYTES_PER_PIXEL)?;
        Some([chunk[0], chunk[1], chunk[2], chunk[3]])
    }
}

impl Drop for PremultipliedDibSurface {
    fn drop(&mut self) {
        unsafe {
            if !self.mem_dc.is_invalid() && !self.mem_dc.0.is_null() {
                if !self.prev_obj.is_invalid() && !self.prev_obj.0.is_null() {
                    let _ = SelectObject(self.mem_dc, self.prev_obj);
                }
                if !self.bitmap.is_invalid() && !self.bitmap.0.is_null() {
                    let _ = DeleteObject(HGDIOBJ(self.bitmap.0));
                }
                let _ = DeleteDC(self.mem_dc);
            }
        }
    }
}

/// Single-threaded Direct2D + DirectWrite rendering engine bound on-demand to [`PremultipliedDibSurface`].
///
/// Configured at fixed `96.0 x 96.0` render-target DPI so all Direct2D drawing coordinates map
/// 1:1 to physical screen pixels across mixed-DPI PerMonitorV2 displays.
pub struct D2dContext {
    d2d_factory: ID2D1Factory1,
    dwrite_factory: IDWriteFactory,
    dc_target: ID2D1DCRenderTarget,
}

impl D2dContext {
    /// Initializes single-threaded Direct2D, shared DirectWrite, and a premultiplied BGRA `ID2D1DCRenderTarget`.
    pub fn new() -> Win32Result<Self> {
        let d2d_factory =
            unsafe { D2D1CreateFactory::<ID2D1Factory1>(D2D1_FACTORY_TYPE_SINGLE_THREADED, None) }
                .map_err(|source| Win32Error::WinApi {
                    context: "D2D1CreateFactory",
                    source,
                })?;

        let dwrite_factory =
            unsafe { DWriteCreateFactory::<IDWriteFactory>(DWRITE_FACTORY_TYPE_SHARED) }.map_err(
                |source| Win32Error::WinApi {
                    context: "DWriteCreateFactory",
                    source,
                },
            )?;

        let dc_target = Self::create_dc_render_target(&d2d_factory)?;

        debug!(
            module = MODULE_NAME,
            action = "init_d2d_context",
            "Initialized single-threaded Direct2D + DirectWrite DC render target"
        );

        Ok(Self {
            d2d_factory,
            dwrite_factory,
            dc_target,
        })
    }

    /// Returns a reference to the underlying `ID2D1Factory1`.
    #[must_use]
    pub fn d2d_factory(&self) -> &ID2D1Factory1 {
        &self.d2d_factory
    }

    /// Returns a reference to the shared `IDWriteFactory`.
    #[must_use]
    pub fn dwrite_factory(&self) -> &IDWriteFactory {
        &self.dwrite_factory
    }

    /// Returns a reference to the active `ID2D1DCRenderTarget`.
    #[must_use]
    pub fn dc_target(&self) -> &ID2D1DCRenderTarget {
        &self.dc_target
    }

    /// Creates a single-line DirectWrite text format with word wrapping disabled (`DWRITE_WORD_WRAPPING_NO_WRAP`).
    pub fn create_text_format(
        &self,
        font_family: &str,
        font_size_px: f32,
        bold: bool,
    ) -> Win32Result<IDWriteTextFormat> {
        if !font_size_px.is_finite() || font_size_px <= 0.0 {
            return Err(CoreError::Validation {
                field: "overlay.fontSizePx",
                message: format!("字体像素字号无效（{font_size_px}），必须为正数"),
            }
            .into());
        }

        let family_trimmed = font_family.trim();
        let effective_family = if family_trimmed.is_empty() {
            DEFAULT_FALLBACK_FONT
        } else {
            family_trimmed
        };
        let family_wide: Vec<u16> = effective_family
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();

        let weight = if bold {
            DWRITE_FONT_WEIGHT_BOLD
        } else {
            DWRITE_FONT_WEIGHT_NORMAL
        };

        let format = unsafe {
            self.dwrite_factory.CreateTextFormat(
                PCWSTR(family_wide.as_ptr()),
                None,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                font_size_px,
                w!(""),
            )
        }
        .map_err(|source| Win32Error::WinApi {
            context: "IDWriteFactory::CreateTextFormat",
            source,
        })?;

        unsafe { format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP) }.map_err(|source| {
            Win32Error::WinApi {
                context: "IDWriteTextFormat::SetWordWrapping",
                source,
            }
        })?;

        Ok(format)
    }

    /// Creates a single-line DirectWrite text format configured with character-level ellipsis (`…`) trimming.
    pub fn create_single_line_ellipsis_format(
        &self,
        font_family: &str,
        font_size_px: f32,
        bold: bool,
    ) -> Win32Result<IDWriteTextFormat> {
        let format = self.create_text_format(font_family, font_size_px, bold)?;
        let ellipsis_sign = unsafe { self.dwrite_factory.CreateEllipsisTrimmingSign(&format) }
            .map_err(|source| Win32Error::WinApi {
                context: "IDWriteFactory::CreateEllipsisTrimmingSign",
                source,
            })?;

        let trimming = DWRITE_TRIMMING {
            granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
            delimiter: 0,
            delimiterCount: 0,
        };

        unsafe { format.SetTrimming(&trimming, &ellipsis_sign) }.map_err(|source| {
            Win32Error::WinApi {
                context: "IDWriteTextFormat::SetTrimming",
                source,
            }
        })?;

        Ok(format)
    }

    /// Binds `dib.hdc()`, clears the canvas to transparent `[0, 0, 0, 0]`, executes `draw_fn`,
    /// and flushes pixels via `EndDraw`, automatically recreating `dc_target` on `D2DERR_RECREATE_TARGET`.
    pub fn render_to_dib<F>(
        &mut self,
        dib: &mut PremultipliedDibSurface,
        draw_fn: F,
    ) -> Win32Result<()>
    where
        F: FnOnce(&ID2D1DCRenderTarget, &IDWriteFactory, PixelSize) -> Win32Result<()>,
    {
        let size = dib.size();
        let sub_rect = RECT {
            left: 0,
            top: 0,
            right: size.width as i32,
            bottom: size.height as i32,
        };

        self.bind_dc_with_recovery(dib.hdc(), &sub_rect)?;

        unsafe {
            self.dc_target.BeginDraw();
            self.dc_target.Clear(Some(&D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            }));
        }

        if let Err(draw_err) = draw_fn(&self.dc_target, &self.dwrite_factory, size) {
            let end_res = unsafe { self.dc_target.EndDraw(None, None) };
            if let Err(end_err) = end_res {
                if end_err.code() == D2DERR_RECREATE_TARGET {
                    self.try_recreate_target_after_loss();
                }
            }
            return Err(draw_err);
        }

        let end_res = unsafe { self.dc_target.EndDraw(None, None) };
        self.handle_end_draw_result(end_res)?;

        unsafe {
            let _ = GdiFlush();
        }
        Ok(())
    }

    fn bind_dc_with_recovery(&mut self, hdc: HDC, sub_rect: &RECT) -> Win32Result<()> {
        match unsafe { self.dc_target.BindDC(hdc, sub_rect) } {
            Ok(()) => Ok(()),
            Err(err) if err.code() == D2DERR_RECREATE_TARGET => {
                warn!(
                    module = MODULE_NAME,
                    action = "recreate_target_on_bind_dc",
                    "ID2D1DCRenderTarget::BindDC reported D2DERR_RECREATE_TARGET; recreating target"
                );
                self.dc_target = Self::create_dc_render_target(&self.d2d_factory)?;
                unsafe { self.dc_target.BindDC(hdc, sub_rect) }.map_err(|source| {
                    Win32Error::WinApi {
                        context: "ID2D1DCRenderTarget::BindDC",
                        source,
                    }
                })
            }
            Err(source) => Err(Win32Error::WinApi {
                context: "ID2D1DCRenderTarget::BindDC",
                source,
            }),
        }
    }

    fn handle_end_draw_result(&mut self, end_res: windows::core::Result<()>) -> Win32Result<()> {
        match end_res {
            Ok(()) => Ok(()),
            Err(source) if source.code() == D2DERR_RECREATE_TARGET => {
                warn!(
                    module = MODULE_NAME,
                    action = "recreate_target_on_end_draw",
                    "ID2D1DCRenderTarget::EndDraw reported D2DERR_RECREATE_TARGET; recreating target for subsequent frames"
                );
                self.dc_target = Self::create_dc_render_target(&self.d2d_factory)?;
                Err(Win32Error::WinApi {
                    context: "ID2D1DCRenderTarget::EndDraw(D2DERR_RECREATE_TARGET)",
                    source,
                })
            }
            Err(source) => Err(Win32Error::WinApi {
                context: "ID2D1DCRenderTarget::EndDraw",
                source,
            }),
        }
    }

    fn try_recreate_target_after_loss(&mut self) {
        if let Ok(fresh_target) = Self::create_dc_render_target(&self.d2d_factory) {
            self.dc_target = fresh_target;
        }
    }

    fn create_dc_render_target(factory: &ID2D1Factory1) -> Win32Result<ID2D1DCRenderTarget> {
        let props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            usage: D2D1_RENDER_TARGET_USAGE_NONE,
            minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
        };

        unsafe { factory.CreateDCRenderTarget(&props) }.map_err(|source| Win32Error::WinApi {
            context: "ID2D1Factory::CreateDCRenderTarget",
            source,
        })
    }
}

fn allocate_top_down_dib(mem_dc: HDC, size: PixelSize) -> Win32Result<(HBITMAP, *mut u8)> {
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: size.width as i32,
            biHeight: -(size.height as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };

    let mut bits_ptr: *mut c_void = ptr::null_mut();
    let bitmap = unsafe {
        CreateDIBSection(mem_dc, &bmi, DIB_RGB_COLORS, &mut bits_ptr, None, 0).map_err(
            |source| Win32Error::WinApi {
                context: "CreateDIBSection",
                source,
            },
        )?
    };

    if bitmap.is_invalid() || bitmap.0.is_null() || bits_ptr.is_null() {
        let source = WinError::from_win32();
        if !bitmap.is_invalid() && !bitmap.0.is_null() {
            unsafe {
                let _ = DeleteObject(HGDIOBJ(bitmap.0));
            }
        }
        return Err(Win32Error::WinApi {
            context: "CreateDIBSection(null_bits)",
            source,
        });
    }

    Ok((bitmap, bits_ptr.cast::<u8>()))
}

#[cfg(test)]
mod tests {
    use windows::core::Interface;

    use super::*;

    #[test]
    fn end_draw_recreate_target_self_heals_dc_render_target() {
        let mut ctx = D2dContext::new().expect("init D2dContext");
        let old_ptr = ctx.dc_target().as_raw();

        let err = ctx
            .handle_end_draw_result(Err(WinError::from_hresult(D2DERR_RECREATE_TARGET)))
            .expect_err("D2DERR_RECREATE_TARGET should surface error for the lost frame");
        assert!(matches!(err, Win32Error::WinApi { .. }));

        let new_ptr = ctx.dc_target().as_raw();
        assert!(!new_ptr.is_null());
        // Recreated target should remain usable immediately for subsequent frames.
        let mut dib = PremultipliedDibSurface::new(PixelSize {
            width: 32,
            height: 32,
        })
        .expect("dib");
        ctx.render_to_dib(&mut dib, |_rt, _dw, _sz| Ok(()))
            .expect("frame after self-heal should succeed");
        let _ = old_ptr;
    }

    #[test]
    fn create_text_format_rejects_non_positive_font_size() {
        let ctx = D2dContext::new().expect("init D2dContext");
        assert!(ctx.create_text_format("Segoe UI", 0.0, false).is_err());
        assert!(ctx.create_text_format("Segoe UI", -8.0, true).is_err());
        assert!(ctx.create_text_format("Segoe UI", f32::NAN, false).is_err());
    }
}
