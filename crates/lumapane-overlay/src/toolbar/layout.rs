use lumapane_core::{
    RectI32, ToolbarButtonId, ToolbarTriggerMode, OPACITY_MAX_PERCENT, OPACITY_MIN_PERCENT,
};
use lumapane_win32::scale_dip_to_px;

use crate::d2d::PixelSize;

use super::probe::clamp_position_to_work_area;
use super::types::*;

pub(super) fn smooth_cue_x(current: f32, target: f32, dt_ms: u64) -> f32 {
    let diff = target - current;
    if diff.abs() <= 0.75 || dt_ms >= 100 {
        return target;
    }
    if dt_ms == 0 {
        return current;
    }
    let alpha = 1.0 - (-(dt_ms as f32) / CUE_SMOOTH_TAU_MS).exp();
    let next = current + diff * alpha;
    if (target - next).abs() <= 0.75 {
        target
    } else {
        next
    }
}

pub(super) fn compute_clickable_cue_rect(
    target_bounds: RectI32,
    trigger_zone: RectI32,
    work_rect: RectI32,
    cursor_x: i32,
    is_maximized: bool,
    dpi: u32,
) -> RectI32 {
    let w = scale_dip_to_px(TOP_EDGE_CUE_WIDTH_DIP, dpi).max(28);
    let h = scale_dip_to_px(TOP_EDGE_CUE_HEIGHT_DIP, dpi).max(14);
    let min_x = trigger_zone.left;
    let max_x = trigger_zone.right.saturating_sub(w).max(min_x);
    let raw_x = cursor_x.saturating_sub(w / 2).clamp(min_x, max_x);
    let raw_y = if is_maximized {
        target_bounds.top
    } else {
        target_bounds
            .top
            .saturating_add(scale_dip_to_px(TOP_EDGE_CUE_RESIZE_CLEARANCE_DIP, dpi).max(3))
    };
    let (sx, sy) = clamp_position_to_work_area(raw_x, raw_y, w, h, work_rect);
    RectI32::new(sx, sy, sx.saturating_add(w), sy.saturating_add(h))
}

pub(super) fn compute_capsule_layout(
    target_bounds: RectI32,
    trigger_zone: RectI32,
    work_rect: RectI32,
    dpi: u32,
    mode: ToolbarTriggerMode,
    top_edge_anchor: Option<(i32, i32)>,
    visible_buttons: &[ToolbarButtonId],
) -> CapsuleLayout {
    let pad_x = scale_dip_to_px(8.0, dpi).max(2);
    let pad_y = scale_dip_to_px(5.0, dpi).max(2);
    let gap = scale_dip_to_px(4.0, dpi).max(1);
    let btn_h = scale_dip_to_px(30.0, dpi).max(16);
    let std_btn_w = scale_dip_to_px(34.0, dpi).max(18);
    let opacity_btn_w = scale_dip_to_px(58.0, dpi).max(32);

    let mut cur_x = pad_x;
    let mut client_rects = Vec::with_capacity(visible_buttons.len());
    for (idx, &btn) in visible_buttons.iter().enumerate() {
        if idx > 0 {
            cur_x = cur_x.saturating_add(gap);
        }
        let w = if btn == ToolbarButtonId::Opacity {
            opacity_btn_w
        } else {
            std_btn_w
        };
        let rect = RectI32::new(
            cur_x,
            pad_y,
            cur_x.saturating_add(w),
            pad_y.saturating_add(btn_h),
        );
        client_rects.push((btn, rect));
        cur_x = cur_x.saturating_add(w);
    }

    let total_w = cur_x.saturating_add(pad_x).max(1);
    let total_h = pad_y.saturating_add(btn_h).saturating_add(pad_y).max(1);

    let (raw_x, raw_y) = match mode {
        ToolbarTriggerMode::TopEdgeClick | ToolbarTriggerMode::CenterArrow => {
            let (anchor_cx, top_y) = top_edge_anchor.unwrap_or_else(|| {
                (
                    target_bounds.left.saturating_add(target_bounds.width() / 2),
                    target_bounds.top.saturating_add(scale_dip_to_px(
                        TOP_EDGE_CUE_RESIZE_CLEARANCE_DIP
                            + TOP_EDGE_CUE_HEIGHT_DIP
                            + TOP_EDGE_CAPSULE_GAP_DIP,
                        dpi,
                    )),
                )
            });
            (anchor_cx.saturating_sub(total_w / 2), top_y)
        }
        ToolbarTriggerMode::MinimizeButton => (
            trigger_zone.right.saturating_sub(total_w),
            trigger_zone
                .bottom
                .saturating_add(scale_dip_to_px(MINIMIZE_CAPSULE_GAP_DIP, dpi).max(2)),
        ),
    };
    let (screen_x, screen_y) =
        clamp_position_to_work_area(raw_x, raw_y, total_w, total_h, work_rect);

    let screen_rect = RectI32::new(
        screen_x,
        screen_y,
        screen_x.saturating_add(total_w),
        screen_y.saturating_add(total_h),
    );
    let size = PixelSize::new_clamped(total_w as u32, total_h as u32);

    let buttons = client_rects
        .into_iter()
        .map(|(id, client_rect)| ButtonSlot {
            id,
            client_rect,
            screen_rect: RectI32::new(
                screen_x.saturating_add(client_rect.left),
                screen_y.saturating_add(client_rect.top),
                screen_x.saturating_add(client_rect.right),
                screen_y.saturating_add(client_rect.bottom),
            ),
        })
        .collect();

    CapsuleLayout {
        dpi,
        screen_rect,
        size,
        buttons,
    }
}

pub(super) fn compute_subpanel_layout(
    kind: ToolbarSubPanelKind,
    capsule_rect: RectI32,
    anchor_button_rect: RectI32,
    work_rect: RectI32,
    dpi: u32,
) -> SubPanelLayout {
    let (width, height, controls) = match kind {
        ToolbarSubPanelKind::Opacity => {
            let w = scale_dip_to_px(216.0, dpi).max(120);
            let h = scale_dip_to_px(76.0, dpi).max(56);
            let slider_hit_client = RectI32::new(
                scale_dip_to_px(10.0, dpi),
                scale_dip_to_px(8.0, dpi),
                w.saturating_sub(scale_dip_to_px(50.0, dpi)),
                scale_dip_to_px(40.0, dpi),
            );
            let track_client = RectI32::new(
                scale_dip_to_px(16.0, dpi),
                scale_dip_to_px(21.0, dpi),
                w.saturating_sub(scale_dip_to_px(54.0, dpi)),
                scale_dip_to_px(27.0, dpi),
            );
            let readout_client = RectI32::new(
                w.saturating_sub(scale_dip_to_px(50.0, dpi)),
                scale_dip_to_px(8.0, dpi),
                w.saturating_sub(scale_dip_to_px(12.0, dpi)),
                scale_dip_to_px(40.0, dpi),
            );
            let checkbox_row_client = RectI32::new(
                scale_dip_to_px(8.0, dpi),
                scale_dip_to_px(42.0, dpi),
                w.saturating_sub(scale_dip_to_px(8.0, dpi)),
                h.saturating_sub(scale_dip_to_px(6.0, dpi)),
            );
            let box_size = scale_dip_to_px(14.0, dpi).max(10);
            let box_top = checkbox_row_client
                .top
                .saturating_add((checkbox_row_client.height() - box_size) / 2);
            let box_left = scale_dip_to_px(16.0, dpi);
            let checkbox_box_client = RectI32::new(
                box_left,
                box_top,
                box_left.saturating_add(box_size),
                box_top.saturating_add(box_size),
            );
            (
                w,
                h,
                SubPanelControls::Opacity {
                    slider_hit_client,
                    track_client,
                    readout_client,
                    checkbox_row_client,
                    checkbox_box_client,
                },
            )
        }
        ToolbarSubPanelKind::Pip => {
            let w = scale_dip_to_px(168.0, dpi).max(110);
            let h = scale_dip_to_px(106.0, dpi).max(78);
            let pad_x = scale_dip_to_px(8.0, dpi);
            let row_h = scale_dip_to_px(28.0, dpi).max(20);
            let gap_y = scale_dip_to_px(3.0, dpi).max(1);
            let y0 = scale_dip_to_px(8.0, dpi);
            let y1 = y0.saturating_add(row_h).saturating_add(gap_y);
            let y2 = y1.saturating_add(row_h).saturating_add(gap_y);
            (
                w,
                h,
                SubPanelControls::Pip {
                    crop_row_client: RectI32::new(
                        pad_x,
                        y0,
                        w.saturating_sub(pad_x),
                        y0.saturating_add(row_h),
                    ),
                    interact_row_client: RectI32::new(
                        pad_x,
                        y1,
                        w.saturating_sub(pad_x),
                        y1.saturating_add(row_h),
                    ),
                    hide_orig_row_client: RectI32::new(
                        pad_x,
                        y2,
                        w.saturating_sub(pad_x),
                        y2.saturating_add(row_h),
                    ),
                },
            )
        }
        ToolbarSubPanelKind::Filters => {
            let w = scale_dip_to_px(228.0, dpi).max(140);
            let h = scale_dip_to_px(194.0, dpi).max(142);
            let pad_x = scale_dip_to_px(10.0, dpi);
            let gap_x = scale_dip_to_px(6.0, dpi);
            let chip_w = ((w - pad_x * 2 - gap_x).max(40)) / 2;
            let chip_h = scale_dip_to_px(26.0, dpi).max(18);
            let y0 = scale_dip_to_px(10.0, dpi);
            let y1 = y0.saturating_add(chip_h).saturating_add(scale_dip_to_px(5.0, dpi));
            let col1_x = pad_x.saturating_add(chip_w).saturating_add(gap_x);

            let smart_dark_chip = RectI32::new(pad_x, y0, pad_x.saturating_add(chip_w), y0.saturating_add(chip_h));
            let monochrome_chip = RectI32::new(col1_x, y0, col1_x.saturating_add(chip_w), y0.saturating_add(chip_h));
            let paper_tint_chip = RectI32::new(pad_x, y1, pad_x.saturating_add(chip_w), y1.saturating_add(chip_h));
            let dimmer_chip = RectI32::new(col1_x, y1, col1_x.saturating_add(chip_w), y1.saturating_add(chip_h));

            let acrylic_y = y1.saturating_add(chip_h).saturating_add(scale_dip_to_px(7.0, dpi));
            let acrylic_h = scale_dip_to_px(26.0, dpi).max(18);
            let acrylic_row = RectI32::new(pad_x, acrylic_y, w.saturating_sub(pad_x), acrylic_y.saturating_add(acrylic_h));

            let slider_label_top = acrylic_y.saturating_add(acrylic_h).saturating_add(scale_dip_to_px(6.0, dpi));
            let slider_label_client = RectI32::new(
                scale_dip_to_px(12.0, dpi),
                slider_label_top,
                w / 2 + scale_dip_to_px(20.0, dpi),
                slider_label_top.saturating_add(scale_dip_to_px(16.0, dpi)),
            );
            let slider_value_client = RectI32::new(
                w / 2,
                slider_label_top,
                w.saturating_sub(scale_dip_to_px(12.0, dpi)),
                slider_label_top.saturating_add(scale_dip_to_px(16.0, dpi)),
            );
            let track_top = slider_label_top.saturating_add(scale_dip_to_px(22.0, dpi));
            let track_client = RectI32::new(
                scale_dip_to_px(16.0, dpi),
                track_top,
                w.saturating_sub(scale_dip_to_px(16.0, dpi)),
                track_top.saturating_add(scale_dip_to_px(6.0, dpi)),
            );
            let slider_hit_client = RectI32::new(
                scale_dip_to_px(10.0, dpi),
                slider_label_top.saturating_add(scale_dip_to_px(12.0, dpi)),
                w.saturating_sub(scale_dip_to_px(10.0, dpi)),
                track_top.saturating_add(scale_dip_to_px(14.0, dpi)),
            );

            let blur_label_top = track_top.saturating_add(scale_dip_to_px(14.0, dpi));
            let blur_label_client = RectI32::new(
                scale_dip_to_px(12.0, dpi),
                blur_label_top,
                w / 2 + scale_dip_to_px(20.0, dpi),
                blur_label_top.saturating_add(scale_dip_to_px(16.0, dpi)),
            );
            let blur_value_client = RectI32::new(
                w / 2,
                blur_label_top,
                w.saturating_sub(scale_dip_to_px(12.0, dpi)),
                blur_label_top.saturating_add(scale_dip_to_px(16.0, dpi)),
            );
            let blur_track_top = blur_label_top.saturating_add(scale_dip_to_px(22.0, dpi));
            let blur_track_client = RectI32::new(
                scale_dip_to_px(16.0, dpi),
                blur_track_top,
                w.saturating_sub(scale_dip_to_px(16.0, dpi)),
                blur_track_top.saturating_add(scale_dip_to_px(6.0, dpi)),
            );
            let blur_hit_client = RectI32::new(
                scale_dip_to_px(10.0, dpi),
                blur_label_top.saturating_add(scale_dip_to_px(12.0, dpi)),
                w.saturating_sub(scale_dip_to_px(10.0, dpi)),
                h.saturating_sub(scale_dip_to_px(4.0, dpi)),
            );
            (
                w,
                h,
                SubPanelControls::Filters {
                    smart_dark_chip,
                    monochrome_chip,
                    paper_tint_chip,
                    dimmer_chip,
                    acrylic_row,
                    slider_label_client,
                    slider_value_client,
                    slider_hit_client,
                    track_client,
                    blur_label_client,
                    blur_value_client,
                    blur_hit_client,
                    blur_track_client,
                },
            )
        }
        ToolbarSubPanelKind::Spotlight => {
            let w = scale_dip_to_px(258.0, dpi).max(168);
            let h = scale_dip_to_px(152.0, dpi).max(115);
            let pad_x = scale_dip_to_px(10.0, dpi);
            let gap_x = scale_dip_to_px(5.0, dpi);
            let chip_h = scale_dip_to_px(24.0, dpi).max(18);
            let y0 = scale_dip_to_px(10.0, dpi);

            let scope_w = ((w - pad_x * 2 - gap_x).max(40)) / 2;
            let scope_col1 = pad_x.saturating_add(scope_w).saturating_add(gap_x);
            let scope_window_chip = RectI32::new(pad_x, y0, pad_x.saturating_add(scope_w), y0.saturating_add(chip_h));
            let scope_desktop_chip = RectI32::new(scope_col1, y0, scope_col1.saturating_add(scope_w), y0.saturating_add(chip_h));

            let y1 = y0.saturating_add(chip_h).saturating_add(scale_dip_to_px(6.0, dpi));
            let shape_w = ((w - pad_x * 2 - gap_x * 2).max(48)) / 3;
            let shape_c1 = pad_x.saturating_add(shape_w).saturating_add(gap_x);
            let shape_c2 = shape_c1.saturating_add(shape_w).saturating_add(gap_x);
            let shape_circle_chip = RectI32::new(pad_x, y1, pad_x.saturating_add(shape_w), y1.saturating_add(chip_h));
            let shape_ruler_chip = RectI32::new(shape_c1, y1, shape_c1.saturating_add(shape_w), y1.saturating_add(chip_h));
            let shape_cutout_chip = RectI32::new(shape_c2, y1, w.saturating_sub(pad_x), y1.saturating_add(chip_h));

            let rad_lbl_top = y1.saturating_add(chip_h).saturating_add(scale_dip_to_px(8.0, dpi));
            let radius_label_client = RectI32::new(
                scale_dip_to_px(12.0, dpi),
                rad_lbl_top,
                w / 2 + scale_dip_to_px(16.0, dpi),
                rad_lbl_top.saturating_add(scale_dip_to_px(16.0, dpi)),
            );
            let radius_value_client = RectI32::new(
                w / 2,
                rad_lbl_top,
                w.saturating_sub(scale_dip_to_px(12.0, dpi)),
                rad_lbl_top.saturating_add(scale_dip_to_px(16.0, dpi)),
            );
            let rad_track_top = rad_lbl_top.saturating_add(scale_dip_to_px(21.0, dpi));
            let radius_track_client = RectI32::new(
                scale_dip_to_px(16.0, dpi),
                rad_track_top,
                w.saturating_sub(scale_dip_to_px(16.0, dpi)),
                rad_track_top.saturating_add(scale_dip_to_px(6.0, dpi)),
            );
            let radius_hit_client = RectI32::new(
                scale_dip_to_px(10.0, dpi),
                rad_lbl_top.saturating_add(scale_dip_to_px(12.0, dpi)),
                w.saturating_sub(scale_dip_to_px(10.0, dpi)),
                rad_track_top.saturating_add(scale_dip_to_px(13.0, dpi)),
            );

            let dim_lbl_top = rad_track_top.saturating_add(scale_dip_to_px(15.0, dpi));
            let dim_label_client = RectI32::new(
                scale_dip_to_px(12.0, dpi),
                dim_lbl_top,
                w / 2 + scale_dip_to_px(16.0, dpi),
                dim_lbl_top.saturating_add(scale_dip_to_px(16.0, dpi)),
            );
            let dim_value_client = RectI32::new(
                w / 2,
                dim_lbl_top,
                w.saturating_sub(scale_dip_to_px(12.0, dpi)),
                dim_lbl_top.saturating_add(scale_dip_to_px(16.0, dpi)),
            );
            let dim_track_top = dim_lbl_top.saturating_add(scale_dip_to_px(21.0, dpi));
            let dim_track_client = RectI32::new(
                scale_dip_to_px(16.0, dpi),
                dim_track_top,
                w.saturating_sub(scale_dip_to_px(16.0, dpi)),
                dim_track_top.saturating_add(scale_dip_to_px(6.0, dpi)),
            );
            let dim_hit_client = RectI32::new(
                scale_dip_to_px(10.0, dpi),
                dim_lbl_top.saturating_add(scale_dip_to_px(12.0, dpi)),
                w.saturating_sub(scale_dip_to_px(10.0, dpi)),
                h.saturating_sub(scale_dip_to_px(4.0, dpi)),
            );

            (
                w,
                h,
                SubPanelControls::Spotlight {
                    scope_window_chip,
                    scope_desktop_chip,
                    shape_circle_chip,
                    shape_ruler_chip,
                    shape_cutout_chip,
                    radius_label_client,
                    radius_value_client,
                    radius_hit_client,
                    radius_track_client,
                    dim_label_client,
                    dim_value_client,
                    dim_hit_client,
                    dim_track_client,
                },
            )
        }
    };

    let anchor_cx = anchor_button_rect
        .left
        .saturating_add(anchor_button_rect.width() / 2);
    let raw_x = anchor_cx.saturating_sub(width / 2);
    let gap_px = scale_dip_to_px(SUBPANEL_GAP_DIP, dpi).max(2);
    let raw_y = capsule_rect.bottom.saturating_add(gap_px);
    let (screen_x, screen_y) = clamp_position_to_work_area(raw_x, raw_y, width, height, work_rect);

    SubPanelLayout {
        kind,
        dpi,
        screen_rect: RectI32::new(
            screen_x,
            screen_y,
            screen_x.saturating_add(width),
            screen_y.saturating_add(height),
        ),
        size: PixelSize::new_clamped(width as u32, height as u32),
        controls,
    }
}

#[must_use]
pub(super) fn map_x_to_opacity_percent(x: i32, track_left: i32, track_right: i32) -> u8 {
    let span = track_right.saturating_sub(track_left).max(1) as f32;
    let ratio = (x.saturating_sub(track_left) as f32 / span).clamp(0.0, 1.0);
    let min_f = f32::from(OPACITY_MIN_PERCENT);
    let max_f = f32::from(OPACITY_MAX_PERCENT);
    (min_f + ratio * (max_f - min_f))
        .round()
        .clamp(min_f, max_f) as u8
}

#[must_use]
pub(super) fn map_x_to_u8_range(x: i32, track_left: i32, track_right: i32, min: u8, max: u8) -> u8 {
    let span = track_right.saturating_sub(track_left).max(1) as f32;
    let ratio = (x.saturating_sub(track_left) as f32 / span).clamp(0.0, 1.0);
    let lo = f32::from(min);
    let hi = f32::from(max.max(min));
    (lo + ratio * (hi - lo)).round().clamp(lo, hi) as u8
}

#[must_use]
pub(super) fn map_x_to_u32_range(x: i32, track_left: i32, track_right: i32, min: u32, max: u32) -> u32 {
    let span = track_right.saturating_sub(track_left).max(1) as f32;
    let ratio = (x.saturating_sub(track_left) as f32 / span).clamp(0.0, 1.0);
    let lo = min as f32;
    let hi = max.max(min) as f32;
    (lo + ratio * (hi - lo)).round().clamp(lo, hi) as u32
}

#[must_use]
pub(super) fn step_opacity_percent_by_wheel(current: u8, delta: i16) -> u8 {
    if delta == 0 {
        return current.clamp(OPACITY_MIN_PERCENT, OPACITY_MAX_PERCENT);
    }
    let steps = if delta > 0 {
        (i32::from(delta) / 120).max(1)
    } else {
        (i32::from(delta) / 120).min(-1)
    };
    (i32::from(current) + steps * 5)
        .clamp(i32::from(OPACITY_MIN_PERCENT), i32::from(OPACITY_MAX_PERCENT)) as u8
}

