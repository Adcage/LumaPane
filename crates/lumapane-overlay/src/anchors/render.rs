use std::ffi::c_void;

use lumapane_core::RectI32;
use lumapane_win32::{
    scale_dip_to_px_f32, Win32Error,
    Win32Result,
};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT, D2D_POINT_2F, D2D_RECT_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DCRenderTarget, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
    D2D1_BITMAP_PROPERTIES, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE, D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_CENTER,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;

use crate::d2d::d2d_color_rgba;


use super::types::*;

pub(super) fn draw_anchor_frame(rt: &ID2D1DCRenderTarget, params: &AnchorDrawParams<'_>) -> Win32Result<()> {
    unsafe {
        rt.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
    }

    let cx = params.layout.orb_center_x;
    let cy = params.layout.orb_center_y;
    let radius = params.layout.orb_radius;

    // 1. Soft ambient drop-shadow ellipse behind the frosted orb.
    let shadow_offset = scale_dip_to_px_f32(1.5, params.dpi);
    let shadow_brush = create_solid_brush(rt, d2d_color_rgba(0, 0, 0, 0.34))?;
    let shadow_ellipse = D2D1_ELLIPSE {
        point: D2D_POINT_2F {
            x: cx,
            y: cy + shadow_offset,
        },
        radiusX: radius + scale_dip_to_px_f32(1.0, params.dpi),
        radiusY: radius + scale_dip_to_px_f32(1.0, params.dpi),
    };
    unsafe {
        rt.FillEllipse(&shadow_ellipse, &shadow_brush);
    }

    // 2. Glowing MRU #1 accent ring (#3B82F6) or subtle hover ring.
    if params.spec.has_mru_ring || params.hovered_ring {
        let glow_alpha = if params.spec.has_mru_ring { 0.32 } else { 0.22 };
        let ring_alpha = if params.spec.has_mru_ring { 0.96 } else { 0.72 };
        let glow_brush = create_solid_brush(rt, d2d_color_rgba(59, 130, 246, glow_alpha))?;
        let ring_brush = create_solid_brush(rt, d2d_color_rgba(59, 130, 246, ring_alpha))?;

        let glow_stroke = scale_dip_to_px_f32(4.0, params.dpi).max(2.0);
        let ring_stroke = scale_dip_to_px_f32(2.0, params.dpi).max(1.5);
        let ring_radius = radius + scale_dip_to_px_f32(2.0, params.dpi);
        let ring_ellipse = D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: cx, y: cy },
            radiusX: ring_radius,
            radiusY: ring_radius,
        };
        unsafe {
            rt.DrawEllipse(&ring_ellipse, &glow_brush, glow_stroke, None);
            rt.DrawEllipse(&ring_ellipse, &ring_brush, ring_stroke, None);
        }
    }

    // 3. Frosted dark-slate glass orb body + subtle specular rim.
    let orb_fill = create_solid_brush(rt, d2d_color_rgba(24, 28, 38, 0.92))?;
    let orb_border = create_solid_brush(rt, d2d_color_rgba(255, 255, 255, 0.20))?;
    let orb_ellipse = D2D1_ELLIPSE {
        point: D2D_POINT_2F { x: cx, y: cy },
        radiusX: radius,
        radiusY: radius,
    };
    unsafe {
        rt.FillEllipse(&orb_ellipse, &orb_fill);
        rt.DrawEllipse(
            &orb_ellipse,
            &orb_border,
            scale_dip_to_px_f32(1.0, params.dpi).max(1.0),
            None,
        );
    }

    // 4. Centered 32x32 premultiplied BGRA application icon (or clean vector fallback glyph).
    let icon_half = (radius * 0.58).max(scale_dip_to_px_f32(9.0, params.dpi));
    let icon_rect = D2D_RECT_F {
        left: (cx - icon_half).round(),
        top: (cy - icon_half).round(),
        right: (cx + icon_half).round(),
        bottom: (cy + icon_half).round(),
    };

    let mut drew_bitmap = false;
    if let Some(pixels) = params.icon_pixels {
        if pixels.len() == ICON_PREMUL_BYTE_LEN {
            let props = D2D1_BITMAP_PROPERTIES {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
            };
            let bitmap_res = unsafe {
                rt.CreateBitmap(
                    D2D_SIZE_U {
                        width: ICON_SIZE_PX,
                        height: ICON_SIZE_PX,
                    },
                    Some(pixels.as_ptr().cast::<c_void>()),
                    ICON_STRIDE_BYTES,
                    &props,
                )
            };
            if let Ok(bitmap) = bitmap_res {
                unsafe {
                    rt.DrawBitmap(
                        &bitmap,
                        Some(&raw const icon_rect),
                        1.0,
                        D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                        None,
                    );
                }
                drew_bitmap = true;
            }
        }
    }

    if !drew_bitmap {
        let glyph_brush = create_solid_brush(rt, d2d_color_rgba(226, 232, 240, 0.92))?;
        let accent_brush = create_solid_brush(rt, d2d_color_rgba(96, 165, 250, 0.95))?;
        let corner = scale_dip_to_px_f32(3.0, params.dpi).max(2.0);
        let frame_rr = D2D1_ROUNDED_RECT {
            rect: icon_rect,
            radiusX: corner,
            radiusY: corner,
        };
        let header_rect = D2D_RECT_F {
            left: icon_rect.left + 2.0,
            top: icon_rect.top + 2.0,
            right: icon_rect.right - 2.0,
            bottom: (icon_rect.top + (icon_rect.bottom - icon_rect.top) * 0.34)
                .min(icon_rect.bottom),
        };
        unsafe {
            rt.DrawRoundedRectangle(&frame_rr, &glyph_brush, 1.5, None);
            rt.FillRectangle(&header_rect, &accent_brush);
        }
    }

    // 5. Optional Picture-in-Picture top-right corner badge ("PiP").
    if params.spec.has_pip_badge {
        let badge_w = scale_dip_to_px_f32(22.0, params.dpi).max(18.0);
        let badge_h = scale_dip_to_px_f32(13.0, params.dpi).max(11.0);
        let orb_right = params.layout.orb_client_rect.right as f32;
        let orb_top = params.layout.orb_client_rect.top as f32;
        let badge_rect = D2D_RECT_F {
            left: (orb_right - badge_w).max(0.0),
            top: orb_top + 1.0,
            right: orb_right,
            bottom: orb_top + 1.0 + badge_h,
        };
        let badge_rr = D2D1_ROUNDED_RECT {
            rect: badge_rect,
            radiusX: badge_h * 0.5,
            radiusY: badge_h * 0.5,
        };
        let badge_fill = create_solid_brush(rt, d2d_color_rgba(37, 99, 235, 0.96))?;
        let badge_rim = create_solid_brush(rt, d2d_color_rgba(255, 255, 255, 0.85))?;
        let badge_text = create_solid_brush(rt, d2d_color_rgba(255, 255, 255, 1.0))?;
        unsafe {
            rt.FillRoundedRectangle(&badge_rr, &badge_fill);
            rt.DrawRoundedRectangle(&badge_rr, &badge_rim, 1.0, None);
        }

        if let Some(fmt) = params.badge_format {
            let _ = unsafe { fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER) };
            let _ = unsafe { fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER) };
            let pip_wide: Vec<u16> = "PiP".encode_utf16().collect();
            unsafe {
                rt.DrawText(
                    &pip_wide,
                    fmt,
                    &badge_rect,
                    &badge_text,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        }
    }

    // 6. Optional multi-window DirectWrite single-line ellipsis title pill beneath the orb.
    if let Some(pill_rect_i32) = params.layout.title_pill_rect {
        let pill_rect = rect_i32_to_d2d(pill_rect_i32);
        let pill_radius = ((pill_rect.bottom - pill_rect.top) * 0.5).max(4.0);
        let pill_rr = D2D1_ROUNDED_RECT {
            rect: pill_rect,
            radiusX: pill_radius,
            radiusY: pill_radius,
        };
        let pill_fill = create_solid_brush(rt, d2d_color_rgba(20, 24, 34, 0.92))?;
        let pill_border = create_solid_brush(rt, d2d_color_rgba(255, 255, 255, 0.16))?;
        let text_brush = create_solid_brush(rt, d2d_color_rgba(241, 245, 249, 0.96))?;
        unsafe {
            rt.FillRoundedRectangle(&pill_rr, &pill_fill);
            rt.DrawRoundedRectangle(&pill_rr, &pill_border, 1.0, None);
        }

        if let Some(fmt) = params.title_format {
            let _ = unsafe { fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER) };
            let _ = unsafe { fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER) };
            let h_pad = scale_dip_to_px_f32(6.0, params.dpi).max(4.0);
            let text_rect = D2D_RECT_F {
                left: (pill_rect.left + h_pad).min(pill_rect.right),
                top: pill_rect.top,
                right: (pill_rect.right - h_pad).max(pill_rect.left),
                bottom: pill_rect.bottom,
            };
            let title_wide: Vec<u16> = params.title_text.encode_utf16().collect();
            unsafe {
                rt.DrawText(
                    &title_wide,
                    fmt,
                    &text_rect,
                    &text_brush,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        }
    }

    // 7. Optional inline 3-row quick-action context menu ("唤出 / 最小化 / 关闭").
    if let (Some(card_i32), Some(items_i32)) =
        (params.layout.menu_card_rect, params.layout.menu_item_rects)
    {
        let card_rect = rect_i32_to_d2d(card_i32);
        let card_corner = scale_dip_to_px_f32(7.0, params.dpi).max(4.0);
        let card_rr = D2D1_ROUNDED_RECT {
            rect: card_rect,
            radiusX: card_corner,
            radiusY: card_corner,
        };
        let card_fill = create_solid_brush(rt, d2d_color_rgba(18, 22, 32, 0.96))?;
        let card_border = create_solid_brush(rt, d2d_color_rgba(255, 255, 255, 0.18))?;
        unsafe {
            rt.FillRoundedRectangle(&card_rr, &card_fill);
            rt.DrawRoundedRectangle(&card_rr, &card_border, 1.0, None);
        }

        if let Some(fmt) = params.menu_format {
            let _ = unsafe { fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER) };
            let _ = unsafe { fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER) };

            let normal_text = create_solid_brush(rt, d2d_color_rgba(241, 245, 249, 0.95))?;
            let close_text = create_solid_brush(rt, d2d_color_rgba(252, 165, 165, 0.98))?;
            let hover_fill = create_solid_brush(rt, d2d_color_rgba(59, 130, 246, 0.28))?;
            let close_hover_fill = create_solid_brush(rt, d2d_color_rgba(239, 68, 68, 0.28))?;
            let row_corner = scale_dip_to_px_f32(4.0, params.dpi).max(3.0);

            for option in AnchorMenuOption::ALL {
                let idx = option.index();
                let row_rect = rect_i32_to_d2d(items_i32[idx]);
                if params.hovered_menu_idx == Some(idx) {
                    let row_rr = D2D1_ROUNDED_RECT {
                        rect: row_rect,
                        radiusX: row_corner,
                        radiusY: row_corner,
                    };
                    let fill_brush = if option == AnchorMenuOption::Close {
                        &close_hover_fill
                    } else {
                        &hover_fill
                    };
                    unsafe {
                        rt.FillRoundedRectangle(&row_rr, fill_brush);
                    }
                }

                let label_wide: Vec<u16> = option.label().encode_utf16().collect();
                let fg_brush = if option == AnchorMenuOption::Close {
                    &close_text
                } else {
                    &normal_text
                };
                unsafe {
                    rt.DrawText(
                        &label_wide,
                        fmt,
                        &row_rect,
                        fg_brush,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
            }
        }
    }

    Ok(())
}

pub(super) fn create_solid_brush(
    rt: &ID2D1DCRenderTarget,
    color: windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F,
) -> Win32Result<windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush> {
    unsafe { rt.CreateSolidColorBrush(&color, None) }.map_err(|source| Win32Error::WinApi {
        context: "ID2D1RenderTarget::CreateSolidColorBrush",
        source,
    })
}

pub(super) const fn rect_i32_to_d2d(rect: RectI32) -> D2D_RECT_F {
    D2D_RECT_F {
        left: rect.left as f32,
        top: rect.top as f32,
        right: rect.right as f32,
        bottom: rect.bottom as f32,
    }
}

