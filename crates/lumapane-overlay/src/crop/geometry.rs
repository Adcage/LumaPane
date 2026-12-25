
use lumapane_core::{HwndId, NormalizedCropRect, RectI32};
use lumapane_win32::{
    hwnd_from_id,
    is_valid_window, scale_dip_to_px,
};
use windows::Win32::Foundation::LPARAM;
use windows::Win32::UI::WindowsAndMessaging::EnumChildWindows;

use crate::pip::compute_crop_pixel_rect;


use super::types::*;
use super::uia::{collect_uia_shallow_blocks, enum_child_windows_proc, ChildEnumContext};

pub(super) const fn rects_nearly_identical(a: RectI32, b: RectI32, tolerance_px: i32) -> bool {
    (a.left - b.left).abs() <= tolerance_px
        && (a.top - b.top).abs() <= tolerance_px
        && (a.right - b.right).abs() <= tolerance_px
        && (a.bottom - b.bottom).abs() <= tolerance_px
}

/// Filters, clamps, deduplicates (`<= 2px` edge tolerance), and sorts candidate visual blocks
/// ascending by area, discarding `< min_size_px` noise and `>= 97%` full-window wrappers.
#[must_use]
pub fn filter_and_sort_candidate_blocks(
    raw_rects: &[RectI32],
    visible_bounds: RectI32,
    min_size_px: i32,
) -> Vec<RectI32> {
    let visible_area = visible_bounds.area();
    if visible_area <= 0 {
        return Vec::new();
    }

    let min_px = min_size_px.max(1);
    let mut filtered: Vec<RectI32> = Vec::with_capacity(raw_rects.len());

    for raw in raw_rects {
        let Some(clamped) = raw.intersect(&visible_bounds) else {
            continue;
        };
        if clamped.width() < min_px || clamped.height() < min_px {
            continue;
        }
        if clamped.area().saturating_mul(100)
            >= visible_area.saturating_mul(WRAPPER_AREA_PERCENT_CAP)
        {
            continue;
        }
        filtered.push(clamped);
    }

    let mut deduped: Vec<RectI32> = Vec::with_capacity(filtered.len());
    for candidate in filtered {
        if !deduped
            .iter()
            .any(|existing| rects_nearly_identical(*existing, candidate, DEDUP_EDGE_TOLERANCE_PX))
        {
            deduped.push(candidate);
        }
    }

    deduped.sort_by_key(|r| (r.area(), r.top, r.left, r.right, r.bottom));
    deduped
}

/// Enumerates visible child `HWND`s (`EnumChildWindows`) and shallow UI Automation regions
/// (`depth <= 2`, capped at `64` elements) to build sorted magnetic snap candidate blocks.
#[must_use]
pub fn collect_magnetic_snap_blocks(
    target_hwnd: HwndId,
    visible_bounds: RectI32,
    dpi: u32,
) -> Vec<RectI32> {
    if !is_valid_window(target_hwnd) || visible_bounds.area() <= 0 {
        return Vec::new();
    }

    let mut enum_ctx = ChildEnumContext {
        visible_bounds,
        rects: Vec::with_capacity(32),
    };

    unsafe {
        let _ = EnumChildWindows(
            hwnd_from_id(target_hwnd),
            Some(enum_child_windows_proc),
            LPARAM((&raw mut enum_ctx) as isize),
        );
    }

    collect_uia_shallow_blocks(target_hwnd, visible_bounds, &mut enum_ctx.rects);

    let min_size_px = scale_dip_to_px(CROP_MIN_BLOCK_SIZE_DIP, dpi).max(1);
    filter_and_sort_candidate_blocks(&enum_ctx.rects, visible_bounds, min_size_px)
}

/// Converts a screen-space crop selection into a clamped [`NormalizedCropRect`] relative to
/// `raw_window_rect` (`GetWindowRect`), aligning 1:1 with DWM thumbnail `rcSource` coordinates.
#[must_use]
pub fn screen_selection_to_normalized_crop(
    selection_screen: RectI32,
    raw_window_rect: RectI32,
) -> Option<NormalizedCropRect> {
    let raw_w = raw_window_rect.width();
    let raw_h = raw_window_rect.height();
    if raw_w <= 0 || raw_h <= 0 || selection_screen.width() <= 0 || selection_screen.height() <= 0 {
        return None;
    }

    let clamped = selection_screen.intersect(&raw_window_rect)?;
    let raw_w_f = raw_w as f32;
    let raw_h_f = raw_h as f32;

    let rel_x = (i64::from(clamped.left) - i64::from(raw_window_rect.left)) as f32;
    let rel_y = (i64::from(clamped.top) - i64::from(raw_window_rect.top)) as f32;

    let mut norm = NormalizedCropRect {
        x: rel_x / raw_w_f,
        y: rel_y / raw_h_f,
        width: (clamped.width() as f32) / raw_w_f,
        height: (clamped.height() as f32) / raw_h_f,
    };
    norm.clamp();
    Some(norm)
}

/// Maps a [`NormalizedCropRect`] relative to `raw_window_rect` back into screen space,
/// clamped within `clamp_bounds`.
#[must_use]
pub fn normalized_crop_to_screen_rect(
    mut crop: NormalizedCropRect,
    raw_window_rect: RectI32,
    clamp_bounds: RectI32,
) -> RectI32 {
    crop.clamp();
    let rel_px = compute_crop_pixel_rect(
        raw_window_rect.width().max(1),
        raw_window_rect.height().max(1),
        Some(crop),
    );
    let unclipped = RectI32::new(
        raw_window_rect.left.saturating_add(rel_px.left),
        raw_window_rect.top.saturating_add(rel_px.top),
        raw_window_rect.left.saturating_add(rel_px.right),
        raw_window_rect.top.saturating_add(rel_px.bottom),
    );

    if clamp_bounds.width() <= 0 || clamp_bounds.height() <= 0 {
        return unclipped;
    }

    let max_left = clamp_bounds.right.saturating_sub(1).max(clamp_bounds.left);
    let max_top = clamp_bounds.bottom.saturating_sub(1).max(clamp_bounds.top);
    let left = unclipped.left.clamp(clamp_bounds.left, max_left);
    let top = unclipped.top.clamp(clamp_bounds.top, max_top);
    let right = unclipped.right.clamp(
        left.saturating_add(1).min(clamp_bounds.right),
        clamp_bounds.right,
    );
    let bottom = unclipped.bottom.clamp(
        top.saturating_add(1).min(clamp_bounds.bottom),
        clamp_bounds.bottom,
    );

    RectI32::new(left, top, right, bottom)
}

/// Returns the smallest-area candidate block containing `point = (x, y)`.
#[must_use]
pub fn find_smallest_enclosing_block(
    point: (i32, i32),
    sorted_candidates: &[RectI32],
) -> Option<RectI32> {
    sorted_candidates
        .iter()
        .copied()
        .filter(|rect| rect.contains_point(point.0, point.1))
        .min_by_key(RectI32::area)
}

/// Snaps `value` to the closest coordinate in `candidate_edges` within `threshold_px`.
#[must_use]
pub fn snap_coordinate_to_edges(value: i32, candidate_edges: &[i32], threshold_px: i32) -> i32 {
    if threshold_px <= 0 {
        return value;
    }

    let limit = i64::from(threshold_px);
    let val64 = i64::from(value);
    let mut best_edge = value;
    let mut best_dist = limit + 1;

    for &edge in candidate_edges {
        let dist = (i64::from(edge) - val64).abs();
        if dist <= limit && dist < best_dist {
            best_dist = dist;
            best_edge = edge;
        }
    }

    best_edge
}

pub(super) fn snap_coordinate_in_range(
    value: i32,
    min_allowed: i32,
    max_allowed: i32,
    candidate_edges: &[i32],
    threshold_px: i32,
) -> i32 {
    let lo = min_allowed.min(max_allowed);
    let hi = max_allowed.max(lo);

    if threshold_px > 0 {
        let limit = i64::from(threshold_px);
        let val64 = i64::from(value);
        let mut best_edge: Option<i32> = None;
        let mut best_dist = limit + 1;

        for &edge in candidate_edges {
            if edge < lo || edge > hi {
                continue;
            }
            let dist = (i64::from(edge) - val64).abs();
            if dist <= limit && dist < best_dist {
                best_dist = dist;
                best_edge = Some(edge);
            }
        }

        if let Some(snapped) = best_edge {
            return snapped.clamp(lo, hi);
        }
    }

    value.clamp(lo, hi)
}

/// Resizes `initial` by dragging `handle` to `(cursor_x, cursor_y)` with magnetic edge snapping,
/// minimum pixel size enforcement, and clamping within `bounds`.
#[allow(clippy::too_many_arguments)]
#[must_use]
pub fn apply_eight_handle_resize(
    initial: RectI32,
    handle: CropHandle,
    cursor_x: i32,
    cursor_y: i32,
    bounds: RectI32,
    min_size_px: i32,
    snap_x_edges: &[i32],
    snap_y_edges: &[i32],
    snap_threshold_px: i32,
) -> RectI32 {
    if bounds.width() <= 0 || bounds.height() <= 0 {
        return initial;
    }

    let eff_min_w = min_size_px.max(1).min(bounds.width());
    let eff_min_h = min_size_px.max(1).min(bounds.height());

    let (left, right) = match handle {
        CropHandle::TopLeft | CropHandle::Left | CropHandle::BottomLeft => {
            let anchored_right = initial
                .right
                .clamp(bounds.left.saturating_add(eff_min_w), bounds.right);
            let max_left = anchored_right.saturating_sub(eff_min_w);
            let moved_left = snap_coordinate_in_range(
                cursor_x,
                bounds.left,
                max_left,
                snap_x_edges,
                snap_threshold_px,
            );
            (moved_left, anchored_right)
        }
        CropHandle::TopRight | CropHandle::Right | CropHandle::BottomRight => {
            let anchored_left = initial
                .left
                .clamp(bounds.left, bounds.right.saturating_sub(eff_min_w));
            let min_right = anchored_left.saturating_add(eff_min_w);
            let moved_right = snap_coordinate_in_range(
                cursor_x,
                min_right,
                bounds.right,
                snap_x_edges,
                snap_threshold_px,
            );
            (anchored_left, moved_right)
        }
        CropHandle::Top | CropHandle::Bottom => {
            let clamped_left = initial
                .left
                .clamp(bounds.left, bounds.right.saturating_sub(eff_min_w));
            let clamped_right = initial
                .right
                .clamp(clamped_left.saturating_add(eff_min_w), bounds.right);
            (clamped_left, clamped_right)
        }
    };

    let (top, bottom) = match handle {
        CropHandle::TopLeft | CropHandle::Top | CropHandle::TopRight => {
            let anchored_bottom = initial
                .bottom
                .clamp(bounds.top.saturating_add(eff_min_h), bounds.bottom);
            let max_top = anchored_bottom.saturating_sub(eff_min_h);
            let moved_top = snap_coordinate_in_range(
                cursor_y,
                bounds.top,
                max_top,
                snap_y_edges,
                snap_threshold_px,
            );
            (moved_top, anchored_bottom)
        }
        CropHandle::BottomLeft | CropHandle::Bottom | CropHandle::BottomRight => {
            let anchored_top = initial
                .top
                .clamp(bounds.top, bounds.bottom.saturating_sub(eff_min_h));
            let min_bottom = anchored_top.saturating_add(eff_min_h);
            let moved_bottom = snap_coordinate_in_range(
                cursor_y,
                min_bottom,
                bounds.bottom,
                snap_y_edges,
                snap_threshold_px,
            );
            (anchored_top, moved_bottom)
        }
        CropHandle::Left | CropHandle::Right => {
            let clamped_top = initial
                .top
                .clamp(bounds.top, bounds.bottom.saturating_sub(eff_min_h));
            let clamped_bottom = initial
                .bottom
                .clamp(clamped_top.saturating_add(eff_min_h), bounds.bottom);
            (clamped_top, clamped_bottom)
        }
    };

    RectI32::new(left, top, right, bottom)
}

pub(super) fn compute_action_bar_layout(
    selection: RectI32,
    visible_bounds: RectI32,
    dpi: u32,
) -> ActionBarLayout {
    let pad_x = scale_dip_to_px(6.0, dpi).max(3);
    let pad_y = scale_dip_to_px(5.0, dpi).max(2);
    let gap = scale_dip_to_px(6.0, dpi).max(3);
    let btn_h = scale_dip_to_px(28.0, dpi)
        .max(16)
        .min(visible_bounds.height().saturating_sub(pad_y * 2).max(12));

    let mut w_reset = scale_dip_to_px(76.0, dpi).max(36);
    let mut w_cancel = scale_dip_to_px(54.0, dpi).max(28);
    let mut w_confirm = scale_dip_to_px(80.0, dpi).max(40);

    let max_avail_w = visible_bounds.width().saturating_sub(4).max(48);
    let ideal_bar_w = pad_x * 2 + w_reset + w_cancel + w_confirm + gap * 2;
    if ideal_bar_w > max_avail_w {
        let inner_avail = max_avail_w.saturating_sub(pad_x * 2 + gap * 2).max(24);
        w_reset = (inner_avail * 35 / 100).max(8);
        w_cancel = (inner_avail * 25 / 100).max(8);
        w_confirm = inner_avail.saturating_sub(w_reset + w_cancel).max(8);
    }

    let bar_w = (pad_x * 2 + w_reset + w_cancel + w_confirm + gap * 2).min(visible_bounds.width());
    let bar_h = (pad_y * 2 + btn_h).min(visible_bounds.height());

    let margin = scale_dip_to_px(10.0, dpi).max(4);
    let inset = scale_dip_to_px(8.0, dpi).max(2);
    let inside_bottom_clearance = scale_dip_to_px(14.0, dpi).max(6);

    let min_x = visible_bounds.left.saturating_add(inset);
    let max_x = visible_bounds
        .right
        .saturating_sub(inset)
        .saturating_sub(bar_w);
    let bar_left = if max_x >= min_x {
        selection.right.saturating_sub(bar_w).clamp(min_x, max_x)
    } else {
        visible_bounds
            .left
            .saturating_add((visible_bounds.width().saturating_sub(bar_w)) / 2)
    };

    let min_y = visible_bounds.top.saturating_add(inset);
    let max_y = visible_bounds
        .bottom
        .saturating_sub(inset)
        .saturating_sub(bar_h);

    let below_top = selection.bottom.saturating_add(margin);
    let above_top = selection.top.saturating_sub(margin).saturating_sub(bar_h);

    let bar_top = if max_y < min_y {
        visible_bounds
            .top
            .saturating_add((visible_bounds.height().saturating_sub(bar_h)) / 2)
    } else if below_top <= max_y {
        below_top.max(min_y)
    } else if above_top >= min_y {
        above_top.min(max_y)
    } else {
        selection
            .bottom
            .saturating_sub(inside_bottom_clearance)
            .saturating_sub(bar_h)
            .clamp(min_y, max_y)
    };

    let pill_screen_rect = RectI32::new(
        bar_left,
        bar_top,
        bar_left.saturating_add(bar_w),
        bar_top.saturating_add(bar_h),
    );

    let b0_left = bar_left.saturating_add(pad_x);
    let b0_top = bar_top.saturating_add(pad_y);
    let b0 = RectI32::new(
        b0_left,
        b0_top,
        b0_left.saturating_add(w_reset),
        b0_top.saturating_add(btn_h),
    );
    let b1_left = b0.right.saturating_add(gap);
    let b1 = RectI32::new(
        b1_left,
        b0_top,
        b1_left.saturating_add(w_cancel),
        b0_top.saturating_add(btn_h),
    );
    let b2_left = b1.right.saturating_add(gap);
    let b2 = RectI32::new(
        b2_left,
        b0_top,
        b2_left.saturating_add(w_confirm),
        b0_top.saturating_add(btn_h),
    );

    ActionBarLayout {
        pill_screen_rect,
        button_screen_rects: [b0, b1, b2],
    }
}

