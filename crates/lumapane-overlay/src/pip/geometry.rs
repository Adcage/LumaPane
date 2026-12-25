
use lumapane_core::{
    HwndId, NormalizedCropRect, RectI32,
};
use lumapane_win32::{
    get_monitor_bounds_for_hwnd, get_virtual_screen_bounds, scale_dip_to_px, BASE_DPI,
};

use crate::d2d::PixelSize;


use super::types::*;

/// Computes a validated physical-pixel source crop rectangle (`>= 1x1`) clamped within
/// `[0..source_w, 0..source_h]`.
#[must_use]
pub fn compute_crop_pixel_rect(
    source_w: i32,
    source_h: i32,
    crop_rect: Option<NormalizedCropRect>,
) -> RectI32 {
    let sw = source_w.max(1);
    let sh = source_h.max(1);

    let Some(crop) = crop_rect else {
        return RectI32::new(0, 0, sw, sh);
    };

    let nx = if crop.x.is_finite() {
        crop.x.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let ny = if crop.y.is_finite() {
        crop.y.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let nw = if crop.width.is_finite() && crop.width > 0.0 {
        crop.width.clamp(0.0, 1.0 - nx)
    } else {
        (1.0 - nx).max(0.0)
    };
    let nh = if crop.height.is_finite() && crop.height > 0.0 {
        crop.height.clamp(0.0, 1.0 - ny)
    } else {
        (1.0 - ny).max(0.0)
    };

    let sw_f = sw as f32;
    let sh_f = sh as f32;

    let left = ((nx * sw_f).round() as i32).clamp(0, sw - 1);
    let top = ((ny * sh_f).round() as i32).clamp(0, sh - 1);
    let right = (((nx + nw) * sw_f).round() as i32).clamp(left + 1, sw);
    let bottom = (((ny + nh) * sh_f).round() as i32).clamp(top + 1, sh);

    RectI32::new(left, top, right, bottom)
}

/// Hit-tests client coordinates `(client_x, client_y)` against the four `14dp x 14dp` corners
/// of a [`PipHostWindow`].
#[must_use]
pub fn hit_test_pip_corner(
    client_w: i32,
    client_h: i32,
    client_x: i32,
    client_y: i32,
    dpi: u32,
) -> Option<PipCorner> {
    if client_w <= 0
        || client_h <= 0
        || client_x < 0
        || client_y < 0
        || client_x >= client_w
        || client_y >= client_h
    {
        return None;
    }

    let zone = scale_dip_to_px(PIP_CORNER_HIT_SIZE_DIP, dpi)
        .max(4)
        .min((client_w / 3).max(4))
        .min((client_h / 3).max(4));

    let in_left = client_x < zone;
    let in_right = client_x >= client_w.saturating_sub(zone);
    let in_top = client_y < zone;
    let in_bottom = client_y >= client_h.saturating_sub(zone);

    match (in_left, in_right, in_top, in_bottom) {
        (true, _, true, _) => Some(PipCorner::TopLeft),
        (_, true, true, _) => Some(PipCorner::TopRight),
        (true, _, _, true) => Some(PipCorner::BottomLeft),
        (_, true, _, true) => Some(PipCorner::BottomRight),
        _ => None,
    }
}

/// Computes an aspect-ratio-locked rectangle when dragging `corner` to `(corner_screen_x, corner_screen_y)`
/// while keeping the opposite corner strictly anchored.
#[must_use]
pub fn compute_aspect_locked_corner_resize(
    start_rect: RectI32,
    corner: PipCorner,
    corner_screen_x: i32,
    corner_screen_y: i32,
    aspect_ratio: f32,
    min_width: i32,
    max_width: i32,
) -> RectI32 {
    let safe_aspect = sanitize_aspect_ratio(aspect_ratio);
    let lo_w = min_width.max(1);
    let hi_w = max_width.max(lo_w);
    let start_w = start_rect.width().max(1) as f32;

    let (anchor_x, anchor_y, span_x, span_y) = match corner {
        PipCorner::BottomRight => (
            start_rect.left,
            start_rect.top,
            corner_screen_x.saturating_sub(start_rect.left),
            corner_screen_y.saturating_sub(start_rect.top),
        ),
        PipCorner::BottomLeft => (
            start_rect.right,
            start_rect.top,
            start_rect.right.saturating_sub(corner_screen_x),
            corner_screen_y.saturating_sub(start_rect.top),
        ),
        PipCorner::TopRight => (
            start_rect.left,
            start_rect.bottom,
            corner_screen_x.saturating_sub(start_rect.left),
            start_rect.bottom.saturating_sub(corner_screen_y),
        ),
        PipCorner::TopLeft => (
            start_rect.right,
            start_rect.bottom,
            start_rect.right.saturating_sub(corner_screen_x),
            start_rect.bottom.saturating_sub(corner_screen_y),
        ),
    };

    let w_from_x = span_x as f32;
    let w_from_y = (span_y as f32) * safe_aspect;
    let chosen_w_f = if (w_from_x - start_w).abs() >= (w_from_y - start_w).abs() {
        w_from_x
    } else {
        w_from_y
    };

    let new_w = (chosen_w_f.round() as i32).clamp(lo_w, hi_w);
    let new_h = ((new_w as f32 / safe_aspect).round() as i32).max(1);

    match corner {
        PipCorner::BottomRight => RectI32::new(
            anchor_x,
            anchor_y,
            anchor_x.saturating_add(new_w),
            anchor_y.saturating_add(new_h),
        ),
        PipCorner::BottomLeft => RectI32::new(
            anchor_x.saturating_sub(new_w),
            anchor_y,
            anchor_x,
            anchor_y.saturating_add(new_h),
        ),
        PipCorner::TopRight => RectI32::new(
            anchor_x,
            anchor_y.saturating_sub(new_h),
            anchor_x.saturating_add(new_w),
            anchor_y,
        ),
        PipCorner::TopLeft => RectI32::new(
            anchor_x.saturating_sub(new_w),
            anchor_y.saturating_sub(new_h),
            anchor_x,
            anchor_y,
        ),
    }
}

/// Computes the temporarily expanded PiP rectangle around `base_rect` center for non-interact hover zoom,
/// preserving aspect ratio and clamping cleanly inside `work_rect`.
#[must_use]
pub fn compute_hover_zoom_rect(
    base_rect: RectI32,
    hover_zoom_scale: f32,
    work_rect: RectI32,
) -> RectI32 {
    let base_w = base_rect.width();
    let base_h = base_rect.height();
    if base_w <= 0 || base_h <= 0 || !hover_zoom_scale.is_finite() || hover_zoom_scale <= 1.01 {
        return base_rect;
    }

    let mut scale = hover_zoom_scale.clamp(1.0, 4.0);
    if work_rect.width() > 0 {
        scale = scale.min((work_rect.width() as f32) / (base_w as f32));
    }
    if work_rect.height() > 0 {
        scale = scale.min((work_rect.height() as f32) / (base_h as f32));
    }
    if scale <= 1.01 {
        return base_rect;
    }

    let zoomed_w = ((base_w as f32) * scale).round().max(1.0) as i32;
    let zoomed_h = ((base_h as f32) * scale).round().max(1.0) as i32;

    let center_x = base_rect.left.saturating_add(base_w / 2);
    let center_y = base_rect.top.saturating_add(base_h / 2);
    let raw_left = center_x.saturating_sub(zoomed_w / 2);
    let raw_top = center_y.saturating_sub(zoomed_h / 2);

    let (clamped_left, clamped_top) =
        clamp_rect_top_left(raw_left, raw_top, zoomed_w, zoomed_h, work_rect);

    RectI32::new(
        clamped_left,
        clamped_top,
        clamped_left.saturating_add(zoomed_w),
        clamped_top.saturating_add(zoomed_h),
    )
}

#[must_use]
pub(super) fn sanitize_aspect_ratio(aspect: f32) -> f32 {
    if aspect.is_finite() && aspect > 0.01 {
        aspect.clamp(0.05, 20.0)
    } else {
        16.0 / 9.0
    }
}

#[must_use]
pub(super) fn compute_pip_width_limits(dpi: u32, work_rect: RectI32) -> (i32, i32) {
    let min_w = scale_dip_to_px(PIP_MIN_WIDTH_DIP, dpi).max(64);
    let work_max = if work_rect.width() > 0 {
        ((work_rect.width() as f32) * PIP_WORK_AREA_MAX_WIDTH_RATIO).round() as i32
    } else {
        scale_dip_to_px(1200.0, dpi)
    };
    let max_w = work_max.max(min_w);
    (min_w, max_w)
}

#[must_use]
pub(super) fn compute_initial_pip_base_rect(
    source_bounds: RectI32,
    aspect_ratio: f32,
    dpi: u32,
    work_rect: RectI32,
    cascade_index: usize,
) -> RectI32 {
    let (hard_min_w, hard_max_w) = compute_pip_width_limits(dpi, work_rect);
    let default_min_w =
        scale_dip_to_px(PIP_DEFAULT_MIN_WIDTH_DIP, dpi).clamp(hard_min_w, hard_max_w);
    let default_max_w =
        scale_dip_to_px(PIP_DEFAULT_MAX_WIDTH_DIP, dpi).clamp(default_min_w, hard_max_w);

    let desired_w =
        ((source_bounds.width().max(1) as f32) * PIP_DEFAULT_WIDTH_RATIO).round() as i32;
    let mut pip_w = desired_w.clamp(default_min_w, default_max_w);
    let mut pip_h = ((pip_w as f32) / aspect_ratio).round().max(1.0) as i32;

    let max_h = (((work_rect.height().max(240) as f32) * PIP_WORK_AREA_MAX_HEIGHT_RATIO).round()
        as i32)
        .max(64);
    if pip_h > max_h {
        pip_h = max_h;
        pip_w = ((pip_h as f32) * aspect_ratio).round().max(1.0) as i32;
    }

    let margin = scale_dip_to_px(PIP_DOCK_MARGIN_DIP, dpi).max(8);
    let cascade_step = scale_dip_to_px(PIP_CASCADE_STEP_DIP, dpi).max(12);
    let slot = (cascade_index % 6) as i32;

    let raw_x = work_rect
        .right
        .saturating_sub(margin)
        .saturating_sub(pip_w)
        .saturating_sub(slot.saturating_mul(cascade_step));
    let raw_y = work_rect
        .bottom
        .saturating_sub(margin)
        .saturating_sub(pip_h)
        .saturating_sub(slot.saturating_mul(cascade_step));

    let (x, y) = clamp_rect_top_left(raw_x, raw_y, pip_w, pip_h, work_rect);
    RectI32::new(x, y, x.saturating_add(pip_w), y.saturating_add(pip_h))
}

#[must_use]
pub(super) const fn corner_point_of_rect(rect: RectI32, corner: PipCorner) -> (i32, i32) {
    match corner {
        PipCorner::TopLeft => (rect.left, rect.top),
        PipCorner::TopRight => (rect.right, rect.top),
        PipCorner::BottomLeft => (rect.left, rect.bottom),
        PipCorner::BottomRight => (rect.right, rect.bottom),
    }
}

#[must_use]
pub(super) fn query_work_rect_for_window(hwnd: HwndId) -> RectI32 {
    get_monitor_bounds_for_hwnd(hwnd)
        .map(|m| m.work_rect)
        .unwrap_or_else(|_| get_virtual_screen_bounds())
}

#[must_use]
pub(super) fn resolve_clamp_bounds_for_point(px: i32, py: i32, primary_work_rect: RectI32) -> RectI32 {
    if primary_work_rect.contains_point(px, py) {
        primary_work_rect
    } else {
        let vscreen = get_virtual_screen_bounds();
        if vscreen.width() > 0 && vscreen.height() > 0 {
            vscreen
        } else {
            primary_work_rect
        }
    }
}

#[must_use]
pub(super) fn clamp_rect_top_left(x: i32, y: i32, width: i32, height: i32, bounds: RectI32) -> (i32, i32) {
    if bounds.width() <= 0 || bounds.height() <= 0 {
        return (x, y);
    }
    let max_x = bounds.right.saturating_sub(width).max(bounds.left);
    let max_y = bounds.bottom.saturating_sub(height).max(bounds.top);
    (x.clamp(bounds.left, max_x), y.clamp(bounds.top, max_y))
}


#[must_use]
pub(super) fn compute_minibar_layout(pip_rect: RectI32, dpi: u32) -> MiniBarLayout {
    let effective_dpi = if dpi == 0 { BASE_DPI } else { dpi };
    let wide_enough = pip_rect.width() >= scale_dip_to_px(168.0, effective_dpi);

    let btn_w = scale_dip_to_px(if wide_enough { 22.0 } else { 20.0 }, effective_dpi).max(16);
    let btn_h = scale_dip_to_px(20.0, effective_dpi).max(16);
    let gap = scale_dip_to_px(if wide_enough { 3.0 } else { 2.0 }, effective_dpi).max(2);
    let pad_x = scale_dip_to_px(if wide_enough { 6.0 } else { 4.0 }, effective_dpi).max(3);
    let pad_y = scale_dip_to_px(4.0, effective_dpi).max(2);

    let total_w = pad_x * 2 + btn_w * 6 + gap * 5;
    let total_h = pad_y * 2 + btn_h;

    let mut button_client_rects = [RectI32::default(); 6];
    for (idx, slot) in button_client_rects.iter_mut().enumerate() {
        let bx = pad_x + (idx as i32) * (btn_w + gap);
        *slot = RectI32::new(bx, pad_y, bx + btn_w, pad_y + btn_h);
    }

    let center_x = pip_rect.left.saturating_add(pip_rect.width() / 2);
    let raw_x = center_x.saturating_sub(total_w / 2);
    let raw_y = pip_rect
        .top
        .saturating_add(scale_dip_to_px(PIP_MINIBAR_TOP_INSET_DIP, effective_dpi).max(2));

    let vscreen = get_virtual_screen_bounds();
    let (sx, sy) = clamp_rect_top_left(raw_x, raw_y, total_w, total_h, vscreen);

    MiniBarLayout {
        dpi: effective_dpi,
        size: PixelSize::new_clamped(total_w as u32, total_h as u32),
        screen_rect: RectI32::new(
            sx,
            sy,
            sx.saturating_add(total_w),
            sy.saturating_add(total_h),
        ),
        button_client_rects,
    }
}

#[must_use]
pub(super) fn hit_test_minibar_button(
    layout: &MiniBarLayout,
    client_x: i32,
    client_y: i32,
) -> Option<PipMiniBarButton> {
    PipMiniBarButton::ALL
        .into_iter()
        .find(|&btn| layout.button_client_rects[btn.index()].contains_point(client_x, client_y))
}

