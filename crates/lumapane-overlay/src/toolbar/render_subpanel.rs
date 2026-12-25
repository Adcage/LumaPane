use lumapane_core::{
    RectI32,
    SpotlightScope, SpotlightShape, ACRYLIC_BLUR_RADIUS_MAX_PX, ACRYLIC_BLUR_RADIUS_MIN_PX,
    ACRYLIC_OPACITY_MAX_PERCENT, ACRYLIC_OPACITY_MIN_PERCENT, OPACITY_MAX_PERCENT,
    OPACITY_MIN_PERCENT, PAPER_WARMTH_MAX, PAPER_WARMTH_MIN, SPOTLIGHT_CIRCLE_RADIUS_MAX_PX,
    SPOTLIGHT_CIRCLE_RADIUS_MIN_PX, SPOTLIGHT_DIM_OPACITY_MAX_PERCENT,
    SPOTLIGHT_DIM_OPACITY_MIN_PERCENT,
};
use lumapane_win32::{
    scale_dip_to_px, scale_dip_to_px_f32, Win32Result,
};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::{
    ID2D1DCRenderTarget, ID2D1SolidColorBrush, D2D1_ELLIPSE, D2D1_ROUNDED_RECT,
};

use crate::d2d::PixelSize;

use super::render_capsule::{create_solid_brush, draw_text_line, pt2f, to_d2d_rect};
use super::types::*;

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_subpanel_frame(
    rt: &ID2D1DCRenderTarget,
    canvas_size: PixelSize,
    layout: &SubPanelLayout,
    theme: ResolvedToolbarTheme,
    state: &ToolbarTargetState,
    hovered_discrete: Option<SubPanelDiscreteControl>,
    label_format: &windows::Win32::Graphics::DirectWrite::IDWriteTextFormat,
    value_format: &windows::Win32::Graphics::DirectWrite::IDWriteTextFormat,
) -> Win32Result<()> {
    let palette = ToolbarPalette::for_resolved(theme);
    let bg_brush = create_solid_brush(rt, palette.surface_bg)?;
    let border_brush = create_solid_brush(rt, palette.surface_border)?;
    let hover_brush = create_solid_brush(rt, palette.hover_pill_bg)?;
    let active_brush = create_solid_brush(rt, palette.active_pill_bg)?;
    let fg_brush = create_solid_brush(rt, palette.icon_fg)?;
    let muted_brush = create_solid_brush(rt, palette.muted_fg)?;
    let active_fg_brush = create_solid_brush(rt, palette.active_icon_fg)?;
    let track_bg_brush = create_solid_brush(rt, palette.track_bg)?;
    let track_fill_brush = create_solid_brush(rt, palette.track_fill)?;
    let thumb_brush = create_solid_brush(rt, palette.thumb_fill)?;

    let s = |dip: f32| scale_dip_to_px_f32(dip, layout.dpi);
    let border_w = s(1.0).max(1.0);
    let half_b = border_w * 0.5;
    let outer_rr = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left: half_b,
            top: half_b,
            right: (canvas_size.width as f32 - half_b).max(half_b),
            bottom: (canvas_size.height as f32 - half_b).max(half_b),
        },
        radiusX: s(12.0),
        radiusY: s(12.0),
    };

    unsafe {
        rt.FillRoundedRectangle(&outer_rr, &bg_brush);
        rt.DrawRoundedRectangle(&outer_rr, &border_brush, border_w, None);
    }

    match &layout.controls {
        SubPanelControls::Opacity {
            track_client,
            readout_client,
            checkbox_row_client,
            checkbox_box_client,
            ..
        } => {
            let min_f = f32::from(OPACITY_MIN_PERCENT);
            let span_f = f32::from(OPACITY_MAX_PERCENT - OPACITY_MIN_PERCENT);
            let clamped_pct = state
                .opacity_percent
                .clamp(OPACITY_MIN_PERCENT, OPACITY_MAX_PERCENT);
            let ratio = ((f32::from(clamped_pct) - min_f) / span_f).clamp(0.0, 1.0);
            draw_slider_control(
                rt,
                *track_client,
                ratio,
                layout.dpi,
                &track_bg_brush,
                &track_fill_brush,
                &thumb_brush,
                &border_brush,
            );

            let pct_label = format!("{clamped_pct}%");
            draw_text_line(
                rt,
                &pct_label,
                value_format,
                to_d2d_rect(*readout_client),
                &fg_brush,
            );

            if hovered_discrete == Some(SubPanelDiscreteControl::OpacityClickThrough) {
                let row_rr = D2D1_ROUNDED_RECT {
                    rect: to_d2d_rect(*checkbox_row_client),
                    radiusX: s(6.0),
                    radiusY: s(6.0),
                };
                unsafe {
                    rt.FillRoundedRectangle(&row_rr, &hover_brush);
                }
            }

            draw_checkbox_indicator(
                rt,
                *checkbox_box_client,
                state.click_through,
                layout.dpi,
                &active_brush,
                &border_brush,
                &active_fg_brush,
            );

            let label_rect = D2D_RECT_F {
                left: checkbox_box_client.right as f32 + s(8.0),
                top: checkbox_row_client.top as f32,
                right: checkbox_row_client.right as f32 - s(6.0),
                bottom: checkbox_row_client.bottom as f32,
            };
            draw_text_line(rt, "点击穿透", label_format, label_rect, &fg_brush);
        }
        SubPanelControls::Pip {
            crop_row_client,
            interact_row_client,
            hide_orig_row_client,
        } => {
            draw_pip_action_row(
                rt,
                *crop_row_client,
                "局部裁剪",
                false,
                hovered_discrete
                    == Some(SubPanelDiscreteControl::PipItem(PipSubPanelItem::StartCrop)),
                None,
                layout.dpi,
                label_format,
                &hover_brush,
                &active_brush,
                &fg_brush,
                &active_fg_brush,
                &border_brush,
            );
            draw_pip_action_row(
                rt,
                *interact_row_client,
                "交互模式",
                state.pip_interact,
                hovered_discrete
                    == Some(SubPanelDiscreteControl::PipItem(
                        PipSubPanelItem::ToggleInteract,
                    )),
                None,
                layout.dpi,
                label_format,
                &hover_brush,
                &active_brush,
                &fg_brush,
                &active_fg_brush,
                &border_brush,
            );
            draw_pip_action_row(
                rt,
                *hide_orig_row_client,
                "隐藏原窗",
                false,
                hovered_discrete
                    == Some(SubPanelDiscreteControl::PipItem(
                        PipSubPanelItem::ToggleHideOriginal,
                    )),
                Some(state.pip_hide_original),
                layout.dpi,
                label_format,
                &hover_brush,
                &active_brush,
                &fg_brush,
                &active_fg_brush,
                &border_brush,
            );
        }
        SubPanelControls::Filters {
            smart_dark_chip,
            monochrome_chip,
            paper_tint_chip,
            dimmer_chip,
            acrylic_row,
            slider_label_client,
            slider_value_client,
            track_client,
            blur_label_client,
            blur_value_client,
            blur_track_client,
            ..
        } => {
            let shader_inactive_muted = state.acrylic_active;
            draw_chip_button(
                rt,
                *smart_dark_chip,
                "智能暗黑",
                !shader_inactive_muted && state.shader_effects.smart_dark,
                hovered_discrete
                    == Some(SubPanelDiscreteControl::FilterItem(
                        FilterSubPanelItem::SmartDark,
                    )),
                layout.dpi,
                label_format,
                &hover_brush,
                &active_brush,
                if shader_inactive_muted {
                    &muted_brush
                } else {
                    &fg_brush
                },
                &active_fg_brush,
                &border_brush,
            );
            draw_chip_button(
                rt,
                *monochrome_chip,
                "墨水屏",
                !shader_inactive_muted && state.shader_effects.monochrome,
                hovered_discrete
                    == Some(SubPanelDiscreteControl::FilterItem(
                        FilterSubPanelItem::Monochrome,
                    )),
                layout.dpi,
                label_format,
                &hover_brush,
                &active_brush,
                if shader_inactive_muted {
                    &muted_brush
                } else {
                    &fg_brush
                },
                &active_fg_brush,
                &border_brush,
            );
            draw_chip_button(
                rt,
                *paper_tint_chip,
                "纸感护眼",
                !shader_inactive_muted && state.shader_effects.paper_tint,
                hovered_discrete
                    == Some(SubPanelDiscreteControl::FilterItem(
                        FilterSubPanelItem::PaperTint,
                    )),
                layout.dpi,
                label_format,
                &hover_brush,
                &active_brush,
                if shader_inactive_muted {
                    &muted_brush
                } else {
                    &fg_brush
                },
                &active_fg_brush,
                &border_brush,
            );
            draw_chip_button(
                rt,
                *dimmer_chip,
                "降亮",
                !shader_inactive_muted && state.shader_effects.dimmer,
                hovered_discrete
                    == Some(SubPanelDiscreteControl::FilterItem(
                        FilterSubPanelItem::Dimmer,
                    )),
                layout.dpi,
                label_format,
                &hover_brush,
                &active_brush,
                if shader_inactive_muted {
                    &muted_brush
                } else {
                    &fg_brush
                },
                &active_fg_brush,
                &border_brush,
            );
            draw_pip_action_row(
                rt,
                *acrylic_row,
                "真·亚克力",
                false,
                hovered_discrete
                    == Some(SubPanelDiscreteControl::FilterItem(
                        FilterSubPanelItem::Acrylic,
                    )),
                Some(state.acrylic_active),
                layout.dpi,
                label_format,
                &hover_brush,
                &active_brush,
                &fg_brush,
                &active_fg_brush,
                &border_brush,
            );

            let (slider_title, slider_val_text, slider_ratio) = if state.acrylic_active {
                let pct = state
                    .acrylic_opacity_percent
                    .clamp(ACRYLIC_OPACITY_MIN_PERCENT, ACRYLIC_OPACITY_MAX_PERCENT);
                let r = f32::from(pct - ACRYLIC_OPACITY_MIN_PERCENT)
                    / f32::from(ACRYLIC_OPACITY_MAX_PERCENT - ACRYLIC_OPACITY_MIN_PERCENT);
                ("亚克力透光", format!("{pct}%"), r)
            } else {
                let w = state.paper_warmth.clamp(PAPER_WARMTH_MIN, PAPER_WARMTH_MAX);
                let r = f32::from(w - PAPER_WARMTH_MIN)
                    / f32::from(PAPER_WARMTH_MAX - PAPER_WARMTH_MIN);
                ("纸感色温", format!("{w}%"), r)
            };

            draw_text_line(
                rt,
                slider_title,
                label_format,
                to_d2d_rect(*slider_label_client),
                &muted_brush,
            );
            draw_text_line(
                rt,
                &slider_val_text,
                value_format,
                to_d2d_rect(*slider_value_client),
                &fg_brush,
            );
            draw_slider_control(
                rt,
                *track_client,
                slider_ratio,
                layout.dpi,
                &track_bg_brush,
                &track_fill_brush,
                &thumb_brush,
                &border_brush,
            );

            let blur_px = state
                .acrylic_blur_radius
                .clamp(ACRYLIC_BLUR_RADIUS_MIN_PX, ACRYLIC_BLUR_RADIUS_MAX_PX);
            let blur_ratio = f32::from(blur_px - ACRYLIC_BLUR_RADIUS_MIN_PX)
                / f32::from(ACRYLIC_BLUR_RADIUS_MAX_PX - ACRYLIC_BLUR_RADIUS_MIN_PX);
            draw_text_line(
                rt,
                "窗后模糊",
                label_format,
                to_d2d_rect(*blur_label_client),
                &muted_brush,
            );
            draw_text_line(
                rt,
                &format!("{blur_px}px"),
                value_format,
                to_d2d_rect(*blur_value_client),
                &fg_brush,
            );
            draw_slider_control(
                rt,
                *blur_track_client,
                blur_ratio,
                layout.dpi,
                &track_bg_brush,
                &track_fill_brush,
                &thumb_brush,
                &border_brush,
            );
        }
        SubPanelControls::Spotlight {
            scope_window_chip,
            scope_desktop_chip,
            shape_circle_chip,
            shape_ruler_chip,
            shape_cutout_chip,
            radius_label_client,
            radius_value_client,
            radius_track_client,
            dim_label_client,
            dim_value_client,
            dim_track_client,
            ..
        } => {
            draw_chip_button(
                rt,
                *scope_window_chip,
                "单窗",
                state.spotlight_scope == SpotlightScope::Window,
                hovered_discrete
                    == Some(SubPanelDiscreteControl::SpotlightItem(
                        SpotlightSubPanelItem::ScopeWindow,
                    )),
                layout.dpi,
                label_format,
                &hover_brush,
                &active_brush,
                &fg_brush,
                &active_fg_brush,
                &border_brush,
            );
            draw_chip_button(
                rt,
                *scope_desktop_chip,
                "全桌面",
                state.spotlight_scope == SpotlightScope::Desktop,
                hovered_discrete
                    == Some(SubPanelDiscreteControl::SpotlightItem(
                        SpotlightSubPanelItem::ScopeDesktop,
                    )),
                layout.dpi,
                label_format,
                &hover_brush,
                &active_brush,
                &fg_brush,
                &active_fg_brush,
                &border_brush,
            );
            draw_chip_button(
                rt,
                *shape_circle_chip,
                "圆形",
                state.spotlight_shape == SpotlightShape::Circle,
                hovered_discrete
                    == Some(SubPanelDiscreteControl::SpotlightItem(
                        SpotlightSubPanelItem::ShapeCircle,
                    )),
                layout.dpi,
                label_format,
                &hover_brush,
                &active_brush,
                &fg_brush,
                &active_fg_brush,
                &border_brush,
            );
            draw_chip_button(
                rt,
                *shape_ruler_chip,
                "阅读尺",
                state.spotlight_shape == SpotlightShape::ReadingRuler,
                hovered_discrete
                    == Some(SubPanelDiscreteControl::SpotlightItem(
                        SpotlightSubPanelItem::ShapeReadingRuler,
                    )),
                layout.dpi,
                label_format,
                &hover_brush,
                &active_brush,
                &fg_brush,
                &active_fg_brush,
                &border_brush,
            );
            draw_chip_button(
                rt,
                *shape_cutout_chip,
                "压暗周边",
                matches!(
                    state.spotlight_shape,
                    SpotlightShape::WindowCutout | SpotlightShape::AutoDimInactive
                ),
                hovered_discrete
                    == Some(SubPanelDiscreteControl::SpotlightItem(
                        SpotlightSubPanelItem::ShapeWindowCutout,
                    )),
                layout.dpi,
                label_format,
                &hover_brush,
                &active_brush,
                &fg_brush,
                &active_fg_brush,
                &border_brush,
            );

            let radius_clamped = state.spotlight_circle_radius_px.clamp(
                SPOTLIGHT_CIRCLE_RADIUS_MIN_PX,
                SPOTLIGHT_CIRCLE_RADIUS_MAX_PX,
            );
            let radius_label = format!("{radius_clamped} px");
            let radius_ratio = ((radius_clamped - SPOTLIGHT_CIRCLE_RADIUS_MIN_PX) as f32)
                / ((SPOTLIGHT_CIRCLE_RADIUS_MAX_PX - SPOTLIGHT_CIRCLE_RADIUS_MIN_PX) as f32);
            draw_text_line(
                rt,
                "圆形半径",
                label_format,
                to_d2d_rect(*radius_label_client),
                &muted_brush,
            );
            draw_text_line(
                rt,
                &radius_label,
                value_format,
                to_d2d_rect(*radius_value_client),
                &fg_brush,
            );
            draw_slider_control(
                rt,
                *radius_track_client,
                radius_ratio,
                layout.dpi,
                &track_bg_brush,
                &track_fill_brush,
                &thumb_brush,
                &border_brush,
            );

            let dim_clamped = state.spotlight_dim_opacity_percent.clamp(
                SPOTLIGHT_DIM_OPACITY_MIN_PERCENT,
                SPOTLIGHT_DIM_OPACITY_MAX_PERCENT,
            );
            let dim_label = format!("{dim_clamped}%");
            let dim_ratio = f32::from(dim_clamped - SPOTLIGHT_DIM_OPACITY_MIN_PERCENT)
                / f32::from(SPOTLIGHT_DIM_OPACITY_MAX_PERCENT - SPOTLIGHT_DIM_OPACITY_MIN_PERCENT);
            draw_text_line(
                rt,
                "压暗浓度",
                label_format,
                to_d2d_rect(*dim_label_client),
                &muted_brush,
            );
            draw_text_line(
                rt,
                &dim_label,
                value_format,
                to_d2d_rect(*dim_value_client),
                &fg_brush,
            );
            draw_slider_control(
                rt,
                *dim_track_client,
                dim_ratio,
                layout.dpi,
                &track_bg_brush,
                &track_fill_brush,
                &thumb_brush,
                &border_brush,
            );
        }
    }

    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_slider_control(
    rt: &ID2D1DCRenderTarget,
    track: RectI32,
    ratio: f32,
    dpi: u32,
    track_bg: &ID2D1SolidColorBrush,
    track_fill: &ID2D1SolidColorBrush,
    thumb_fill: &ID2D1SolidColorBrush,
    border_brush: &ID2D1SolidColorBrush,
) {
    let clamped = if ratio.is_finite() {
        ratio.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let track_f = to_d2d_rect(track);
    let track_r = (track.height() as f32) * 0.5;
    let bg_rr = D2D1_ROUNDED_RECT {
        rect: track_f,
        radiusX: track_r,
        radiusY: track_r,
    };

    let thumb_x = track_f.left + (track_f.right - track_f.left) * clamped;
    let thumb_y = (track_f.top + track_f.bottom) * 0.5;
    let fill_rr = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left: track_f.left,
            top: track_f.top,
            right: thumb_x.max(track_f.left + 1.0),
            bottom: track_f.bottom,
        },
        radiusX: track_r,
        radiusY: track_r,
    };

    let thumb_r = scale_dip_to_px_f32(6.5, dpi).max(4.5);
    let thumb_ellipse = D2D1_ELLIPSE {
        point: pt2f(thumb_x, thumb_y),
        radiusX: thumb_r,
        radiusY: thumb_r,
    };

    unsafe {
        rt.FillRoundedRectangle(&bg_rr, track_bg);
        rt.FillRoundedRectangle(&fill_rr, track_fill);
        rt.FillEllipse(&thumb_ellipse, thumb_fill);
        rt.DrawEllipse(&thumb_ellipse, border_brush, 1.0, None);
    }
}

pub(super) fn draw_checkbox_indicator(
    rt: &ID2D1DCRenderTarget,
    box_rect: RectI32,
    checked: bool,
    dpi: u32,
    active_brush: &ID2D1SolidColorBrush,
    border_brush: &ID2D1SolidColorBrush,
    check_brush: &ID2D1SolidColorBrush,
) {
    let s = |dip: f32| scale_dip_to_px_f32(dip, dpi);
    let box_f = to_d2d_rect(box_rect);
    let rr = D2D1_ROUNDED_RECT {
        rect: box_f,
        radiusX: s(3.5),
        radiusY: s(3.5),
    };

    if checked {
        let w = box_f.right - box_f.left;
        let h = box_f.bottom - box_f.top;
        let p0 = pt2f(box_f.left + w * 0.22, box_f.top + h * 0.52);
        let p1 = pt2f(box_f.left + w * 0.44, box_f.top + h * 0.74);
        let p2 = pt2f(box_f.left + w * 0.78, box_f.top + h * 0.28);
        let stroke = s(1.6).max(1.2);
        unsafe {
            rt.FillRoundedRectangle(&rr, active_brush);
            rt.DrawLine(p0, p1, check_brush, stroke, None);
            rt.DrawLine(p1, p2, check_brush, stroke, None);
        }
    } else {
        unsafe {
            rt.DrawRoundedRectangle(&rr, border_brush, s(1.2).max(1.0), None);
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_pip_action_row(
    rt: &ID2D1DCRenderTarget,
    row_rect: RectI32,
    label: &str,
    active_highlight: bool,
    hovered: bool,
    trailing_checkbox: Option<bool>,
    dpi: u32,
    label_format: &windows::Win32::Graphics::DirectWrite::IDWriteTextFormat,
    hover_brush: &ID2D1SolidColorBrush,
    active_brush: &ID2D1SolidColorBrush,
    fg_brush: &ID2D1SolidColorBrush,
    active_fg_brush: &ID2D1SolidColorBrush,
    border_brush: &ID2D1SolidColorBrush,
) {
    let s = |dip: f32| scale_dip_to_px_f32(dip, dpi);
    let row_rr = D2D1_ROUNDED_RECT {
        rect: to_d2d_rect(row_rect),
        radiusX: s(7.0),
        radiusY: s(7.0),
    };

    if active_highlight {
        unsafe {
            rt.FillRoundedRectangle(&row_rr, active_brush);
        }
    } else if hovered {
        unsafe {
            rt.FillRoundedRectangle(&row_rr, hover_brush);
        }
    }

    let text_brush = if active_highlight {
        active_fg_brush
    } else {
        fg_brush
    };

    let right_pad = if trailing_checkbox.is_some() {
        s(28.0)
    } else {
        s(10.0)
    };
    let text_rect = D2D_RECT_F {
        left: row_rect.left as f32 + s(10.0),
        top: row_rect.top as f32,
        right: (row_rect.right as f32 - right_pad).max(row_rect.left as f32 + s(12.0)),
        bottom: row_rect.bottom as f32,
    };
    draw_text_line(rt, label, label_format, text_rect, text_brush);

    if let Some(checked) = trailing_checkbox {
        let box_sz = scale_dip_to_px(14.0, dpi).max(10);
        let box_right = row_rect.right.saturating_sub(scale_dip_to_px(10.0, dpi));
        let box_left = box_right.saturating_sub(box_sz);
        let box_top = row_rect
            .top
            .saturating_add((row_rect.height() - box_sz) / 2);
        let box_rect = RectI32::new(box_left, box_top, box_right, box_top.saturating_add(box_sz));
        draw_checkbox_indicator(
            rt,
            box_rect,
            checked,
            dpi,
            active_brush,
            border_brush,
            active_fg_brush,
        );
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_chip_button(
    rt: &ID2D1DCRenderTarget,
    chip_rect: RectI32,
    label: &str,
    active: bool,
    hovered: bool,
    dpi: u32,
    label_format: &windows::Win32::Graphics::DirectWrite::IDWriteTextFormat,
    hover_brush: &ID2D1SolidColorBrush,
    active_brush: &ID2D1SolidColorBrush,
    fg_brush: &ID2D1SolidColorBrush,
    active_fg_brush: &ID2D1SolidColorBrush,
    border_brush: &ID2D1SolidColorBrush,
) {
    let s = |dip: f32| scale_dip_to_px_f32(dip, dpi);
    let rr = D2D1_ROUNDED_RECT {
        rect: to_d2d_rect(chip_rect),
        radiusX: s(6.0),
        radiusY: s(6.0),
    };
    if active {
        unsafe {
            rt.FillRoundedRectangle(&rr, active_brush);
        }
    } else if hovered {
        unsafe {
            rt.FillRoundedRectangle(&rr, hover_brush);
            rt.DrawRoundedRectangle(&rr, border_brush, 1.0, None);
        }
    } else {
        unsafe {
            rt.DrawRoundedRectangle(&rr, border_brush, 1.0, None);
        }
    }

    let text_brush = if active { active_fg_brush } else { fg_brush };
    let text_rect = D2D_RECT_F {
        left: chip_rect.left as f32 + s(6.0),
        top: chip_rect.top as f32,
        right: (chip_rect.right as f32 - s(4.0)).max(chip_rect.left as f32 + s(8.0)),
        bottom: chip_rect.bottom as f32,
    };
    draw_text_line(rt, label, label_format, text_rect, text_brush);
}

