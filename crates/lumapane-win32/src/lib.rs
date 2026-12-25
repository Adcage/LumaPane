//! Native Windows Win32 kernel and system integration layer for LumaPane.
//!
//! Owns the dedicated Win32 message pump, `SetWinEventHook` subscription, DWM
//! window inspection, authoritative `WindowStateRegistry`, and crash recovery
//! ledger without depending on Tauri or WebView2.

pub mod apps;
pub mod automove;
pub mod dpi;
pub mod error;
pub mod hook;
pub mod hover_timer;
pub mod kernel;
pub mod privilege;
pub mod registry;
pub mod window;

pub use apps::{
    capture_foreground_or_popup_owner, enumerate_running_apps, enumerate_running_process_names,
    extract_window_or_exe_icon_data_url, extract_window_or_exe_icon_premultiplied_bgra32,
    resolve_exe_name_by_pid,
};
pub use automove::{
    compute_content_density, cubic_ease_out, generate_eight_candidate_rects,
    pick_best_whitespace_candidate, AutoMoveEngine, AutoMoveItemDescriptor, AutoMoveItemKey,
    DesktopDensitySampler, AUTO_MOVE_DENSITY_THRESHOLD, AUTO_MOVE_HOVER_GUARD_PX,
    AUTO_MOVE_MIN_IMPROVEMENT, AUTO_MOVE_POLL_INTERVAL_MS, AUTO_MOVE_SAMPLE_SIZE,
    AUTO_MOVE_SLIDE_DURATION_MS,
};
pub use dpi::{
    get_dpi_for_hwnd, get_monitor_bounds_for_hwnd, get_virtual_screen_bounds, hwnd_from_id,
    id_from_hwnd, scale_dip_to_px, scale_dip_to_px_f32, MonitorBounds, BASE_DPI,
};
pub use error::{Win32Error, Win32Result};
pub use hook::{WinEventHookGuard, WinEventNotification, KERNEL_WINEVENT_RANGES};
pub use hover_timer::{HoverOpacityAnimator, HOVER_ANIM_INTERVAL_MS, HOVER_POLL_INTERVAL_MS};
pub use kernel::{
    find_click_through_window_at_point, parsed_hotkey_to_hold_spec, KernelHandle,
    KernelSpawnOptions, NoopOverlayController, OverlayConfigMutationCallback, OverlayController,
    PipOverlayAction, RememberedAppStateCallback, ToggleOrSet, WheelHoldKeySpec,
    KERNEL_MESSAGE_WINDOW_CLASS, SAVED_PROFILE_APPLY_DELAY_MS, UI_HIGH_FREQ_INTERVAL_MS,
    UI_PERIODIC_INTERVAL_MS, WM_APP_WAKE,
};
pub use lumapane_core::{
    SpotlightScope, SpotlightShape, WindowFilterToggleKind, WindowShaderEffects,
};
pub use privilege::{
    apply_autostart_policy, build_admin_autostart_task_xml, build_elevated_relaunch_params,
    format_registry_autostart_command, get_hkcu_run_entry, is_current_process_elevated,
    parse_startup_cli_flags, register_admin_autostart_task, remove_hkcu_run_entry,
    request_uac_elevation_relaunch, set_hkcu_run_entry, sync_system_autostart,
    unregister_admin_autostart_task, wait_for_process_exit, AutostartConfigTarget, StartupCliFlags,
    RUN_REGISTRY_SUBKEY, RUN_REGISTRY_VALUE_NAME, TASK_SCHEDULER_FOLDER, TASK_SCHEDULER_NAME,
};
pub use registry::{
    alpha_to_percent, percent_to_alpha, reconcile_crash_ledger_on_startup, set_taskbar_tab_visible,
    ManagedWindowEntry, OriginalWindowStyle, WindowStateRegistry,
};
pub use window::{
    enumerate_visible_top_level_windows, get_caption_minimize_rect, get_extended_frame_bounds,
    get_window_class_name, get_window_pid, get_window_process_info, get_window_rect_raw,
    get_window_title, is_eligible_target_window, is_eligible_target_window_with_pid_policy,
    is_screenshot_capture_signature, is_screenshot_capture_window,
    is_shell_or_system_blacklisted_class, is_valid_window, is_window_cloaked, is_window_fullscreen,
    is_window_maximized, is_window_minimized, is_window_visible, is_windows_11_or_newer,
    query_system_appearance, query_system_appearance_cached, query_window_corner_kind,
    show_tray_balloon_notification, SystemAppearance, WindowCornerKind, WindowProcessInfo,
    DEFAULT_ACCENT_RGB, LUMAPANE_OVERLAY_CLASS_PREFIX,
};

/// Returns the crate semantic version compiled into this binary.
#[must_use]
pub fn crate_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// Returns the linked `lumapane-core` crate version.
#[must_use]
pub fn core_version() -> &'static str {
    lumapane_core::crate_version()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_match_workspace() {
        assert_eq!(crate_version(), core_version());
    }
}
