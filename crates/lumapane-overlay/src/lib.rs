//! Native Direct2D and Direct3D11/DirectComposition overlay subsystem for LumaPane.
//!
//! Manages non-activating desktop overlays (`WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW`)
//! including pinned borders, floating toolbars, anchors, and visual filter surfaces.

pub mod anchors;
pub mod border;
pub mod d2d;
pub mod layered_hwnd;
pub mod pip;
pub mod toolbar;

pub use anchors::{
    compute_occlusion_ratio, AnchorCommand, AnchorMenuOption, AnchorOverlayManager,
    AnchorVisualSpec, ANCHOR_DRAG_THRESHOLD_DIP, ANCHOR_DRAG_WAKE_DELAY_MS,
    ANCHOR_OCCLUSION_THRESHOLD, TIMER_ID_DRAG_HOVER_WAKE,
};

pub use border::{
    compute_border_geometry, BorderGeometry, BorderOverlayManager, BorderRenderCacheKey,
};
pub use d2d::{
    d2d_color_from_hex, d2d_color_rgba, D2dContext, PixelSize, PremultipliedDibSurface,
    MAX_DIB_DIMENSION_PX,
};
pub use layered_hwnd::{
    LayeredInputEvent, LayeredSurfaceWindow, LayeredWindowOptions, OverlayMouseButton,
    MAX_INPUT_QUEUE_CAPACITY,
};
pub use pip::{
    compute_aspect_locked_corner_resize, compute_crop_pixel_rect, compute_hover_zoom_rect,
    hit_test_pip_corner, DwmThumbnailGuard, PipCommand, PipCorner, PipHostInputEvent,
    PipHostWindow, PipManager, PipMiniBarButton, PipSessionSnapshot, PIP_CORNER_HIT_SIZE_DIP,
    PIP_DEFAULT_MAX_WIDTH_DIP, PIP_DEFAULT_MIN_WIDTH_DIP, PIP_DRAG_THRESHOLD_DIP, PIP_GHOST_ALPHA,
    PIP_HOST_CLASS_NAME, PIP_MINIBAR_CLASS_SUFFIX, PIP_MIN_WIDTH_DIP, PIP_RESCUE_TOP_ZONE_DIP,
};
pub use toolbar::{
    compute_center_arrow_hotzone, compute_trigger_hotzone, HoverToolbarOverlay,
    OverlayFeatureFlags, PipSubPanelItem, ToolbarCommand, ToolbarSubPanelKind, ToolbarTargetState,
    TOOLBAR_GRACE_PERIOD_MS,
};

/// Returns the crate semantic version compiled into this binary.
#[must_use]
pub fn crate_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// Returns the linked `lumapane-win32` crate version.
#[must_use]
pub fn win32_version() -> &'static str {
    lumapane_win32::crate_version()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_match_workspace() {
        assert_eq!(crate_version(), win32_version());
        assert_eq!(crate_version(), lumapane_core::crate_version());
    }
}
