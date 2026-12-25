
use lumapane_core::{HwndId, RectI32};
use lumapane_win32::{
    hwnd_from_id, scale_dip_to_px_f32, Win32Error,
    Win32Result,
};
use windows::Win32::Graphics::Direct2D::Common::{D2D1_COLOR_F, D2D_POINT_2F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DCRenderTarget, ID2D1SolidColorBrush, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
    D2D1_DASH_STYLE_DASH, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE, D2D1_ROUNDED_RECT,
    D2D1_STROKE_STYLE_PROPERTIES,
};
use windows::Win32::Graphics::DirectWrite::{
    IDWriteTextFormat, DWRITE_MEASURING_MODE_NATURAL,
};
use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindow, GetWindowLongPtrW,
    GWL_EXSTYLE, GW_HWNDPREV, WS_EX_TOPMOST,
};

use crate::d2d::{d2d_color_rgba, PixelSize};


use super::types::*;

pub(super) fn create_solid_brush(
    rt: &ID2D1DCRenderTarget,
    color: D2D1_COLOR_F,
) -> Win32Result<ID2D1SolidColorBrush> {
    unsafe { rt.CreateSolidColorBrush(&color, None) }.map_err(|source| Win32Error::WinApi {
        context: "ID2D1RenderTarget::CreateSolidColorBrush(crop)",
        source,
    })
}

pub(super) fn draw_centered_text(
    rt: &ID2D1DCRenderTarget,
    text: &str,
    format: &IDWriteTextFormat,
    rect: D2D_RECT_F,
    brush: &ID2D1SolidColorBrush,
) {
    let wide: Vec<u16> = text.encode_utf16().collect();
    if wide.is_empty() {
        return;
    }
    unsafe {
        rt.DrawText(
            &wide,
            format,
            &rect,
            brush,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
            DWRITE_MEASURING_MODE_NATURAL,
        );
    }
}

pub(super) fn is_crop_overlay_above_target(overlay_hwnd: HwndId, target_hwnd: HwndId) -> bool {
    let target_raw = hwnd_from_id(target_hwnd);
    let overlay_raw = hwnd_from_id(overlay_hwnd);
    if target_raw.0.is_null() || overlay_raw.0.is_null() {
        return true;
    }
    let target_ex = unsafe { GetWindowLongPtrW(target_raw, GWL_EXSTYLE) } as u32;
    if (target_ex & WS_EX_TOPMOST.0) == 0 {
        return true;
    }
    let mut cur = target_raw;
    for _ in 0..64 {
        cur = match unsafe { GetWindow(cur, GW_HWNDPREV) } {
            Ok(prev) if !prev.0.is_null() => prev,
            _ => return false,
        };
        if cur == overlay_raw {
            return true;
        }
    }
    false
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_crop_overlay_frame(
    rt: &ID2D1DCRenderTarget,
    text_fmt: &IDWriteTextFormat,
    surface_sz: PixelSize,
    origin: (i32, i32),
    dpi: u32,
    phase: CropInteractionPhase,
    selection_screen: Option<RectI32>,
    action_bar: Option<ActionBarLayout>,
    hovered_handle: Option<CropHandle>,
    hovered_button: Option<CropActionButton>,
    pressed_button: Option<CropActionButton>,
) -> Win32Result<()> {
    unsafe {
        rt.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
    }

    let surf_w = surface_sz.width as f32;
    let surf_h = surface_sz.height as f32;

    // 55% dark dim mask around the selection cutout; non-zero low-alpha tint inside cutout
    // preserves Win32 UpdateLayeredWindow hit-testing while keeping underlying content clear.
    let dim_brush = create_solid_brush(rt, d2d_color_rgba(9, 13, 22, 0.55))?;
    let cutout_alpha = if phase == CropInteractionPhase::HoverSnap {
        0.06
    } else {
        0.02
    };
    let cutout_brush = create_solid_brush(rt, d2d_color_rgba(56, 189, 248, cutout_alpha))?;

    if let Some(sel) = selection_screen {
        let cl = ((sel.left - origin.0) as f32).clamp(0.0, surf_w);
        let ct = ((sel.top - origin.1) as f32).clamp(0.0, surf_h);
        let cr = ((sel.right - origin.0) as f32).clamp(cl, surf_w);
        let cb = ((sel.bottom - origin.1) as f32).clamp(ct, surf_h);

        unsafe {
            if ct > 0.0 {
                let top_band = D2D_RECT_F {
                    left: 0.0,
                    top: 0.0,
                    right: surf_w,
                    bottom: ct,
                };
                rt.FillRectangle(&top_band, &dim_brush);
            }
            if cb < surf_h {
                let bottom_band = D2D_RECT_F {
                    left: 0.0,
                    top: cb,
                    right: surf_w,
                    bottom: surf_h,
                };
                rt.FillRectangle(&bottom_band, &dim_brush);
            }
            if cl > 0.0 && cb > ct {
                let left_band = D2D_RECT_F {
                    left: 0.0,
                    top: ct,
                    right: cl,
                    bottom: cb,
                };
                rt.FillRectangle(&left_band, &dim_brush);
            }
            if cr < surf_w && cb > ct {
                let right_band = D2D_RECT_F {
                    left: cr,
                    top: ct,
                    right: surf_w,
                    bottom: cb,
                };
                rt.FillRectangle(&right_band, &dim_brush);
            }
            if cr > cl && cb > ct {
                let cutout_rc = D2D_RECT_F {
                    left: cl,
                    top: ct,
                    right: cr,
                    bottom: cb,
                };
                rt.FillRectangle(&cutout_rc, &cutout_brush);
            }
        }

        let stroke_w = scale_dip_to_px_f32(2.0, dpi).max(1.5);
        let half_s = stroke_w * 0.5;
        let frame_rc = D2D_RECT_F {
            left: (cl + half_s).min(surf_w),
            top: (ct + half_s).min(surf_h),
            right: (cr - half_s).max(cl + half_s),
            bottom: (cb - half_s).max(ct + half_s),
        };

        if phase == CropInteractionPhase::HoverSnap {
            let snap_brush = create_solid_brush(rt, d2d_color_rgba(56, 189, 248, 0.96))?;
            let dash_props = D2D1_STROKE_STYLE_PROPERTIES {
                dashStyle: D2D1_DASH_STYLE_DASH,
                ..Default::default()
            };
            let dash_style_opt = unsafe { rt.GetFactory() }
                .ok()
                .and_then(|factory| unsafe { factory.CreateStrokeStyle(&dash_props, None) }.ok());
            if let Some(ref dash_style) = dash_style_opt {
                unsafe {
                    rt.DrawRectangle(&frame_rc, &snap_brush, stroke_w, dash_style);
                }
            } else {
                unsafe {
                    rt.DrawRectangle(&frame_rc, &snap_brush, stroke_w, None);
                }
            }
        } else {
            let border_brush = create_solid_brush(rt, d2d_color_rgba(59, 130, 246, 0.98))?;
            let inner_brush = create_solid_brush(rt, d2d_color_rgba(255, 255, 255, 0.45))?;
            unsafe {
                rt.DrawRectangle(&frame_rc, &border_brush, stroke_w, None);
                let inner_rc = D2D_RECT_F {
                    left: (frame_rc.left + 1.0).min(frame_rc.right),
                    top: (frame_rc.top + 1.0).min(frame_rc.bottom),
                    right: (frame_rc.right - 1.0).max(frame_rc.left),
                    bottom: (frame_rc.bottom - 1.0).max(frame_rc.top),
                };
                rt.DrawRectangle(&inner_rc, &inner_brush, 1.0, None);
            }
        }

        // Dimension badge ("W × H") near top-left of selection.
        let badge_w = scale_dip_to_px_f32(88.0, dpi);
        let badge_h = scale_dip_to_px_f32(22.0, dpi);
        let badge_gap = scale_dip_to_px_f32(6.0, dpi);
        let badge_left = cl.clamp(4.0, (surf_w - badge_w - 4.0).max(4.0));
        let badge_top = if ct >= badge_h + badge_gap + 4.0 {
            ct - badge_h - badge_gap
        } else {
            (ct + badge_gap).min((surf_h - badge_h - 4.0).max(0.0))
        };
        let badge_rc = D2D_RECT_F {
            left: badge_left,
            top: badge_top,
            right: badge_left + badge_w,
            bottom: badge_top + badge_h,
        };
        let badge_bg = create_solid_brush(rt, d2d_color_rgba(15, 23, 42, 0.88))?;
        let badge_border = create_solid_brush(rt, d2d_color_rgba(148, 163, 184, 0.32))?;
        let white_brush = create_solid_brush(rt, d2d_color_rgba(248, 250, 252, 0.98))?;
        let badge_rr = D2D1_ROUNDED_RECT {
            rect: badge_rc,
            radiusX: scale_dip_to_px_f32(5.0, dpi),
            radiusY: scale_dip_to_px_f32(5.0, dpi),
        };
        unsafe {
            rt.FillRoundedRectangle(&badge_rr, &badge_bg);
            rt.DrawRoundedRectangle(&badge_rr, &badge_border, 1.0, None);
        }
        let dim_label = format!("{} × {}", sel.width(), sel.height());
        draw_centered_text(rt, &dim_label, text_fmt, badge_rc, &white_brush);

        // 8 crisp resize handles in FineTune phase.
        if phase == CropInteractionPhase::FineTune {
            let handle_fill = create_solid_brush(rt, d2d_color_rgba(255, 255, 255, 0.98))?;
            let handle_hover_fill = create_solid_brush(rt, d2d_color_rgba(56, 189, 248, 1.0))?;
            let handle_stroke = create_solid_brush(rt, d2d_color_rgba(37, 99, 235, 1.0))?;
            let base_r = scale_dip_to_px_f32(4.5, dpi).max(3.5);
            let hover_r = scale_dip_to_px_f32(5.8, dpi).max(4.5);
            let handle_sw = scale_dip_to_px_f32(1.8, dpi).max(1.2);

            for handle in CropHandle::ALL {
                let (hx_s, hy_s) = handle.center_on_rect(sel);
                let hx = ((hx_s - origin.0) as f32).clamp(base_r, (surf_w - base_r).max(base_r));
                let hy = ((hy_s - origin.1) as f32).clamp(base_r, (surf_h - base_r).max(base_r));
                let is_hovered = hovered_handle == Some(handle);
                let radius = if is_hovered { hover_r } else { base_r };
                let ellipse = D2D1_ELLIPSE {
                    point: D2D_POINT_2F { x: hx, y: hy },
                    radiusX: radius,
                    radiusY: radius,
                };
                let fill = if is_hovered {
                    &handle_hover_fill
                } else {
                    &handle_fill
                };
                unsafe {
                    rt.FillEllipse(&ellipse, fill);
                    rt.DrawEllipse(&ellipse, &handle_stroke, handle_sw, None);
                }
            }
        }
    } else {
        let full_rc = D2D_RECT_F {
            left: 0.0,
            top: 0.0,
            right: surf_w,
            bottom: surf_h,
        };
        unsafe {
            rt.FillRectangle(&full_rc, &dim_brush);
        }
    }

    // Floating action pill in FineTune phase.
    if phase == CropInteractionPhase::FineTune {
        if let Some(layout) = action_bar {
            let pill_rc = D2D_RECT_F {
                left: (layout.pill_screen_rect.left - origin.0) as f32,
                top: (layout.pill_screen_rect.top - origin.1) as f32,
                right: (layout.pill_screen_rect.right - origin.0) as f32,
                bottom: (layout.pill_screen_rect.bottom - origin.1) as f32,
            };
            let pill_rr = D2D1_ROUNDED_RECT {
                rect: pill_rc,
                radiusX: scale_dip_to_px_f32(9.0, dpi),
                radiusY: scale_dip_to_px_f32(9.0, dpi),
            };
            let pill_bg = create_solid_brush(rt, d2d_color_rgba(15, 23, 42, 0.94))?;
            let pill_border = create_solid_brush(rt, d2d_color_rgba(148, 163, 184, 0.30))?;
            unsafe {
                rt.FillRoundedRectangle(&pill_rr, &pill_bg);
                rt.DrawRoundedRectangle(&pill_rr, &pill_border, 1.0, None);
            }

            let text_brush = create_solid_brush(rt, d2d_color_rgba(248, 250, 252, 0.98))?;
            let btn_radius = scale_dip_to_px_f32(6.0, dpi);

            for btn in CropActionButton::ALL {
                let b_scr = layout.button_screen_rects[btn.index()];
                let b_rc = D2D_RECT_F {
                    left: (b_scr.left - origin.0) as f32,
                    top: (b_scr.top - origin.1) as f32,
                    right: (b_scr.right - origin.0) as f32,
                    bottom: (b_scr.bottom - origin.1) as f32,
                };
                let is_hovered = hovered_button == Some(btn);
                let is_pressed = pressed_button == Some(btn);

                let bg_color = match btn {
                    CropActionButton::Confirm => {
                        if is_pressed {
                            d2d_color_rgba(29, 78, 216, 1.0)
                        } else if is_hovered {
                            d2d_color_rgba(59, 130, 246, 1.0)
                        } else {
                            d2d_color_rgba(37, 99, 235, 0.96)
                        }
                    }
                    CropActionButton::ResetFull => {
                        if is_pressed {
                            d2d_color_rgba(71, 85, 105, 0.98)
                        } else if is_hovered {
                            d2d_color_rgba(51, 65, 85, 0.95)
                        } else {
                            d2d_color_rgba(30, 41, 59, 0.90)
                        }
                    }
                    CropActionButton::Cancel => {
                        if is_pressed {
                            d2d_color_rgba(153, 27, 27, 0.96)
                        } else if is_hovered {
                            d2d_color_rgba(185, 28, 28, 0.90)
                        } else {
                            d2d_color_rgba(30, 41, 59, 0.90)
                        }
                    }
                };
                let btn_brush = create_solid_brush(rt, bg_color)?;
                let btn_rr = D2D1_ROUNDED_RECT {
                    rect: b_rc,
                    radiusX: btn_radius,
                    radiusY: btn_radius,
                };
                unsafe {
                    rt.FillRoundedRectangle(&btn_rr, &btn_brush);
                }
                draw_centered_text(rt, btn.label(), text_fmt, b_rc, &text_brush);
            }
        }
    }

    Ok(())
}

pub(super) fn is_vk_down(vk: i32) -> bool {
    let state = unsafe { GetAsyncKeyState(vk) } as u16;
    (state & 0x8000) != 0
}
