use lumapane_core::{
    RectI32, ToolbarButtonId, ToolbarTheme,
};
use lumapane_win32::{
    scale_dip_to_px_f32, Win32Error, Win32Result,
};
use windows::Win32::Graphics::Direct2D::Common::{D2D1_COLOR_F, D2D_POINT_2F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DCRenderTarget, ID2D1SolidColorBrush, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE, D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL;

use crate::d2d::{d2d_color_rgba, PixelSize};

use super::types::*;

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_collapsed_chevron_cue(
    rt: &ID2D1DCRenderTarget,
    canvas_size: PixelSize,
    dpi: u32,
    theme: ResolvedToolbarTheme,
    appearance: CueAppearance,
    interactive: bool,
    hovered: bool,
    pressed: bool,
) -> Win32Result<()> {
    let palette = ToolbarPalette::for_resolved(theme);
    let base_ratio = f32::from(appearance.bg_opacity_percent.min(100)) / 100.0;

    // Keep an imperceptible 2/255 alpha floor on transparent layered surfaces so Windows
    // UpdateLayeredWindow hit-testing (`WM_SETCURSOR` / `WM_LBUTTONDOWN`) never falls through.
    const HIT_TEST_ALPHA_FLOOR: f32 = 2.0 / 255.0;

    let (bg_color, border_color) = if interactive && pressed {
        let press_ratio = base_ratio.clamp(0.65, 1.0);
        (
            with_color_alpha(
                palette.active_pill_bg,
                (palette.active_pill_bg.a * press_ratio).max(HIT_TEST_ALPHA_FLOOR),
            ),
            with_color_alpha(palette.surface_border, palette.surface_border.a * press_ratio),
        )
    } else if interactive && hovered {
        // Gently reveal a soft pill backdrop on hover even when rest opacity is 0%.
        let hover_bg_ratio = if base_ratio < 0.28 {
            0.28
        } else {
            (base_ratio + 0.08).min(1.0)
        };
        let hover_border_ratio = base_ratio.clamp(0.45, 1.0);
        (
            with_color_alpha(
                palette.hover_pill_bg,
                (palette.hover_pill_bg.a * hover_bg_ratio).max(HIT_TEST_ALPHA_FLOOR),
            ),
            with_color_alpha(
                palette.surface_border,
                palette.surface_border.a * hover_border_ratio,
            ),
        )
    } else if appearance.bg_opacity_percent == 0 {
        (
            with_color_alpha(palette.surface_bg, HIT_TEST_ALPHA_FLOOR),
            with_color_alpha(palette.surface_border, 0.0),
        )
    } else {
        (
            with_color_alpha(
                palette.surface_bg,
                (palette.surface_bg.a * base_ratio).max(HIT_TEST_ALPHA_FLOOR),
            ),
            with_color_alpha(palette.surface_border, palette.surface_border.a * base_ratio),
        )
    };

    let fg_color = if interactive && pressed {
        palette.active_icon_fg
    } else if let Some((r, g, b)) = appearance.icon_rgb_override {
        d2d_color_rgba(r, g, b, 1.0)
    } else {
        palette.icon_fg
    };
    let bg_brush = create_solid_brush(rt, bg_color)?;
    let border_brush = create_solid_brush(rt, border_color)?;
    let fg_brush = create_solid_brush(rt, fg_color)?;

    let s = |dip: f32| scale_dip_to_px_f32(dip, dpi);
    let border_w = s(if interactive && hovered { 1.3 } else { 1.0 }).max(1.0);
    let half_b = border_w * 0.5;
    let w = canvas_size.width as f32;
    let h = canvas_size.height as f32;
    let radius = if interactive {
        s(7.0).min(h * 0.45).max(3.0)
    } else {
        (h * 0.45).max(3.0)
    };
    let rr = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left: half_b,
            top: half_b,
            right: (w - half_b).max(half_b),
            bottom: (h - half_b).max(half_b),
        },
        radiusX: radius,
        radiusY: radius,
    };

    let cx = w * 0.5;
    let cy = h * 0.52;
    let arm_x = s(if interactive { 5.0 } else { 4.5 });
    let arm_y = s(if interactive { 2.8 } else { 2.4 });
    let stroke = s(if interactive { 1.6 } else { 1.4 }).max(1.2);

    unsafe {
        rt.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        rt.FillRoundedRectangle(&rr, &bg_brush);
        if border_color.a > 0.001 {
            rt.DrawRoundedRectangle(&rr, &border_brush, border_w, None);
        }
        rt.DrawLine(
            pt2f(cx - arm_x, cy - arm_y),
            pt2f(cx, cy + arm_y),
            &fg_brush,
            stroke,
            None,
        );
        rt.DrawLine(
            pt2f(cx, cy + arm_y),
            pt2f(cx + arm_x, cy - arm_y),
            &fg_brush,
            stroke,
            None,
        );
    }
    Ok(())
}

pub(super) fn draw_tooltip_pill_frame(
    rt: &ID2D1DCRenderTarget,
    canvas_size: PixelSize,
    dpi: u32,
    theme: ToolbarTheme,
    text: &str,
    text_format: &windows::Win32::Graphics::DirectWrite::IDWriteTextFormat,
) -> Win32Result<()> {
    let palette = ToolbarPalette::for_resolved(resolve_toolbar_theme_live(theme));
    let bg_brush = create_solid_brush(rt, palette.surface_bg)?;
    let border_brush = create_solid_brush(rt, palette.surface_border)?;
    let fg_brush = create_solid_brush(rt, palette.icon_fg)?;

    let s = |dip: f32| scale_dip_to_px_f32(dip, dpi);
    let border_w = s(1.0).max(1.0);
    let half_b = border_w * 0.5;
    let w = canvas_size.width as f32;
    let h = canvas_size.height as f32;
    let rr = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left: half_b,
            top: half_b,
            right: (w - half_b).max(half_b),
            bottom: (h - half_b).max(half_b),
        },
        radiusX: s(7.0),
        radiusY: s(7.0),
    };
    let text_rect = D2D_RECT_F {
        left: s(6.0),
        top: 0.0,
        right: (w - s(6.0)).max(s(6.0)),
        bottom: h,
    };

    unsafe {
        rt.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        rt.FillRoundedRectangle(&rr, &bg_brush);
        rt.DrawRoundedRectangle(&rr, &border_brush, border_w, None);
    }
    draw_text_line(rt, text, text_format, text_rect, &fg_brush);
    Ok(())
}


pub(super) fn create_solid_brush(
    rt: &ID2D1DCRenderTarget,
    color: D2D1_COLOR_F,
) -> Win32Result<ID2D1SolidColorBrush> {
    unsafe { rt.CreateSolidColorBrush(&color, None) }.map_err(|source| Win32Error::WinApi {
        context: "ID2D1RenderTarget::CreateSolidColorBrush",
        source,
    })
}

pub(super) const fn pt2f(x: f32, y: f32) -> D2D_POINT_2F {
    D2D_POINT_2F { x, y }
}

pub(super) const fn to_d2d_rect(rect: RectI32) -> D2D_RECT_F {
    D2D_RECT_F {
        left: rect.left as f32,
        top: rect.top as f32,
        right: rect.right as f32,
        bottom: rect.bottom as f32,
    }
}

pub(super) fn draw_text_line(
    rt: &ID2D1DCRenderTarget,
    text: &str,
    format: &windows::Win32::Graphics::DirectWrite::IDWriteTextFormat,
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

pub(super) fn draw_main_capsule_frame(
    rt: &ID2D1DCRenderTarget,
    canvas_size: PixelSize,
    layout: &CapsuleLayout,
    theme: ResolvedToolbarTheme,
    state: &ToolbarTargetState,
    hovered_button: Option<ToolbarButtonId>,
    text_format: &windows::Win32::Graphics::DirectWrite::IDWriteTextFormat,
) -> Win32Result<()> {
    let palette = ToolbarPalette::for_resolved(theme);
    let bg_brush = create_solid_brush(rt, palette.surface_bg)?;
    let border_brush = create_solid_brush(rt, palette.surface_border)?;
    let hover_brush = create_solid_brush(rt, palette.hover_pill_bg)?;
    let active_brush = create_solid_brush(rt, palette.active_pill_bg)?;
    let icon_brush = create_solid_brush(rt, palette.icon_fg)?;
    let active_icon_brush = create_solid_brush(rt, palette.active_icon_fg)?;

    let border_w = scale_dip_to_px_f32(1.0, layout.dpi).max(1.0);
    let half_border = border_w * 0.5;
    let outer_rect = D2D_RECT_F {
        left: half_border,
        top: half_border,
        right: (canvas_size.width as f32 - half_border).max(half_border),
        bottom: (canvas_size.height as f32 - half_border).max(half_border),
    };
    let capsule_radius = (canvas_size.height as f32) * 0.5;
    let outer_rr = D2D1_ROUNDED_RECT {
        rect: outer_rect,
        radiusX: capsule_radius,
        radiusY: capsule_radius,
    };

    unsafe {
        rt.FillRoundedRectangle(&outer_rr, &bg_brush);
        rt.DrawRoundedRectangle(&outer_rr, &border_brush, border_w, None);
    }

    let pill_radius = scale_dip_to_px_f32(8.0, layout.dpi);
    for slot in &layout.buttons {
        let is_active = state.is_button_active(slot.id);
        let is_hovered = hovered_button == Some(slot.id);
        let pill_rect = to_d2d_rect(slot.client_rect);
        let pill_rr = D2D1_ROUNDED_RECT {
            rect: pill_rect,
            radiusX: pill_radius,
            radiusY: pill_radius,
        };

        if is_active {
            unsafe {
                rt.FillRoundedRectangle(&pill_rr, &active_brush);
            }
            if matches!(theme, ResolvedToolbarTheme::Accent(_)) {
                unsafe {
                    rt.DrawRoundedRectangle(&pill_rr, &active_icon_brush, border_w, None);
                }
            }
        } else if is_hovered {
            unsafe {
                rt.FillRoundedRectangle(&pill_rr, &hover_brush);
            }
        }

        let fg_color = if is_active {
            palette.active_icon_fg
        } else {
            palette.icon_fg
        };
        let fg_brush = if is_active {
            &active_icon_brush
        } else {
            &icon_brush
        };

        draw_vector_button_icon(
            rt,
            slot.id,
            slot.client_rect,
            layout.dpi,
            fg_color,
            fg_brush,
            state.opacity_percent,
            text_format,
        )?;
    }

    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_vector_button_icon(
    rt: &ID2D1DCRenderTarget,
    button: ToolbarButtonId,
    rect: RectI32,
    dpi: u32,
    fg_color: D2D1_COLOR_F,
    fg_brush: &ID2D1SolidColorBrush,
    opacity_percent: u8,
    text_format: &windows::Win32::Graphics::DirectWrite::IDWriteTextFormat,
) -> Win32Result<()> {
    let s = |dip: f32| scale_dip_to_px_f32(dip, dpi);
    let stroke = s(1.6).max(1.2);
    let cx = rect.left as f32 + (rect.width() as f32) * 0.5;
    let cy = rect.top as f32 + (rect.height() as f32) * 0.5;

    match button {
        ToolbarButtonId::Pip => {
            let outer = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: cx - s(7.5),
                    top: cy - s(5.8),
                    right: cx + s(7.5),
                    bottom: cy + s(5.8),
                },
                radiusX: s(1.8),
                radiusY: s(1.8),
            };
            let inner = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: cx - s(0.4),
                    top: cy - s(0.2),
                    right: cx + s(5.8),
                    bottom: cy + s(4.2),
                },
                radiusX: s(1.2),
                radiusY: s(1.2),
            };
            unsafe {
                rt.DrawRoundedRectangle(&outer, fg_brush, stroke, None);
                rt.FillRoundedRectangle(&inner, fg_brush);
            }
        }
        ToolbarButtonId::Dark => {
            let r = s(6.2);
            let ellipse = D2D1_ELLIPSE {
                point: pt2f(cx, cy),
                radiusX: r,
                radiusY: r,
            };
            let right_half_clip = D2D_RECT_F {
                left: cx,
                top: cy - r - stroke,
                right: cx + r + stroke,
                bottom: cy + r + stroke,
            };
            unsafe {
                rt.DrawEllipse(&ellipse, fg_brush, stroke, None);
                rt.PushAxisAlignedClip(&right_half_clip, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                rt.FillEllipse(&ellipse, fg_brush);
                rt.PopAxisAlignedClip();
            }
        }
        ToolbarButtonId::Topmost => unsafe {
            rt.DrawLine(
                pt2f(cx - s(5.5), cy - s(6.2)),
                pt2f(cx + s(5.5), cy - s(6.2)),
                fg_brush,
                stroke,
                None,
            );
            rt.DrawLine(
                pt2f(cx, cy + s(6.4)),
                pt2f(cx, cy - s(3.8)),
                fg_brush,
                stroke,
                None,
            );
            rt.DrawLine(
                pt2f(cx - s(4.4), cy + s(0.6)),
                pt2f(cx, cy - s(3.8)),
                fg_brush,
                stroke,
                None,
            );
            rt.DrawLine(
                pt2f(cx + s(4.4), cy + s(0.6)),
                pt2f(cx, cy - s(3.8)),
                fg_brush,
                stroke,
                None,
            );
        },
        ToolbarButtonId::Anchor => {
            let ring = D2D1_ELLIPSE {
                point: pt2f(cx, cy - s(4.6)),
                radiusX: s(2.1),
                radiusY: s(2.1),
            };
            unsafe {
                rt.DrawEllipse(&ring, fg_brush, stroke, None);
                rt.DrawLine(
                    pt2f(cx, cy - s(2.5)),
                    pt2f(cx, cy + s(6.4)),
                    fg_brush,
                    stroke,
                    None,
                );
                rt.DrawLine(
                    pt2f(cx - s(3.8), cy - s(0.4)),
                    pt2f(cx + s(3.8), cy - s(0.4)),
                    fg_brush,
                    stroke,
                    None,
                );
                rt.DrawLine(
                    pt2f(cx - s(5.4), cy + s(2.8)),
                    pt2f(cx, cy + s(6.6)),
                    fg_brush,
                    stroke,
                    None,
                );
                rt.DrawLine(
                    pt2f(cx + s(5.4), cy + s(2.8)),
                    pt2f(cx, cy + s(6.6)),
                    fg_brush,
                    stroke,
                    None,
                );
            }
        }
        ToolbarButtonId::Spotlight => {
            let b = s(6.5);
            let arm = s(3.2);
            let ring = D2D1_ELLIPSE {
                point: pt2f(cx, cy),
                radiusX: s(3.6),
                radiusY: s(3.6),
            };
            let dot = D2D1_ELLIPSE {
                point: pt2f(cx, cy),
                radiusX: s(1.3),
                radiusY: s(1.3),
            };
            unsafe {
                // Top-left corner bracket
                rt.DrawLine(pt2f(cx - b, cy - b + arm), pt2f(cx - b, cy - b), fg_brush, stroke, None);
                rt.DrawLine(pt2f(cx - b, cy - b), pt2f(cx - b + arm, cy - b), fg_brush, stroke, None);
                // Top-right corner bracket
                rt.DrawLine(pt2f(cx + b - arm, cy - b), pt2f(cx + b, cy - b), fg_brush, stroke, None);
                rt.DrawLine(pt2f(cx + b, cy - b), pt2f(cx + b, cy - b + arm), fg_brush, stroke, None);
                // Bottom-left corner bracket
                rt.DrawLine(pt2f(cx - b, cy + b - arm), pt2f(cx - b, cy + b), fg_brush, stroke, None);
                rt.DrawLine(pt2f(cx - b, cy + b), pt2f(cx - b + arm, cy + b), fg_brush, stroke, None);
                // Bottom-right corner bracket
                rt.DrawLine(pt2f(cx + b - arm, cy + b), pt2f(cx + b, cy + b), fg_brush, stroke, None);
                rt.DrawLine(pt2f(cx + b, cy + b - arm), pt2f(cx + b, cy + b), fg_brush, stroke, None);
                // Center spotlight ring and reticle dot
                rt.DrawEllipse(&ring, fg_brush, stroke * 0.9, None);
                rt.FillEllipse(&dot, fg_brush);
            }
        }
        ToolbarButtonId::Opacity => {
            let icon_cx = rect.left as f32 + s(13.5);
            let r = s(4.6);
            let soft_fill = create_solid_brush(
                rt,
                D2D1_COLOR_F {
                    a: (fg_color.a * 0.35).clamp(0.0, 1.0),
                    ..fg_color
                },
            )?;
            let strong_fill = create_solid_brush(
                rt,
                D2D1_COLOR_F {
                    a: (fg_color.a * 0.72).clamp(0.0, 1.0),
                    ..fg_color
                },
            )?;
            let left_circle = D2D1_ELLIPSE {
                point: pt2f(icon_cx - s(2.6), cy),
                radiusX: r,
                radiusY: r,
            };
            let right_circle = D2D1_ELLIPSE {
                point: pt2f(icon_cx + s(2.6), cy),
                radiusX: r,
                radiusY: r,
            };
            unsafe {
                rt.FillEllipse(&left_circle, &soft_fill);
                rt.DrawEllipse(&left_circle, fg_brush, stroke * 0.8, None);
                rt.FillEllipse(&right_circle, &strong_fill);
                rt.DrawEllipse(&right_circle, fg_brush, stroke * 0.8, None);
            }

            let label = format!("{opacity_percent}%");
            let text_rect = D2D_RECT_F {
                left: rect.left as f32 + s(23.0),
                top: rect.top as f32,
                right: rect.right as f32 - s(3.0),
                bottom: rect.bottom as f32,
            };
            draw_text_line(rt, &label, text_format, text_rect, fg_brush);
        }
    }

    Ok(())
}

