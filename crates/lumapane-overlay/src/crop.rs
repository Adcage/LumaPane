//! Interactive magnetic visual-block snapping and 8-handle region crop selector overlay
//! (`LumaPane.CropSelector`) integrated with [`crate::pip::PipManager`].
//!
//! Combines `EnumChildWindows` + shallow UI Automation (`IUIAutomation`, depth `<= 2`, capped at
//! `64` elements) candidate block discovery, three smooth interaction phases (`HoverSnap`,
//! `FreehandDrag`, `FineTune`), 8-handle magnetic edge-snapped resizing, interior pan, automatic
//! edge-flipping floating action controls, edge-triggered keyboard shortcuts without global input
//! hooks, and temporary keep-alive source window reveal/re-hide through [`WindowStateRegistry`].

use std::panic::{catch_unwind, AssertUnwindSafe};

use lumapane_core::{AppConfig, HwndId, NormalizedCropRect, RectI32};
use lumapane_win32::{
    get_dpi_for_hwnd, get_extended_frame_bounds, get_window_rect_raw, hwnd_from_id,
    is_valid_window, is_window_minimized, scale_dip_to_px, scale_dip_to_px_f32, Win32Error,
    Win32Result, WindowStateRegistry,
};
use tracing::{debug, info, trace};
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, POINT, RECT, S_FALSE, S_OK};
use windows::Win32::Graphics::Direct2D::Common::{D2D1_COLOR_F, D2D_POINT_2F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DCRenderTarget, ID2D1SolidColorBrush, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
    D2D1_DASH_STYLE_DASH, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE, D2D1_ROUNDED_RECT,
    D2D1_STROKE_STYLE_PROPERTIES,
};
use windows::Win32::Graphics::DirectWrite::{
    IDWriteTextFormat, DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_CENTER,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationElement, TreeScope_Children,
    UIA_CustomControlTypeId, UIA_DataGridControlTypeId, UIA_DocumentControlTypeId,
    UIA_EditControlTypeId, UIA_GroupControlTypeId, UIA_ImageControlTypeId, UIA_ListControlTypeId,
    UIA_MenuBarControlTypeId, UIA_PaneControlTypeId, UIA_ScrollBarControlTypeId,
    UIA_TabControlTypeId, UIA_TableControlTypeId, UIA_TitleBarControlTypeId, UIA_TreeControlTypeId,
    UIA_WindowControlTypeId, UIA_CONTROLTYPE_ID,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, RegisterHotKey, UnregisterHotKey, MOD_NOREPEAT, VK_ESCAPE, VK_RETURN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, GetCursorPos, GetWindow, GetWindowLongPtrW, GetWindowRect, IsWindowVisible,
    GWL_EXSTYLE, GW_HWNDPREV, HWND_TOPMOST, WS_EX_TOPMOST,
};

use crate::d2d::{d2d_color_rgba, D2dContext, PixelSize};
use crate::layered_hwnd::{
    LayeredInputEvent, LayeredSurfaceWindow, LayeredWindowOptions, OverlayMouseButton,
};
use crate::pip::{compute_crop_pixel_rect, PipManager};

const MODULE_NAME: &str = "overlay::crop";
const UI_FONT_FAMILY: &str = "Microsoft YaHei UI";

/// Win32 window class suffix registered for the interactive crop selector (`"LumaPane.CropSelector"`).
pub const CROP_OVERLAY_CLASS_SUFFIX: &str = "CropSelector";

/// Minimum visual candidate block and user selection dimension (`24.0` DIP).
pub const CROP_MIN_BLOCK_SIZE_DIP: f32 = 24.0;

/// Pointer movement threshold (`5.0` DIP) separating click-to-lock from freehand drag.
pub const CROP_DRAG_THRESHOLD_DIP: f32 = 5.0;

/// Magnetic edge-snapping distance (`8.0` DIP) against candidate visual blocks and window bounds.
pub const CROP_EDGE_SNAP_THRESHOLD_DIP: f32 = 8.0;

/// Hit-test radius (`10.0` DIP) around each of the eight fine-tune resize handles.
pub const CROP_HANDLE_HIT_RADIUS_DIP: f32 = 10.0;

/// Maximum UI Automation elements inspected during shallow block discovery (`depth <= 2`).
pub const CROP_UIA_MAX_ELEMENTS: usize = 64;

/// Scoped Win32 `RegisterHotKey` identifier for confirming the active crop selection (`Enter`).
pub const CROP_HOTKEY_ID_CONFIRM: i32 = 0x4C50_0001;

/// Scoped Win32 `RegisterHotKey` identifier for cancelling the active crop session (`Esc`).
pub const CROP_HOTKEY_ID_CANCEL: i32 = 0x4C50_0002;

const MAX_ENUM_CHILD_WINDOWS: usize = 256;
const DEDUP_EDGE_TOLERANCE_PX: i32 = 2;
const WRAPPER_AREA_PERCENT_CAP: i64 = 97;

const CROP_WINDOW_OPTIONS: LayeredWindowOptions = LayeredWindowOptions {
    class_suffix: CROP_OVERLAY_CLASS_SUFFIX,
    click_through: false,
    topmost: true,
    exclude_from_capture: true,
};

/// Eight resize handles rendered around the active selection cutout in [`CropInteractionPhase::FineTune`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CropHandle {
    /// Top-left corner handle.
    TopLeft,
    /// Top edge midpoint handle.
    Top,
    /// Top-right corner handle.
    TopRight,
    /// Right edge midpoint handle.
    Right,
    /// Bottom-right corner handle.
    BottomRight,
    /// Bottom edge midpoint handle.
    Bottom,
    /// Bottom-left corner handle.
    BottomLeft,
    /// Left edge midpoint handle.
    Left,
}

impl CropHandle {
    /// Canonical clockwise order of all eight resize handles.
    pub const ALL: [Self; 8] = [
        Self::TopLeft,
        Self::Top,
        Self::TopRight,
        Self::Right,
        Self::BottomRight,
        Self::Bottom,
        Self::BottomLeft,
        Self::Left,
    ];

    #[must_use]
    const fn center_on_rect(self, rect: RectI32) -> (i32, i32) {
        let mid_x = rect.left + (rect.right - rect.left) / 2;
        let mid_y = rect.top + (rect.bottom - rect.top) / 2;
        match self {
            Self::TopLeft => (rect.left, rect.top),
            Self::Top => (mid_x, rect.top),
            Self::TopRight => (rect.right, rect.top),
            Self::Right => (rect.right, mid_y),
            Self::BottomRight => (rect.right, rect.bottom),
            Self::Bottom => (mid_x, rect.bottom),
            Self::BottomLeft => (rect.left, rect.bottom),
            Self::Left => (rect.left, mid_y),
        }
    }
}

/// Clickable action buttons on the floating fine-tune action bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CropActionButton {
    /// Confirms the cropped region (`"确认裁剪"`) and applies it to [`PipManager`].
    Confirm,
    /// Clears custom crop (`"全窗重置"`) on active PiP or resets selection to full visible bounds.
    ResetFull,
    /// Cancels interactive cropping (`"取消"`).
    Cancel,
}

impl CropActionButton {
    /// Canonical left-to-right visual button order on the floating action pill.
    pub const ALL: [Self; 3] = [Self::ResetFull, Self::Cancel, Self::Confirm];

    #[must_use]
    const fn index(self) -> usize {
        match self {
            Self::ResetFull => 0,
            Self::Cancel => 1,
            Self::Confirm => 2,
        }
    }

    #[must_use]
    const fn label(self) -> &'static str {
        match self {
            Self::Confirm => "确认裁剪",
            Self::ResetFull => "全窗重置",
            Self::Cancel => "取消",
        }
    }
}

/// Three-phase interactive state of [`CropSelectorOverlay`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CropInteractionPhase {
    /// Initial hover phase highlighting the smallest enclosing visual block under the cursor.
    HoverSnap,
    /// Live anchor-to-cursor rectangle drag with `8dp` magnetic edge snapping.
    FreehandDrag,
    /// Locked selection supporting 8-handle resize, interior pan, and floating action controls.
    FineTune,
}

/// Terminal outcome emitted when [`CropSelectorOverlay`] finishes or cancels an active session.
#[derive(Debug, Clone, PartialEq)]
pub enum CropOutcome {
    /// User confirmed a cropped region and synchronized it into [`PipManager`].
    Confirmed {
        /// Cropped external target window handle.
        target_hwnd: HwndId,
        /// Normalized crop rectangle relative to raw window bounds (`rcSource`).
        crop: NormalizedCropRect,
    },
    /// User reset an active PiP session back to uncropped full-window view (`None`).
    ResetFull {
        /// Target window handle whose custom PiP crop was cleared.
        target_hwnd: HwndId,
    },
    /// User cancelled cropping without modifying [`PipManager`].
    Cancelled {
        /// Target window handle whose crop session was cancelled.
        target_hwnd: HwndId,
    },
}

struct ComStaGuard {
    should_uninit: bool,
}

impl ComStaGuard {
    fn acquire() -> Self {
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        Self {
            should_uninit: hr == S_OK || hr == S_FALSE,
        }
    }
}

impl Drop for ComStaGuard {
    fn drop(&mut self) {
        if self.should_uninit {
            unsafe {
                CoUninitialize();
            }
        }
    }
}

struct ChildEnumContext {
    visible_bounds: RectI32,
    rects: Vec<RectI32>,
}

unsafe extern "system" fn enum_child_windows_proc(child: HWND, lparam: LPARAM) -> BOOL {
    if lparam.0 == 0 {
        return BOOL(0);
    }

    match catch_unwind(AssertUnwindSafe(|| {
        let ctx = unsafe { &mut *(lparam.0 as *mut ChildEnumContext) };
        if ctx.rects.len() >= MAX_ENUM_CHILD_WINDOWS {
            return BOOL(0);
        }

        if unsafe { IsWindowVisible(child).as_bool() } {
            let mut rc = RECT::default();
            if unsafe { GetWindowRect(child, &mut rc) }.is_ok() {
                let candidate = RectI32::new(rc.left, rc.top, rc.right, rc.bottom);
                if let Some(clamped) = candidate.intersect(&ctx.visible_bounds) {
                    ctx.rects.push(clamped);
                }
            }
        }

        BOOL(1)
    })) {
        Ok(cont) => cont,
        Err(_) => BOOL(0),
    }
}

fn is_nonclient_chrome_uia_type(ctrl_type: UIA_CONTROLTYPE_ID) -> bool {
    ctrl_type == UIA_TitleBarControlTypeId
        || ctrl_type == UIA_MenuBarControlTypeId
        || ctrl_type == UIA_ScrollBarControlTypeId
}

fn is_semantic_visual_block_uia_type(ctrl_type: UIA_CONTROLTYPE_ID) -> bool {
    ctrl_type == UIA_PaneControlTypeId
        || ctrl_type == UIA_GroupControlTypeId
        || ctrl_type == UIA_DocumentControlTypeId
        || ctrl_type == UIA_ImageControlTypeId
        || ctrl_type == UIA_CustomControlTypeId
        || ctrl_type == UIA_EditControlTypeId
        || ctrl_type == UIA_ListControlTypeId
        || ctrl_type == UIA_TabControlTypeId
        || ctrl_type == UIA_TreeControlTypeId
        || ctrl_type == UIA_DataGridControlTypeId
        || ctrl_type == UIA_TableControlTypeId
        || ctrl_type == UIA_WindowControlTypeId
}

fn collect_uia_shallow_blocks(
    target_hwnd: HwndId,
    visible_bounds: RectI32,
    out: &mut Vec<RectI32>,
) {
    let _com_guard = ComStaGuard::acquire();

    let Ok(automation) = (unsafe {
        CoCreateInstance::<_, IUIAutomation>(&CUIAutomation, None, CLSCTX_INPROC_SERVER)
    }) else {
        return;
    };

    let Ok(root) = (unsafe { automation.ElementFromHandle(hwnd_from_id(target_hwnd)) }) else {
        return;
    };

    let Ok(true_cond) = (unsafe { automation.CreateTrueCondition() }) else {
        return;
    };

    let mut visited = 0usize;
    let mut depth_one_elements: Vec<IUIAutomationElement> = Vec::new();

    if let Ok(children_1) = unsafe { root.FindAll(TreeScope_Children, &true_cond) } {
        let len_1 = match unsafe { children_1.Length() } {
            Ok(n) => n.max(0),
            Err(_) => 0,
        };
        for i in 0..len_1 {
            if visited >= CROP_UIA_MAX_ELEMENTS {
                break;
            }
            let Ok(el_1) = (unsafe { children_1.GetElement(i) }) else {
                continue;
            };
            visited += 1;
            let ctrl_type = match unsafe { el_1.CurrentControlType() } {
                Ok(ct) => ct,
                Err(_) => continue,
            };
            if is_nonclient_chrome_uia_type(ctrl_type) {
                continue;
            }
            if is_semantic_visual_block_uia_type(ctrl_type) {
                if let Ok(rc) = unsafe { el_1.CurrentBoundingRectangle() } {
                    let rect = RectI32::new(rc.left, rc.top, rc.right, rc.bottom);
                    if let Some(clamped) = rect.intersect(&visible_bounds) {
                        out.push(clamped);
                    }
                }
            }
            depth_one_elements.push(el_1);
        }
    }

    for el_1 in &depth_one_elements {
        if visited >= CROP_UIA_MAX_ELEMENTS {
            break;
        }
        let Ok(children_2) = (unsafe { el_1.FindAll(TreeScope_Children, &true_cond) }) else {
            continue;
        };
        let len_2 = match unsafe { children_2.Length() } {
            Ok(n) => n.max(0),
            Err(_) => 0,
        };
        for j in 0..len_2 {
            if visited >= CROP_UIA_MAX_ELEMENTS {
                break;
            }
            let Ok(el_2) = (unsafe { children_2.GetElement(j) }) else {
                continue;
            };
            visited += 1;
            let ctrl_type = match unsafe { el_2.CurrentControlType() } {
                Ok(ct) => ct,
                Err(_) => continue,
            };
            if is_nonclient_chrome_uia_type(ctrl_type)
                || !is_semantic_visual_block_uia_type(ctrl_type)
            {
                continue;
            }
            if let Ok(rc) = unsafe { el_2.CurrentBoundingRectangle() } {
                let rect = RectI32::new(rc.left, rc.top, rc.right, rc.bottom);
                if let Some(clamped) = rect.intersect(&visible_bounds) {
                    out.push(clamped);
                }
            }
        }
    }
}

const fn rects_nearly_identical(a: RectI32, b: RectI32, tolerance_px: i32) -> bool {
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

fn snap_coordinate_in_range(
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ActionBarLayout {
    pill_screen_rect: RectI32,
    button_screen_rects: [RectI32; 3],
}

fn compute_action_bar_layout(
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActivePointerGesture {
    HoverPress {
        down_pt: (i32, i32),
        snapped_block: Option<RectI32>,
    },
    Freehand {
        anchor_pt: (i32, i32),
    },
    ResizeHandle {
        handle: CropHandle,
        initial_rect: RectI32,
    },
    InteriorPan {
        down_pt: (i32, i32),
        initial_rect: RectI32,
    },
    OutsideFineTunePress {
        down_pt: (i32, i32),
    },
    ActionButtonPress {
        button: CropActionButton,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PendingGestureCommand {
    Confirm,
    ResetFull,
    Cancel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CropRenderCacheKey {
    visible_bounds: RectI32,
    phase: CropInteractionPhase,
    selection: Option<RectI32>,
    hovered_handle: Option<CropHandle>,
    hovered_button: Option<CropActionButton>,
    pressed_button: Option<CropActionButton>,
}

struct ActiveCropSession {
    window: LayeredSurfaceWindow,
    target_hwnd: HwndId,
    dpi: u32,
    visible_bounds: RectI32,
    candidates: Vec<RectI32>,
    snap_x_edges: Vec<i32>,
    snap_y_edges: Vec<i32>,
    temporarily_revealed_pip_source: bool,
    phase: CropInteractionPhase,
    hovered_block: Option<RectI32>,
    selection: Option<RectI32>,
    action_bar: Option<ActionBarLayout>,
    hovered_handle: Option<CropHandle>,
    hovered_button: Option<CropActionButton>,
    gesture: Option<ActivePointerGesture>,
    registered_enter_hotkey: bool,
    registered_esc_hotkey: bool,
    return_was_down: bool,
    escape_was_down: bool,
    last_render_key: Option<CropRenderCacheKey>,
}

impl Drop for ActiveCropSession {
    fn drop(&mut self) {
        if self.registered_enter_hotkey {
            unsafe {
                let _ = UnregisterHotKey(self.window.hwnd(), CROP_HOTKEY_ID_CONFIRM);
            }
            self.registered_enter_hotkey = false;
        }
        if self.registered_esc_hotkey {
            unsafe {
                let _ = UnregisterHotKey(self.window.hwnd(), CROP_HOTKEY_ID_CANCEL);
            }
            self.registered_esc_hotkey = false;
        }
    }
}

impl ActiveCropSession {
    fn build_snap_edges(visible_bounds: RectI32, candidates: &[RectI32]) -> (Vec<i32>, Vec<i32>) {
        let mut xs = Vec::with_capacity(candidates.len() * 2 + 2);
        let mut ys = Vec::with_capacity(candidates.len() * 2 + 2);
        xs.push(visible_bounds.left);
        xs.push(visible_bounds.right);
        ys.push(visible_bounds.top);
        ys.push(visible_bounds.bottom);
        for c in candidates {
            xs.push(c.left);
            xs.push(c.right);
            ys.push(c.top);
            ys.push(c.bottom);
        }
        xs.sort_unstable();
        xs.dedup();
        ys.sort_unstable();
        ys.dedup();
        (xs, ys)
    }

    fn current_selection_screen_rect(&self) -> Option<RectI32> {
        match self.phase {
            CropInteractionPhase::HoverSnap => self.hovered_block,
            CropInteractionPhase::FreehandDrag | CropInteractionPhase::FineTune => self.selection,
        }
    }

    fn min_selection_px(&self) -> i32 {
        scale_dip_to_px(CROP_MIN_BLOCK_SIZE_DIP, self.dpi).max(1)
    }

    fn drag_threshold_px(&self) -> i32 {
        scale_dip_to_px(CROP_DRAG_THRESHOLD_DIP, self.dpi).max(2)
    }

    fn snap_threshold_px(&self) -> i32 {
        scale_dip_to_px(CROP_EDGE_SNAP_THRESHOLD_DIP, self.dpi).max(1)
    }

    fn handle_hit_radius_px(&self) -> i32 {
        scale_dip_to_px(CROP_HANDLE_HIT_RADIUS_DIP, self.dpi).max(6)
    }

    fn recompute_layout(&mut self) {
        if self.phase == CropInteractionPhase::FineTune {
            if let Some(sel) = self.selection {
                self.action_bar = Some(compute_action_bar_layout(
                    sel,
                    self.visible_bounds,
                    self.dpi,
                ));
                return;
            }
        }
        self.action_bar = None;
    }

    fn hit_test_action_button(&self, screen_pt: (i32, i32)) -> Option<CropActionButton> {
        let layout = self.action_bar.as_ref()?;
        CropActionButton::ALL.into_iter().find(|&btn| {
            layout.button_screen_rects[btn.index()].contains_point(screen_pt.0, screen_pt.1)
        })
    }

    fn hit_test_handle(&self, screen_pt: (i32, i32)) -> Option<CropHandle> {
        if self.phase != CropInteractionPhase::FineTune {
            return None;
        }
        let sel = self.selection?;
        let radius = i64::from(self.handle_hit_radius_px());
        let max_d2 = radius * radius;
        let mut best: Option<(CropHandle, i64)> = None;

        for handle in CropHandle::ALL {
            let (hx, hy) = handle.center_on_rect(sel);
            let dx = i64::from(screen_pt.0) - i64::from(hx);
            let dy = i64::from(screen_pt.1) - i64::from(hy);
            let d2 = dx * dx + dy * dy;
            if d2 <= max_d2 {
                match best {
                    Some((_, prev_d2)) if d2 >= prev_d2 => {}
                    _ => best = Some((handle, d2)),
                }
            }
        }

        best.map(|(h, _)| h)
    }

    fn compute_freehand_rect(&self, anchor_pt: (i32, i32), live_pt: (i32, i32)) -> RectI32 {
        let bounds = self.visible_bounds;
        let snap_px = self.snap_threshold_px();
        let eff_min_w = self.min_selection_px().min(bounds.width().max(1));
        let eff_min_h = self.min_selection_px().min(bounds.height().max(1));

        let ax = snap_coordinate_in_range(
            anchor_pt.0,
            bounds.left,
            bounds.right,
            &self.snap_x_edges,
            snap_px,
        );
        let ay = snap_coordinate_in_range(
            anchor_pt.1,
            bounds.top,
            bounds.bottom,
            &self.snap_y_edges,
            snap_px,
        );
        let lx = snap_coordinate_in_range(
            live_pt.0,
            bounds.left,
            bounds.right,
            &self.snap_x_edges,
            snap_px,
        );
        let ly = snap_coordinate_in_range(
            live_pt.1,
            bounds.top,
            bounds.bottom,
            &self.snap_y_edges,
            snap_px,
        );

        let mut left = ax.min(lx);
        let mut right = ax.max(lx);
        if right.saturating_sub(left) < eff_min_w {
            if live_pt.0 >= anchor_pt.0 {
                right = left.saturating_add(eff_min_w).min(bounds.right);
                left = right.saturating_sub(eff_min_w).max(bounds.left);
            } else {
                left = right.saturating_sub(eff_min_w).max(bounds.left);
                right = left.saturating_add(eff_min_w).min(bounds.right);
            }
        }

        let mut top = ay.min(ly);
        let mut bottom = ay.max(ly);
        if bottom.saturating_sub(top) < eff_min_h {
            if live_pt.1 >= anchor_pt.1 {
                bottom = top.saturating_add(eff_min_h).min(bounds.bottom);
                top = bottom.saturating_sub(eff_min_h).max(bounds.top);
            } else {
                top = bottom.saturating_sub(eff_min_h).max(bounds.top);
                bottom = top.saturating_add(eff_min_h).min(bounds.bottom);
            }
        }

        RectI32::new(left, top, right, bottom)
    }

    fn compute_panned_rect(
        &self,
        initial: RectI32,
        down_pt: (i32, i32),
        live_pt: (i32, i32),
    ) -> RectI32 {
        let bounds = self.visible_bounds;
        let w = initial.width().clamp(1, bounds.width().max(1));
        let h = initial.height().clamp(1, bounds.height().max(1));
        let dx = live_pt.0.saturating_sub(down_pt.0);
        let dy = live_pt.1.saturating_sub(down_pt.1);

        let max_left = bounds.right.saturating_sub(w).max(bounds.left);
        let max_top = bounds.bottom.saturating_sub(h).max(bounds.top);

        let raw_left = initial.left.saturating_add(dx).clamp(bounds.left, max_left);
        let raw_top = initial.top.saturating_add(dy).clamp(bounds.top, max_top);

        RectI32::new(
            raw_left,
            raw_top,
            raw_left.saturating_add(w),
            raw_top.saturating_add(h),
        )
    }

    fn update_hover_targets(&mut self, screen_pt: (i32, i32)) {
        if self.phase == CropInteractionPhase::HoverSnap && self.gesture.is_none() {
            self.hovered_block = find_smallest_enclosing_block(screen_pt, &self.candidates);
        }

        if self.phase == CropInteractionPhase::FineTune {
            self.hovered_button = self.hit_test_action_button(screen_pt);
            self.hovered_handle = if self.hovered_button.is_some() {
                None
            } else {
                self.hit_test_handle(screen_pt)
            };
        } else {
            self.hovered_button = None;
            self.hovered_handle = None;
        }
    }

    fn on_pointer_move(&mut self, screen_pt: (i32, i32)) {
        match self.gesture {
            Some(ActivePointerGesture::HoverPress { down_pt, .. }) => {
                let thresh = self.drag_threshold_px();
                if (screen_pt.0 - down_pt.0).abs() >= thresh
                    || (screen_pt.1 - down_pt.1).abs() >= thresh
                {
                    self.phase = CropInteractionPhase::FreehandDrag;
                    self.hovered_block = None;
                    self.gesture = Some(ActivePointerGesture::Freehand { anchor_pt: down_pt });
                    self.selection = Some(self.compute_freehand_rect(down_pt, screen_pt));
                    self.recompute_layout();
                }
            }
            Some(ActivePointerGesture::OutsideFineTunePress { down_pt }) => {
                let thresh = self.drag_threshold_px();
                if (screen_pt.0 - down_pt.0).abs() >= thresh
                    || (screen_pt.1 - down_pt.1).abs() >= thresh
                {
                    self.phase = CropInteractionPhase::FreehandDrag;
                    self.gesture = Some(ActivePointerGesture::Freehand { anchor_pt: down_pt });
                    self.selection = Some(self.compute_freehand_rect(down_pt, screen_pt));
                    self.recompute_layout();
                }
            }
            Some(ActivePointerGesture::Freehand { anchor_pt }) => {
                self.selection = Some(self.compute_freehand_rect(anchor_pt, screen_pt));
            }
            Some(ActivePointerGesture::ResizeHandle {
                handle,
                initial_rect,
            }) => {
                let resized = apply_eight_handle_resize(
                    initial_rect,
                    handle,
                    screen_pt.0,
                    screen_pt.1,
                    self.visible_bounds,
                    self.min_selection_px(),
                    &self.snap_x_edges,
                    &self.snap_y_edges,
                    self.snap_threshold_px(),
                );
                self.selection = Some(resized);
                self.recompute_layout();
                self.hovered_handle = Some(handle);
            }
            Some(ActivePointerGesture::InteriorPan {
                down_pt,
                initial_rect,
            }) => {
                let panned = self.compute_panned_rect(initial_rect, down_pt, screen_pt);
                self.selection = Some(panned);
                self.recompute_layout();
            }
            Some(ActivePointerGesture::ActionButtonPress { .. }) => {
                self.hovered_button = self.hit_test_action_button(screen_pt);
            }
            None => {
                self.update_hover_targets(screen_pt);
            }
        }
    }

    fn on_left_down(&mut self, screen_pt: (i32, i32)) {
        match self.phase {
            CropInteractionPhase::HoverSnap => {
                let snapped = find_smallest_enclosing_block(screen_pt, &self.candidates)
                    .or(self.hovered_block);
                self.hovered_block = snapped;
                self.gesture = Some(ActivePointerGesture::HoverPress {
                    down_pt: screen_pt,
                    snapped_block: snapped,
                });
            }
            CropInteractionPhase::FreehandDrag => {
                self.gesture = Some(ActivePointerGesture::Freehand {
                    anchor_pt: screen_pt,
                });
                self.selection = Some(self.compute_freehand_rect(screen_pt, screen_pt));
            }
            CropInteractionPhase::FineTune => {
                if let Some(btn) = self.hit_test_action_button(screen_pt) {
                    self.hovered_button = Some(btn);
                    self.gesture = Some(ActivePointerGesture::ActionButtonPress { button: btn });
                    return;
                }

                if let Some(handle) = self.hit_test_handle(screen_pt) {
                    if let Some(sel) = self.selection {
                        self.hovered_handle = Some(handle);
                        self.gesture = Some(ActivePointerGesture::ResizeHandle {
                            handle,
                            initial_rect: sel,
                        });
                        return;
                    }
                }

                if let Some(sel) = self.selection {
                    if sel.contains_point(screen_pt.0, screen_pt.1) {
                        self.gesture = Some(ActivePointerGesture::InteriorPan {
                            down_pt: screen_pt,
                            initial_rect: sel,
                        });
                        return;
                    }
                }

                self.gesture =
                    Some(ActivePointerGesture::OutsideFineTunePress { down_pt: screen_pt });
            }
        }
    }

    fn on_left_up(&mut self, screen_pt: (i32, i32)) -> Option<PendingGestureCommand> {
        let gesture = self.gesture.take()?;

        match gesture {
            ActivePointerGesture::HoverPress {
                down_pt,
                snapped_block,
            } => {
                let thresh = self.drag_threshold_px();
                if (screen_pt.0 - down_pt.0).abs() >= thresh
                    || (screen_pt.1 - down_pt.1).abs() >= thresh
                {
                    self.phase = CropInteractionPhase::FineTune;
                    self.selection = Some(self.compute_freehand_rect(down_pt, screen_pt));
                    self.hovered_block = None;
                    self.recompute_layout();
                } else if let Some(block) =
                    find_smallest_enclosing_block(screen_pt, &self.candidates).or(snapped_block)
                {
                    self.phase = CropInteractionPhase::FineTune;
                    self.selection = Some(block);
                    self.hovered_block = None;
                    self.recompute_layout();
                }
                self.update_hover_targets(screen_pt);
                None
            }
            ActivePointerGesture::Freehand { anchor_pt } => {
                self.phase = CropInteractionPhase::FineTune;
                self.selection = Some(self.compute_freehand_rect(anchor_pt, screen_pt));
                self.recompute_layout();
                self.update_hover_targets(screen_pt);
                None
            }
            ActivePointerGesture::ResizeHandle {
                handle,
                initial_rect,
            } => {
                let resized = apply_eight_handle_resize(
                    initial_rect,
                    handle,
                    screen_pt.0,
                    screen_pt.1,
                    self.visible_bounds,
                    self.min_selection_px(),
                    &self.snap_x_edges,
                    &self.snap_y_edges,
                    self.snap_threshold_px(),
                );
                self.selection = Some(resized);
                self.recompute_layout();
                self.update_hover_targets(screen_pt);
                None
            }
            ActivePointerGesture::InteriorPan {
                down_pt,
                initial_rect,
            } => {
                let panned = self.compute_panned_rect(initial_rect, down_pt, screen_pt);
                self.selection = Some(panned);
                self.recompute_layout();
                self.update_hover_targets(screen_pt);
                None
            }
            ActivePointerGesture::OutsideFineTunePress { .. } => {
                self.update_hover_targets(screen_pt);
                None
            }
            ActivePointerGesture::ActionButtonPress { button } => {
                let hit = self.hit_test_action_button(screen_pt);
                self.update_hover_targets(screen_pt);
                if hit == Some(button) {
                    match button {
                        CropActionButton::Confirm => Some(PendingGestureCommand::Confirm),
                        CropActionButton::ResetFull => Some(PendingGestureCommand::ResetFull),
                        CropActionButton::Cancel => Some(PendingGestureCommand::Cancel),
                    }
                } else {
                    None
                }
            }
        }
    }

    fn pressed_action_button(&self) -> Option<CropActionButton> {
        match self.gesture {
            Some(ActivePointerGesture::ActionButtonPress { button }) => Some(button),
            _ => None,
        }
    }

    fn render_key(&self) -> CropRenderCacheKey {
        CropRenderCacheKey {
            visible_bounds: self.visible_bounds,
            phase: self.phase,
            selection: self.current_selection_screen_rect(),
            hovered_handle: self.hovered_handle,
            hovered_button: self.hovered_button,
            pressed_button: self.pressed_action_button(),
        }
    }

    fn render_if_needed(&mut self, d2d: &mut D2dContext, raise_topmost: bool) -> Win32Result<()> {
        let next_key = self.render_key();
        let origin = (self.visible_bounds.left, self.visible_bounds.top);
        if !raise_topmost && self.last_render_key == Some(next_key) {
            if !is_crop_overlay_above_target(self.window.hwnd_id(), self.target_hwnd) {
                self.window
                    .move_without_redraw(origin.0, origin.1, Some(HWND_TOPMOST), true)?;
            }
            return Ok(());
        }

        let width = self.visible_bounds.width().max(1) as u32;
        let height = self.visible_bounds.height().max(1) as u32;
        let size = PixelSize::new_clamped(width, height);
        let dpi = self.dpi;
        let phase = self.phase;
        let selection_opt = next_key.selection;
        let action_bar_opt = self.action_bar;
        let hovered_handle = self.hovered_handle;
        let hovered_button = self.hovered_button;
        let pressed_button = next_key.pressed_button;
        let insert_after = Some(HWND_TOPMOST);

        let badge_font_px = scale_dip_to_px_f32(12.0, dpi).max(10.0);
        let badge_fmt = d2d.create_text_format(UI_FONT_FAMILY, badge_font_px, true)?;
        let _ = unsafe { badge_fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER) };
        let _ = unsafe { badge_fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER) };

        self.window.render_and_commit(
            d2d,
            origin.0,
            origin.1,
            size,
            255,
            insert_after,
            true,
            |rt, _dw, surface_sz| {
                draw_crop_overlay_frame(
                    rt,
                    &badge_fmt,
                    surface_sz,
                    origin,
                    dpi,
                    phase,
                    selection_opt,
                    action_bar_opt,
                    hovered_handle,
                    hovered_button,
                    pressed_button,
                )
            },
        )?;

        self.last_render_key = Some(next_key);
        trace!(
            module = MODULE_NAME,
            action = "render_crop_overlay",
            target_hwnd = self.target_hwnd.as_i64(),
            phase = ?self.phase,
            "Rendered CropSelectorOverlay Direct2D frame"
        );
        Ok(())
    }
}

fn create_solid_brush(
    rt: &ID2D1DCRenderTarget,
    color: D2D1_COLOR_F,
) -> Win32Result<ID2D1SolidColorBrush> {
    unsafe { rt.CreateSolidColorBrush(&color, None) }.map_err(|source| Win32Error::WinApi {
        context: "ID2D1RenderTarget::CreateSolidColorBrush(crop)",
        source,
    })
}

fn draw_centered_text(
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

fn is_crop_overlay_above_target(overlay_hwnd: HwndId, target_hwnd: HwndId) -> bool {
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
fn draw_crop_overlay_frame(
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

fn is_vk_down(vk: i32) -> bool {
    let state = unsafe { GetAsyncKeyState(vk) } as u16;
    (state & 0x8000) != 0
}

/// Non-activating Direct2D magnetic region crop selector overlay (`LumaPane.CropSelector`).
#[derive(Default)]
pub struct CropSelectorOverlay {
    active: Option<ActiveCropSession>,
}

impl CropSelectorOverlay {
    /// Creates an inactive [`CropSelectorOverlay`].
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns `true` when an interactive crop session is currently open.
    #[must_use]
    pub fn is_active(&self) -> bool {
        self.active.is_some()
    }

    /// Returns `true` when periodic UI ticks are needed (`self.is_active()`).
    #[must_use]
    pub fn needs_periodic_tick(&self) -> bool {
        self.is_active()
    }

    /// Returns the current interaction phase if active.
    #[must_use]
    pub fn phase(&self) -> Option<CropInteractionPhase> {
        self.active.as_ref().map(|s| s.phase)
    }

    /// Returns the external target window currently being cropped, if active.
    #[must_use]
    pub fn active_target_hwnd(&self) -> Option<HwndId> {
        self.active.as_ref().map(|s| s.target_hwnd)
    }

    /// Returns the owned `LumaPane.CropSelector` layered window handle, if active.
    #[must_use]
    pub fn overlay_hwnd(&self) -> Option<HwndId> {
        self.active.as_ref().map(|s| s.window.hwnd_id())
    }

    /// Returns discovered magnetic snap visual blocks sorted ascending by area.
    #[must_use]
    pub fn candidate_blocks(&self) -> &[RectI32] {
        match self.active.as_ref() {
            Some(s) => &s.candidates,
            None => &[],
        }
    }

    /// Returns the active hovered, dragged, or locked selection rectangle in screen coordinates.
    #[must_use]
    pub fn current_selection_screen_rect(&self) -> Option<RectI32> {
        self.active
            .as_ref()
            .and_then(ActiveCropSession::current_selection_screen_rect)
    }

    /// Returns the screen-space hit rectangle of `btn` on the floating action bar in `FineTune` mode.
    #[must_use]
    pub fn action_button_screen_rect(&self, btn: CropActionButton) -> Option<RectI32> {
        let session = self.active.as_ref()?;
        let layout = session.action_bar.as_ref()?;
        Some(layout.button_screen_rects[btn.index()])
    }

    /// Returns the screen-space center `(x, y)` of `handle` in `FineTune` mode.
    #[must_use]
    pub fn handle_screen_center(&self, handle: CropHandle) -> Option<(i32, i32)> {
        let session = self.active.as_ref()?;
        if session.phase != CropInteractionPhase::FineTune {
            return None;
        }
        let sel = session.selection?;
        Some(handle.center_on_rect(sel))
    }

    /// Opens the interactive crop selector over `target_hwnd`, temporarily revealing `target_hwnd`
    /// via [`WindowStateRegistry::exit_pip_restore`] if it was keep-alive hidden.
    pub fn start_for_window(
        &mut self,
        d2d: &mut D2dContext,
        target_hwnd: HwndId,
        initial_crop: Option<NormalizedCropRect>,
        registry: &mut WindowStateRegistry,
    ) -> Win32Result<()> {
        if !is_valid_window(target_hwnd) || is_window_minimized(target_hwnd) {
            return Err(Win32Error::InvalidWindow(target_hwnd));
        }

        // Tear down any previous session cleanly before starting a new one.
        let mut inherited_revealed = false;
        if let Some(prev) = self.active.take() {
            let prev_hwnd = prev.target_hwnd;
            let prev_revealed = prev.temporarily_revealed_pip_source;
            drop(prev);
            if prev_hwnd == target_hwnd {
                inherited_revealed = prev_revealed;
            } else if prev_revealed
                && is_valid_window(prev_hwnd)
                && !registry
                    .entry(prev_hwnd)
                    .is_some_and(|e| e.pip_hidden_active)
            {
                let _ = registry.enter_pip_keepalive_hide(prev_hwnd);
            }
        }

        let was_pip_hidden = registry
            .entry(target_hwnd)
            .is_some_and(|e| e.pip_hidden_active);
        if was_pip_hidden {
            registry.exit_pip_restore(target_hwnd)?;
        }
        let temporarily_revealed_pip_source = inherited_revealed || was_pip_hidden;

        let setup_res = (|| -> Win32Result<ActiveCropSession> {
            let visible_bounds = get_extended_frame_bounds(target_hwnd)?;
            let raw_window_rect = get_window_rect_raw(target_hwnd)?;
            if visible_bounds.width() <= 0 || visible_bounds.height() <= 0 {
                return Err(Win32Error::InvalidWindow(target_hwnd));
            }

            let dpi = get_dpi_for_hwnd(target_hwnd);
            let candidates = collect_magnetic_snap_blocks(target_hwnd, visible_bounds, dpi);
            let (snap_x_edges, snap_y_edges) =
                ActiveCropSession::build_snap_edges(visible_bounds, &candidates);

            let window = LayeredSurfaceWindow::create(CROP_WINDOW_OPTIONS)?;
            // Register scoped non-repeating Enter/Escape hotkeys on the crop overlay HWND so
            // confirming or cancelling never leaks Enter/Esc into the underlying foreground app.
            let registered_enter_hotkey = unsafe {
                RegisterHotKey(
                    window.hwnd(),
                    CROP_HOTKEY_ID_CONFIRM,
                    MOD_NOREPEAT,
                    u32::from(VK_RETURN.0),
                )
            }
            .is_ok();
            let registered_esc_hotkey = unsafe {
                RegisterHotKey(
                    window.hwnd(),
                    CROP_HOTKEY_ID_CANCEL,
                    MOD_NOREPEAT,
                    u32::from(VK_ESCAPE.0),
                )
            }
            .is_ok();

            let (phase, selection) = match initial_crop {
                Some(crop) => {
                    let pre = normalized_crop_to_screen_rect(crop, raw_window_rect, visible_bounds);
                    (CropInteractionPhase::FineTune, Some(pre))
                }
                None => (CropInteractionPhase::HoverSnap, None),
            };

            let mut session = ActiveCropSession {
                window,
                target_hwnd,
                dpi,
                visible_bounds,
                candidates,
                snap_x_edges,
                snap_y_edges,
                temporarily_revealed_pip_source,
                phase,
                hovered_block: None,
                selection,
                action_bar: None,
                hovered_handle: None,
                hovered_button: None,
                gesture: None,
                registered_enter_hotkey,
                registered_esc_hotkey,
                return_was_down: is_vk_down(i32::from(VK_RETURN.0)),
                escape_was_down: is_vk_down(i32::from(VK_ESCAPE.0)),
                last_render_key: None,
            };
            session.recompute_layout();
            session.render_if_needed(d2d, true)?;
            Ok(session)
        })();

        match setup_res {
            Ok(session) => {
                info!(
                    module = MODULE_NAME,
                    action = "start_crop_overlay",
                    target_hwnd = target_hwnd.as_i64(),
                    overlay_hwnd = session.window.hwnd_id().as_i64(),
                    candidate_count = session.candidates.len(),
                    phase = ?session.phase,
                    temporarily_revealed_pip_source,
                    "Opened interactive magnetic region crop selector overlay"
                );
                self.active = Some(session);
                Ok(())
            }
            Err(err) => {
                if temporarily_revealed_pip_source && is_valid_window(target_hwnd) {
                    let _ = registry.enter_pip_keepalive_hide(target_hwnd);
                }
                Err(err)
            }
        }
    }

    /// Queries live `GetCursorPos` and advances pointer gestures, keyboard shortcuts, and rendering.
    pub fn tick(
        &mut self,
        d2d: &mut D2dContext,
        config: &AppConfig,
        pip: &mut PipManager,
        registry: &mut WindowStateRegistry,
    ) -> Win32Result<Option<CropOutcome>> {
        if !self.is_active() {
            return Ok(None);
        }

        let mut pt = POINT::default();
        unsafe { GetCursorPos(&mut pt) }.map_err(|source| Win32Error::WinApi {
            context: "GetCursorPos(CropSelectorOverlay::tick)",
            source,
        })?;
        self.tick_with_cursor(d2d, (pt.x, pt.y), config, pip, registry)
    }

    /// Deterministic cursor-driven tick advancing pointer gestures, keyboard shortcuts, and rendering.
    pub fn tick_with_cursor(
        &mut self,
        d2d: &mut D2dContext,
        cursor_screen: (i32, i32),
        config: &AppConfig,
        pip: &mut PipManager,
        registry: &mut WindowStateRegistry,
    ) -> Win32Result<Option<CropOutcome>> {
        let Some(target_hwnd) = self.active_target_hwnd() else {
            return Ok(None);
        };

        if !is_valid_window(target_hwnd) {
            self.on_target_destroyed(target_hwnd);
            registry.on_window_destroyed(target_hwnd);
            pip.on_target_destroyed(target_hwnd, registry);
            return Ok(None);
        }

        let mut pending_cmd: Option<PendingGestureCommand> = None;

        if let Some(session) = self.active.as_mut() {
            let origin = (session.visible_bounds.left, session.visible_bounds.top);
            let events = session.window.drain_input_events();
            let mut saw_pointer_event = false;

            for ev in events {
                match ev {
                    LayeredInputEvent::MouseMove { x, y } => {
                        saw_pointer_event = true;
                        let pt = (origin.0.saturating_add(x), origin.1.saturating_add(y));
                        session.on_pointer_move(pt);
                    }
                    LayeredInputEvent::MouseLeave => {
                        if session.gesture.is_none() {
                            session.hovered_button = None;
                            session.hovered_handle = None;
                        }
                    }
                    LayeredInputEvent::MouseDown { button, x, y } => {
                        saw_pointer_event = true;
                        if button == OverlayMouseButton::Left {
                            session.window.begin_mouse_capture();
                            let pt = (origin.0.saturating_add(x), origin.1.saturating_add(y));
                            session.on_left_down(pt);
                        }
                    }
                    LayeredInputEvent::MouseUp { button, x, y } => {
                        saw_pointer_event = true;
                        match button {
                            OverlayMouseButton::Right => {
                                session.window.end_mouse_capture();
                                pending_cmd = Some(PendingGestureCommand::Cancel);
                                break;
                            }
                            OverlayMouseButton::Left => {
                                session.window.end_mouse_capture();
                                let pt = (origin.0.saturating_add(x), origin.1.saturating_add(y));
                                if let Some(cmd) = session.on_left_up(pt) {
                                    pending_cmd = Some(cmd);
                                    break;
                                }
                            }
                            OverlayMouseButton::Middle => {}
                        }
                    }
                    LayeredInputEvent::CaptureLost => {
                        session.window.end_mouse_capture();
                        if session.gesture.is_some() {
                            let _ = session.on_left_up(cursor_screen);
                        }
                    }
                    LayeredInputEvent::HotKey { id } => {
                        if id == CROP_HOTKEY_ID_CANCEL {
                            session.window.end_mouse_capture();
                            pending_cmd = Some(PendingGestureCommand::Cancel);
                            break;
                        } else if id == CROP_HOTKEY_ID_CONFIRM {
                            session.window.end_mouse_capture();
                            pending_cmd = Some(PendingGestureCommand::Confirm);
                            break;
                        }
                    }
                    LayeredInputEvent::MouseWheel { .. } | LayeredInputEvent::Timer { .. } => {}
                }
            }

            if pending_cmd.is_none() && !saw_pointer_event {
                session.on_pointer_move(cursor_screen);
            }

            // Fallback edge-triggered polling only for keys whose scoped RegisterHotKey failed.
            let esc_down = is_vk_down(i32::from(VK_ESCAPE.0));
            let ret_down = is_vk_down(i32::from(VK_RETURN.0));
            if pending_cmd.is_none() {
                if !session.registered_esc_hotkey && !session.escape_was_down && esc_down {
                    pending_cmd = Some(PendingGestureCommand::Cancel);
                } else if !session.registered_enter_hotkey && !session.return_was_down && ret_down {
                    pending_cmd = Some(PendingGestureCommand::Confirm);
                }
            }
            session.escape_was_down = esc_down;
            session.return_was_down = ret_down;
        }

        match pending_cmd {
            Some(PendingGestureCommand::Confirm) => {
                return self.confirm_active(d2d, config, pip, registry);
            }
            Some(PendingGestureCommand::ResetFull) => {
                return self.reset_full_active(d2d, pip, registry);
            }
            Some(PendingGestureCommand::Cancel) => {
                return self.cancel_active(registry);
            }
            None => {}
        }

        if let Some(session) = self.active.as_mut() {
            session.render_if_needed(d2d, false)?;
        }

        Ok(None)
    }

    /// Confirms the current selection, applies it to [`PipManager`], and closes the crop overlay.
    pub fn confirm_active(
        &mut self,
        d2d: &mut D2dContext,
        config: &AppConfig,
        pip: &mut PipManager,
        registry: &mut WindowStateRegistry,
    ) -> Win32Result<Option<CropOutcome>> {
        let Some(session) = self.active.take() else {
            return Ok(None);
        };

        let target_hwnd = session.target_hwnd;
        let visible_bounds = session.visible_bounds;
        let selection_screen = match session.current_selection_screen_rect() {
            Some(sel) => sel,
            None => visible_bounds,
        };
        let temporarily_revealed = session.temporarily_revealed_pip_source;

        // Destroy the crop selector window before querying/mutating PiP or re-hiding source.
        drop(session);

        if !is_valid_window(target_hwnd) {
            registry.on_window_destroyed(target_hwnd);
            pip.on_target_destroyed(target_hwnd, registry);
            return Err(Win32Error::InvalidWindow(target_hwnd));
        }

        let raw_window_rect = get_window_rect_raw(target_hwnd)?;
        let crop = match screen_selection_to_normalized_crop(selection_screen, raw_window_rect) {
            Some(c) => c,
            None => NormalizedCropRect {
                x: 0.0,
                y: 0.0,
                width: 1.0,
                height: 1.0,
            },
        };

        if pip.has_pip(target_hwnd) {
            pip.set_crop_rect(target_hwnd, Some(crop.clone()))?;
            let pip_wants_hide = pip
                .pip_session_snapshot(target_hwnd)
                .is_some_and(|s| s.hide_original_active);
            if (temporarily_revealed || pip_wants_hide)
                && !registry
                    .entry(target_hwnd)
                    .is_some_and(|e| e.pip_hidden_active)
            {
                registry.enter_pip_keepalive_hide(target_hwnd)?;
            }
        } else {
            let _ = pip.toggle_pip(d2d, target_hwnd, Some(crop.clone()), config, registry)?;
        }

        info!(
            module = MODULE_NAME,
            action = "confirm_crop",
            target_hwnd = target_hwnd.as_i64(),
            crop_x = crop.x,
            crop_y = crop.y,
            crop_w = crop.width,
            crop_h = crop.height,
            "Confirmed region crop and synchronized with PipManager"
        );

        Ok(Some(CropOutcome::Confirmed { target_hwnd, crop }))
    }

    /// Alias for [`Self::confirm_active`].
    pub fn confirm_selection(
        &mut self,
        d2d: &mut D2dContext,
        config: &AppConfig,
        pip: &mut PipManager,
        registry: &mut WindowStateRegistry,
    ) -> Win32Result<Option<CropOutcome>> {
        self.confirm_active(d2d, config, pip, registry)
    }

    fn reset_full_active(
        &mut self,
        d2d: &mut D2dContext,
        pip: &mut PipManager,
        registry: &mut WindowStateRegistry,
    ) -> Win32Result<Option<CropOutcome>> {
        let Some(target_hwnd) = self.active_target_hwnd() else {
            return Ok(None);
        };

        if pip.has_pip(target_hwnd) {
            let Some(session) = self.active.take() else {
                return Ok(None);
            };
            let temporarily_revealed = session.temporarily_revealed_pip_source;
            drop(session);

            if !is_valid_window(target_hwnd) {
                registry.on_window_destroyed(target_hwnd);
                pip.on_target_destroyed(target_hwnd, registry);
                return Err(Win32Error::InvalidWindow(target_hwnd));
            }

            pip.set_crop_rect(target_hwnd, None)?;
            let pip_wants_hide = pip
                .pip_session_snapshot(target_hwnd)
                .is_some_and(|s| s.hide_original_active);
            if (temporarily_revealed || pip_wants_hide)
                && !registry
                    .entry(target_hwnd)
                    .is_some_and(|e| e.pip_hidden_active)
            {
                registry.enter_pip_keepalive_hide(target_hwnd)?;
            }

            info!(
                module = MODULE_NAME,
                action = "reset_full_crop",
                target_hwnd = target_hwnd.as_i64(),
                "Cleared custom PiP crop back to full-window view"
            );
            return Ok(Some(CropOutcome::ResetFull { target_hwnd }));
        }

        if let Some(session) = self.active.as_mut() {
            session.phase = CropInteractionPhase::FineTune;
            session.selection = Some(session.visible_bounds);
            session.hovered_block = None;
            session.gesture = None;
            session.recompute_layout();
            session.render_if_needed(d2d, false)?;
            debug!(
                module = MODULE_NAME,
                action = "reset_selection_to_visible_bounds",
                target_hwnd = target_hwnd.as_i64(),
                "Reset live crop selection to full visible window bounds"
            );
        }

        Ok(None)
    }

    /// Cancels the active crop session, restoring keep-alive source hiding if needed.
    pub fn cancel_active(
        &mut self,
        registry: &mut WindowStateRegistry,
    ) -> Win32Result<Option<CropOutcome>> {
        let Some(session) = self.active.take() else {
            return Ok(None);
        };

        let target_hwnd = session.target_hwnd;
        let temporarily_revealed = session.temporarily_revealed_pip_source;
        drop(session);

        if temporarily_revealed
            && is_valid_window(target_hwnd)
            && !registry
                .entry(target_hwnd)
                .is_some_and(|e| e.pip_hidden_active)
        {
            registry.enter_pip_keepalive_hide(target_hwnd)?;
        }

        info!(
            module = MODULE_NAME,
            action = "cancel_crop",
            target_hwnd = target_hwnd.as_i64(),
            rehidden = temporarily_revealed,
            "Cancelled region crop session"
        );

        Ok(Some(CropOutcome::Cancelled { target_hwnd }))
    }

    /// Alias for [`Self::cancel_active`].
    pub fn cancel_selection(
        &mut self,
        registry: &mut WindowStateRegistry,
    ) -> Win32Result<Option<CropOutcome>> {
        self.cancel_active(registry)
    }

    /// Tears down the crop overlay immediately if `hwnd` matches the active target window.
    pub fn on_target_destroyed(&mut self, hwnd: HwndId) {
        if self.active.as_ref().is_some_and(|s| s.target_hwnd == hwnd) {
            self.active = None;
            debug!(
                module = MODULE_NAME,
                action = "target_destroyed",
                target_hwnd = hwnd.as_i64(),
                "Closed crop selector after target window destruction"
            );
        }
    }

    /// Closes any active crop overlay and re-hides temporarily revealed PiP source windows.
    pub fn shutdown_all(&mut self, registry: &mut WindowStateRegistry) {
        let _ = self.cancel_active(registry);
    }
}
