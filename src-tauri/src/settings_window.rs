//! On-demand Mica settings window builder and close-to-destroy lifecycle.
//!
//! `tauri.conf.json` configures `"windows": []` so startup spawns zero `msedgewebview2.exe`
//! processes. Opening Settings dynamically creates `"settings"`, applies Windows 11 Mica
//! (falling back gracefully to Acrylic or solid theme canvas on older systems), and destroys
//! the WebView2 controller completely on close while keeping the resident tray daemon alive.

use lumapane_core::IpcError;
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent};
use tracing::{debug, error, info, warn};

use crate::commands::AppState;
use crate::tray::NAVIGATE_SECTION_EVENT;

const MODULE_NAME: &str = "tauri::settings_window";

/// Canonical Tauri window label matching `src-tauri/capabilities/default.json`.
pub const SETTINGS_WINDOW_LABEL: &str = "settings";

/// User-facing window title for the Settings Center.
pub const SETTINGS_WINDOW_TITLE: &str = "LumaPane 设置中心";

/// Default logical inner width of the Settings Center window.
pub const SETTINGS_DEFAULT_WIDTH: f64 = 960.0;

/// Default logical inner height of the Settings Center window.
pub const SETTINGS_DEFAULT_HEIGHT: f64 = 660.0;

/// Minimum logical inner width of the Settings Center window.
pub const SETTINGS_MIN_WIDTH: f64 = 800.0;

/// Minimum logical inner height of the Settings Center window.
pub const SETTINGS_MIN_HEIGHT: f64 = 560.0;

/// Pure decision helper determining whether `RunEvent::ExitRequested` must call `api.prevent_exit()`.
#[must_use]
pub const fn should_prevent_daemon_exit(explicit_quit_requested: bool) -> bool {
    !explicit_quit_requested
}

/// Focuses the existing `"settings"` WebView2 window or builds a new Mica-styled one on demand.
pub fn open_or_focus_settings_window(app: &AppHandle) -> Result<(), IpcError> {
    open_or_focus_settings_window_at_section(app, None)
}

/// Focuses or builds the `"settings"` WebView2 window and optionally navigates directly to `section`.
pub fn open_or_focus_settings_window_at_section(
    app: &AppHandle,
    section: Option<&str>,
) -> Result<(), IpcError> {
    if let Some(existing) = app.get_webview_window(SETTINGS_WINDOW_LABEL) {
        let _ = existing.unminimize();
        let _ = existing.show();
        let _ = existing.set_focus();
        if let Some(sec) = section {
            let _ = app.emit(NAVIGATE_SECTION_EVENT, sec);
        }
        debug!(
            module = MODULE_NAME,
            action = "focus_existing_settings_window",
            section = section.unwrap_or(""),
            "Focused existing Settings Center WebView2 window"
        );
        return Ok(());
    }

    let url = match section {
        Some(sec) if !sec.is_empty() => format!("index.html?section={sec}"),
        _ => "index.html".to_string(),
    };

    let window = WebviewWindowBuilder::new(
        app,
        SETTINGS_WINDOW_LABEL,
        WebviewUrl::App(url.into()),
    )
    .title(SETTINGS_WINDOW_TITLE)
    .inner_size(SETTINGS_DEFAULT_WIDTH, SETTINGS_DEFAULT_HEIGHT)
    .min_inner_size(SETTINGS_MIN_WIDTH, SETTINGS_MIN_HEIGHT)
    .center()
    .decorations(true)
    .transparent(true)
    .focused(true)
    .build()
    .map_err(|err| {
        let ipc_err = IpcError::new("WINDOW_BUILD_ERROR", format!("创建设置中心窗口失败：{err}"));
        error!(
            module = MODULE_NAME,
            action = "create_settings_window_failed",
            trace_id = %ipc_err.trace_id,
            error = %err,
            "Failed to build on-demand Settings WebView2 window"
        );
        ipc_err
    })?;

    if let Err(err) = window.set_icon(tauri::include_image!("icons/128x128.png")) {
        warn!(
            module = MODULE_NAME,
            action = "set_settings_window_icon_failed",
            error = %err,
            "Failed to assign high-DPI icon to Settings Center window"
        );
    }

    apply_settings_vibrancy(&window);
    attach_destroy_on_close_handler(app, &window);

    info!(
        module = MODULE_NAME,
        action = "open_settings_window",
        "Created on-demand Mica Settings Center WebView2 window"
    );
    Ok(())
}

fn apply_settings_vibrancy(window: &WebviewWindow) {
    if let Err(mica_err) = window_vibrancy::apply_mica(window, None) {
        debug!(
            module = MODULE_NAME,
            action = "apply_mica_fallback",
            error = %mica_err,
            "Mica backdrop not supported on current OS build; attempting Acrylic fallback"
        );
        if let Err(acrylic_err) = window_vibrancy::apply_acrylic(window, None) {
            debug!(
                module = MODULE_NAME,
                action = "apply_acrylic_fallback",
                error = %acrylic_err,
                "Acrylic backdrop unavailable; falling back to solid theme surface"
            );
        }
    }
}

fn resume_suspended_hotkeys_if_needed(app_handle: &AppHandle) {
    if let Some(state) = app_handle.try_state::<AppState>() {
        if state.hotkeys.is_suspended() {
            let cfg = state.coordinator.current_config();
            if let Some(statuses) = state.hotkeys.set_suspended(app_handle, false, &cfg.hotkeys) {
                state.coordinator.update_hotkey_statuses(statuses.clone());
                crate::tray::sync_tray_conflict_state(
                    app_handle,
                    crate::tray::count_hotkey_conflicts(&statuses),
                    &cfg.general.language,
                );
            }
        }
    }
}

fn attach_destroy_on_close_handler(app: &AppHandle, window: &WebviewWindow) {
    let app_handle = app.clone();
    let window_for_close = window.clone();

    window.on_window_event(move |event| match event {
        WindowEvent::CloseRequested { api, .. } => {
            api.prevent_close();
            resume_suspended_hotkeys_if_needed(&app_handle);

            if let Some(state) = app_handle.try_state::<AppState>() {
                if let Err(err) = state.coordinator.saver().flush_now() {
                    warn!(
                        module = MODULE_NAME,
                        action = "flush_config_on_settings_close",
                        error = %err,
                        "Failed to flush pending config write before destroying settings window"
                    );
                }
            }

            if let Err(err) = window_for_close.destroy() {
                warn!(
                    module = MODULE_NAME,
                    action = "destroy_settings_window_failed",
                    error = %err,
                    "Failed to destroy Settings WebView2 window on close request"
                );
            } else {
                info!(
                    module = MODULE_NAME,
                    action = "destroy_settings_window",
                    "Destroyed Settings WebView2 window to release WebView2 child processes"
                );
            }
        }
        WindowEvent::Destroyed => {
            resume_suspended_hotkeys_if_needed(&app_handle);
        }
        _ => {}
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_window_constants_and_daemon_keepalive_policy() {
        assert_eq!(SETTINGS_WINDOW_LABEL, "settings");
        assert_eq!(SETTINGS_DEFAULT_WIDTH, 960.0);
        assert_eq!(SETTINGS_DEFAULT_HEIGHT, 660.0);
        assert_eq!(SETTINGS_MIN_WIDTH, 800.0);
        assert_eq!(SETTINGS_MIN_HEIGHT, 560.0);

        assert!(should_prevent_daemon_exit(false));
        assert!(!should_prevent_daemon_exit(true));
    }
}
