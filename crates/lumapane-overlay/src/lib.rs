//! Native Direct2D and Direct3D11/DirectComposition overlay subsystem for LumaPane.
//!
//! Manages non-activating desktop overlays (`WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW`)
//! including pinned borders, floating toolbars, anchors, visual filter surfaces,
//! dual-layer True Acrylic backdrops, and Focus Spotlight masks.

pub mod acrylic;
pub mod anchors;
pub mod border;
pub mod crop;
pub mod d2d;
pub mod d3d_pipeline;
pub mod filter_overlay;
pub mod interact;
pub mod layered_hwnd;
pub mod manager;
pub mod pip;
pub mod spotlight;
pub mod toolbar;
pub mod wheel_adjust;

pub use acrylic::AcrylicBackdropManager;
pub use anchors::{
    compute_occlusion_ratio, AnchorCommand, AnchorMenuOption, AnchorOverlayManager,
    AnchorVisualSpec, ANCHOR_DRAG_THRESHOLD_DIP, ANCHOR_DRAG_WAKE_DELAY_MS,
    ANCHOR_OCCLUSION_THRESHOLD, TIMER_ID_DRAG_HOVER_WAKE,
};
pub use border::{
    compute_border_geometry, BorderGeometry, BorderOverlayManager, BorderRenderCacheKey,
};
pub use crop::{
    apply_eight_handle_resize, collect_magnetic_snap_blocks, filter_and_sort_candidate_blocks,
    find_smallest_enclosing_block, normalized_crop_to_screen_rect,
    screen_selection_to_normalized_crop, snap_coordinate_to_edges, CropActionButton, CropHandle,
    CropInteractionPhase, CropOutcome, CropSelectorOverlay, CROP_DRAG_THRESHOLD_DIP,
    CROP_EDGE_SNAP_THRESHOLD_DIP, CROP_HANDLE_HIT_RADIUS_DIP, CROP_HOTKEY_ID_CANCEL,
    CROP_HOTKEY_ID_CONFIRM, CROP_MIN_BLOCK_SIZE_DIP, CROP_OVERLAY_CLASS_SUFFIX,
    CROP_UIA_MAX_ELEMENTS,
};
pub use d2d::{
    d2d_color_from_hex, d2d_color_rgba, D2dContext, PixelSize, PremultipliedDibSurface,
    MAX_DIB_DIMENSION_PX,
};
pub use d3d_pipeline::{
    decode_adapter_description, probe_primary_gpu_adapter_info, query_wgc_is_supported,
    D3d11Context, FilterOverlaySurface, GpuTextureSurface, WgcWindowCaptureSession,
    DEFAULT_ADAPTER_FALLBACK_NAME, FILTER_OVERLAY_CLASS_NAME,
};
pub use filter_overlay::{
    compute_average_luminance_bgra, compute_paper_rgb_tint, D3dShaderProgram,
    FilterOverlayManager, NATIVE_DARK_LUMA_EXEMPT_THRESHOLD, NATIVE_DARK_PROBE_INTERVAL_MS,
};
pub use interact::{
    classify_smart_drag_target, compute_magnifier_screen_rect, inverse_map_pip_to_source,
    is_edit_like_class, is_ibeam_cursor_active_for_window, is_text_editable_or_selectable_class,
    pack_client_lparam, resolve_deepest_child_control, InverseMappedPoint, MagnifierOverlay,
    PipInteractController, ResolvedChildControl, SmartDragClassification,
    MAGNIFIER_CAPTURE_MIN_INTERVAL_MS, MAGNIFIER_CURSOR_OFFSET_DIP, MAGNIFIER_MAX_SIZE_PX,
    MAGNIFIER_MAX_ZOOM, MAGNIFIER_MIN_SIZE_PX, MAGNIFIER_MIN_ZOOM, MAGNIFIER_OVERLAY_CLASS_SUFFIX,
    MAX_CHILD_RESOLVE_DEPTH,
};
pub use layered_hwnd::{
    LayeredInputEvent, LayeredSurfaceWindow, LayeredWindowOptions, OverlayCursorKind,
    OverlayMouseButton, MAX_INPUT_QUEUE_CAPACITY,
};
pub use manager::{AutoMoveCallback, OverlayManager};
pub use pip::{
    compute_aspect_locked_corner_resize, compute_crop_pixel_rect, compute_hover_zoom_rect,
    hit_test_pip_corner, DwmThumbnailGuard, PipCommand, PipCorner, PipHostInputEvent,
    PipHostWindow, PipManager, PipMiniBarButton, PipSessionSnapshot, PIP_CORNER_HIT_SIZE_DIP,
    PIP_DEFAULT_MAX_WIDTH_DIP, PIP_DEFAULT_MIN_WIDTH_DIP, PIP_DRAG_THRESHOLD_DIP, PIP_GHOST_ALPHA,
    PIP_HOST_CLASS_NAME, PIP_MINIBAR_CLASS_SUFFIX, PIP_MIN_WIDTH_DIP, PIP_RESCUE_TOP_ZONE_DIP,
};
pub use spotlight::{
    enumerate_active_monitors, render_spotlight_surface_for_test, ActiveMonitor,
    DesktopSpotlightAdapter, SpotlightManager, SpotlightMaskRenderer, SpotlightRenderCacheKey,
    SpotlightRenderSpec, SpotlightSurfacePool, WindowSpotlightAdapter, SPOTLIGHT_PULSE_DURATION_MS,
};
pub use wheel_adjust::{WheelAdjustOverlay, WheelAdjustTickOutcome};
pub use toolbar::{
    compute_center_arrow_hotzone, compute_top_edge_hotzone, compute_trigger_hotzone,
    FilterSubPanelItem, HoverToolbarOverlay, OverlayFeatureFlags, PipSubPanelItem,
    SpotlightSubPanelItem, ToolbarCommand, ToolbarSubPanelKind, ToolbarTargetState,
    TOOLBAR_GRACE_PERIOD_MS, TOP_EDGE_OUTER_RESIZE_DIP,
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
