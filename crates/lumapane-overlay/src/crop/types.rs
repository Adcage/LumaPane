
use lumapane_core::{HwndId, NormalizedCropRect, RectI32};

use crate::layered_hwnd::LayeredWindowOptions;


pub(super) const MODULE_NAME: &str = "overlay::crop";
pub(super) const UI_FONT_FAMILY: &str = "Microsoft YaHei UI";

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

pub(super) const MAX_ENUM_CHILD_WINDOWS: usize = 256;
pub(super) const DEDUP_EDGE_TOLERANCE_PX: i32 = 2;
pub(super) const WRAPPER_AREA_PERCENT_CAP: i64 = 97;

pub(super) const CROP_WINDOW_OPTIONS: LayeredWindowOptions = LayeredWindowOptions {
    class_suffix: CROP_OVERLAY_CLASS_SUFFIX,
    click_through: false,
    topmost: true,
    exclude_from_capture: false,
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
    pub(super) const fn center_on_rect(self, rect: RectI32) -> (i32, i32) {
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
    pub(super) const fn index(self) -> usize {
        match self {
            Self::ResetFull => 0,
            Self::Cancel => 1,
            Self::Confirm => 2,
        }
    }

    #[must_use]
    pub(super) const fn label(self) -> &'static str {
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


#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct ActionBarLayout {
    pub(super) pill_screen_rect: RectI32,
    pub(super) button_screen_rects: [RectI32; 3],
}


#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ActivePointerGesture {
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
pub(super) enum PendingGestureCommand {
    Confirm,
    ResetFull,
    Cancel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct CropRenderCacheKey {
    pub(super) visible_bounds: RectI32,
    pub(super) phase: CropInteractionPhase,
    pub(super) selection: Option<RectI32>,
    pub(super) hovered_handle: Option<CropHandle>,
    pub(super) hovered_button: Option<CropActionButton>,
    pub(super) pressed_button: Option<CropActionButton>,
}

