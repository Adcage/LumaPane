
use lumapane_core::HwndId;
use lumapane_win32::{
    get_window_rect_raw, hwnd_from_id, scale_dip_to_px_f32, Win32Error,
    Win32Result,
};
use windows::Win32::Graphics::Direct2D::Common::{D2D1_COLOR_F, D2D_POINT_2F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DCRenderTarget, ID2D1SolidColorBrush, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_ELLIPSE,
    D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::Gdi::GdiFlush;
use windows::Win32::Storage::Xps::PrintWindow;

use crate::d2d::{d2d_color_rgba, PixelSize, PremultipliedDibSurface};


use super::types::*;

pub(super) fn capture_window_print_surface(target_hwnd: HwndId) -> Win32Result<PremultipliedDibSurface> {
    let raw_rect = get_window_rect_raw(target_hwnd)?;
    let width = raw_rect.width().max(1) as u32;
    let height = raw_rect.height().max(1) as u32;
    let dib = PremultipliedDibSurface::new(PixelSize::new_clamped(width, height))?;

    let raw_hwnd = hwnd_from_id(target_hwnd);
    let ok_full = unsafe { PrintWindow(raw_hwnd, dib.hdc(), PW_RENDERFULLCONTENT_FLAG).as_bool() };
    if !ok_full {
        let _ = unsafe { PrintWindow(raw_hwnd, dib.hdc(), PW_DEFAULT_FLAG) };
    }
    unsafe {
        let _ = GdiFlush();
    }

    Ok(dib)
}


pub(super) fn create_solid_brush(
    rt: &ID2D1DCRenderTarget,
    color: D2D1_COLOR_F,
) -> Win32Result<ID2D1SolidColorBrush> {
    unsafe { rt.CreateSolidColorBrush(&color, None) }.map_err(|source| Win32Error::WinApi {
        context: "ID2D1DCRenderTarget::CreateSolidColorBrush(PipMiniBar)",
        source,
    })
}

pub(super) fn draw_minibar_frame(
    rt: &ID2D1DCRenderTarget,
    layout: &MiniBarLayout,
    key: MiniBarCacheKey,
) -> Win32Result<()> {
    unsafe {
        rt.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
    }

    let dpi = layout.dpi;
    let w = layout.size.width as f32;
    let h = layout.size.height as f32;
    let stroke_1dp = scale_dip_to_px_f32(1.0, dpi).max(1.0);
    let icon_stroke = scale_dip_to_px_f32(1.45, dpi).max(1.2);

    let bg_brush = create_solid_brush(rt, d2d_color_rgba(0x11, 0x18, 0x27, 0.92))?;
    let border_brush = create_solid_brush(rt, d2d_color_rgba(0x4B, 0x55, 0x63, 0.88))?;
    let hover_brush = create_solid_brush(rt, d2d_color_rgba(0x37, 0x41, 0x51, 0.92))?;
    let close_hover_brush = create_solid_brush(rt, d2d_color_rgba(0xDC, 0x26, 0x26, 0.92))?;
    let active_brush = create_solid_brush(rt, d2d_color_rgba(0x3B, 0x82, 0xF6, 0.95))?;
    let fg_brush = create_solid_brush(rt, d2d_color_rgba(0xF9, 0xFA, 0xFB, 0.96))?;
    let badge_brush = create_solid_brush(rt, d2d_color_rgba(0x38, 0xBD, 0xF8, 1.0))?;

    let half_border = stroke_1dp * 0.5;
    let capsule_rr = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left: half_border,
            top: half_border,
            right: (w - half_border).max(half_border + 1.0),
            bottom: (h - half_border).max(half_border + 1.0),
        },
        radiusX: h * 0.5,
        radiusY: h * 0.5,
    };

    unsafe {
        rt.FillRoundedRectangle(&capsule_rr, &bg_brush);
        rt.DrawRoundedRectangle(&capsule_rr, &border_brush, stroke_1dp, None);
    }

    let pill_radius = scale_dip_to_px_f32(5.0, dpi).max(3.0);

    for btn in PipMiniBarButton::ALL {
        let rc = layout.button_client_rects[btn.index()];
        let btn_rr = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: rc.left as f32,
                top: rc.top as f32,
                right: rc.right as f32,
                bottom: rc.bottom as f32,
            },
            radiusX: pill_radius,
            radiusY: pill_radius,
        };

        let is_active = match btn {
            PipMiniBarButton::Interact => key.interact_enabled,
            PipMiniBarButton::Freeze => key.frozen,
            PipMiniBarButton::GhostOpacity => key.ghost_translucent || key.pip_click_through,
            PipMiniBarButton::Restore | PipMiniBarButton::Crop | PipMiniBarButton::Close => false,
        };
        let is_hovered = key.hovered_button == Some(btn);

        if is_active {
            unsafe {
                rt.FillRoundedRectangle(&btn_rr, &active_brush);
            }
        } else if is_hovered {
            let fill = if btn == PipMiniBarButton::Close {
                &close_hover_brush
            } else {
                &hover_brush
            };
            unsafe {
                rt.FillRoundedRectangle(&btn_rr, fill);
            }
        }

        let cx = (rc.left + rc.right) as f32 * 0.5;
        let cy = (rc.top + rc.bottom) as f32 * 0.5;
        let r = ((rc.width().min(rc.height())) as f32 * 0.28).max(3.5);

        draw_minibar_vector_icon(
            rt,
            btn,
            cx,
            cy,
            r,
            icon_stroke,
            key.pip_click_through,
            &fg_brush,
            &badge_brush,
        );
    }

    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_minibar_vector_icon(
    rt: &ID2D1DCRenderTarget,
    btn: PipMiniBarButton,
    cx: f32,
    cy: f32,
    r: f32,
    stroke: f32,
    pip_click_through: bool,
    fg: &ID2D1SolidColorBrush,
    badge: &ID2D1SolidColorBrush,
) {
    unsafe {
        match btn {
            PipMiniBarButton::Restore => {
                let box_rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: cx - r,
                        top: cy - r * 0.7,
                        right: cx + r * 0.7,
                        bottom: cy + r,
                    },
                    radiusX: 1.5,
                    radiusY: 1.5,
                };
                rt.DrawRoundedRectangle(&box_rr, fg, stroke, None);
                let tip = D2D_POINT_2F {
                    x: cx + r,
                    y: cy - r,
                };
                rt.DrawLine(D2D_POINT_2F { x: cx, y: cy }, tip, fg, stroke, None);
                rt.DrawLine(
                    D2D_POINT_2F {
                        x: cx + r * 0.35,
                        y: cy - r,
                    },
                    tip,
                    fg,
                    stroke,
                    None,
                );
                rt.DrawLine(
                    D2D_POINT_2F {
                        x: cx + r,
                        y: cy - r * 0.35,
                    },
                    tip,
                    fg,
                    stroke,
                    None,
                );
            }
            PipMiniBarButton::Interact => {
                let p_top = D2D_POINT_2F {
                    x: cx - r * 0.55,
                    y: cy - r,
                };
                let p_bot = D2D_POINT_2F {
                    x: cx - r * 0.55,
                    y: cy + r * 0.85,
                };
                let p_mid = D2D_POINT_2F {
                    x: cx - r * 0.05,
                    y: cy + r * 0.35,
                };
                let p_right = D2D_POINT_2F {
                    x: cx + r * 0.75,
                    y: cy + r * 0.25,
                };
                rt.DrawLine(p_top, p_bot, fg, stroke, None);
                rt.DrawLine(p_bot, p_mid, fg, stroke, None);
                rt.DrawLine(p_mid, p_right, fg, stroke, None);
                rt.DrawLine(p_right, p_top, fg, stroke, None);
            }
            PipMiniBarButton::Crop => {
                // Top-left L bracket + bottom-right overlapping L bracket
                rt.DrawLine(
                    D2D_POINT_2F {
                        x: cx - r * 0.65,
                        y: cy - r,
                    },
                    D2D_POINT_2F {
                        x: cx - r * 0.65,
                        y: cy + r * 0.65,
                    },
                    fg,
                    stroke,
                    None,
                );
                rt.DrawLine(
                    D2D_POINT_2F {
                        x: cx - r * 0.65,
                        y: cy + r * 0.65,
                    },
                    D2D_POINT_2F {
                        x: cx + r,
                        y: cy + r * 0.65,
                    },
                    fg,
                    stroke,
                    None,
                );
                rt.DrawLine(
                    D2D_POINT_2F {
                        x: cx - r,
                        y: cy - r * 0.65,
                    },
                    D2D_POINT_2F {
                        x: cx + r * 0.65,
                        y: cy - r * 0.65,
                    },
                    fg,
                    stroke,
                    None,
                );
                rt.DrawLine(
                    D2D_POINT_2F {
                        x: cx + r * 0.65,
                        y: cy - r * 0.65,
                    },
                    D2D_POINT_2F {
                        x: cx + r * 0.65,
                        y: cy + r,
                    },
                    fg,
                    stroke,
                    None,
                );
            }
            PipMiniBarButton::Freeze => {
                // Pause bars representing frozen static frame
                let dx = r * 0.48;
                rt.DrawLine(
                    D2D_POINT_2F {
                        x: cx - dx,
                        y: cy - r * 0.85,
                    },
                    D2D_POINT_2F {
                        x: cx - dx,
                        y: cy + r * 0.85,
                    },
                    fg,
                    stroke * 1.25,
                    None,
                );
                rt.DrawLine(
                    D2D_POINT_2F {
                        x: cx + dx,
                        y: cy - r * 0.85,
                    },
                    D2D_POINT_2F {
                        x: cx + dx,
                        y: cy + r * 0.85,
                    },
                    fg,
                    stroke * 1.25,
                    None,
                );
            }
            PipMiniBarButton::GhostOpacity => {
                let c1 = D2D1_ELLIPSE {
                    point: D2D_POINT_2F {
                        x: cx - r * 0.3,
                        y: cy - r * 0.15,
                    },
                    radiusX: r * 0.68,
                    radiusY: r * 0.68,
                };
                let c2 = D2D1_ELLIPSE {
                    point: D2D_POINT_2F {
                        x: cx + r * 0.3,
                        y: cy + r * 0.2,
                    },
                    radiusX: r * 0.68,
                    radiusY: r * 0.68,
                };
                rt.DrawEllipse(&c1, fg, stroke, None);
                rt.DrawEllipse(&c2, fg, stroke, None);

                if pip_click_through {
                    let dot = D2D1_ELLIPSE {
                        point: D2D_POINT_2F {
                            x: cx + r * 0.85,
                            y: cy - r * 0.85,
                        },
                        radiusX: (stroke * 1.2).max(1.8),
                        radiusY: (stroke * 1.2).max(1.8),
                    };
                    rt.FillEllipse(&dot, badge);
                }
            }
            PipMiniBarButton::Close => {
                let d = r * 0.78;
                rt.DrawLine(
                    D2D_POINT_2F {
                        x: cx - d,
                        y: cy - d,
                    },
                    D2D_POINT_2F {
                        x: cx + d,
                        y: cy + d,
                    },
                    fg,
                    stroke,
                    None,
                );
                rt.DrawLine(
                    D2D_POINT_2F {
                        x: cx + d,
                        y: cy - d,
                    },
                    D2D_POINT_2F {
                        x: cx - d,
                        y: cy + d,
                    },
                    fg,
                    stroke,
                    None,
                );
            }
        }
    }
}

