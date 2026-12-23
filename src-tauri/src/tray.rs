//! Native system tray icon, context menu, and left-double-click settings launcher.

use lumapane_core::{BatchMacroAction, IpcError};
use tauri::menu::{MenuBuilder, MenuEvent};
use tauri::tray::{MouseButton, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager};
use tracing::{error, info, warn};

use crate::commands::AppState;
use crate::request_graceful_app_exit;
use crate::settings_window::open_or_focus_settings_window;

const MODULE_NAME: &str = "tauri::tray";
const TRAY_ICON_ID: &str = "lumapane-main-tray";

/// Menu item identifier for opening or focusing the Settings Center.
pub const MENU_ID_OPEN_SETTINGS: &str = "open_settings";

/// Menu item identifier for clearing Always-on-Top across all managed windows.
pub const MENU_ID_UNTOP_ALL: &str = "untop_all";

/// Menu item identifier for closing all active Picture-in-Picture overlays.
pub const MENU_ID_EXIT_ALL_PIP: &str = "exit_all_pip";

/// Menu item identifier for restoring every managed external window to its baseline state.
pub const MENU_ID_RESTORE_ALL: &str = "restore_all";

/// Menu item identifier for exiting the LumaPane daemon cleanly.
pub const MENU_ID_QUIT: &str = "quit";

/// Native system tray tooltip text.
pub const TRAY_TOOLTIP: &str = "LumaPane — 轻量窗口增强引擎";

/// Strongly-typed action routed from a tray context menu click.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayMenuAction {
    OpenSettings,
    UntopAll,
    ExitAllPip,
    RestoreAll,
    Quit,
}

/// Maps a Tauri tray menu item ID string to a [`TrayMenuAction`].
#[must_use]
pub fn classify_tray_menu_id(menu_id: &str) -> Option<TrayMenuAction> {
    match menu_id {
        MENU_ID_OPEN_SETTINGS => Some(TrayMenuAction::OpenSettings),
        MENU_ID_UNTOP_ALL => Some(TrayMenuAction::UntopAll),
        MENU_ID_EXIT_ALL_PIP => Some(TrayMenuAction::ExitAllPip),
        MENU_ID_RESTORE_ALL => Some(TrayMenuAction::RestoreAll),
        MENU_ID_QUIT => Some(TrayMenuAction::Quit),
        _ => None,
    }
}

/// Builds and registers the native Windows system tray icon and context menu.
pub fn setup_tray(app: &AppHandle) -> Result<(), IpcError> {
    let menu = MenuBuilder::new(app)
        .text(MENU_ID_OPEN_SETTINGS, "打开设置中心")
        .separator()
        .text(MENU_ID_UNTOP_ALL, "一键解除所有置顶")
        .text(MENU_ID_EXIT_ALL_PIP, "一键退出所有画中画")
        .text(MENU_ID_RESTORE_ALL, "一键还原全部受管窗口")
        .separator()
        .text(MENU_ID_QUIT, "退出 LumaPane")
        .build()
        .map_err(|err| {
            let ipc_err = IpcError::new("TRAY_MENU_ERROR", format!("构建系统托盘菜单失败：{err}"));
            error!(
                module = MODULE_NAME,
                action = "build_tray_menu_failed",
                trace_id = %ipc_err.trace_id,
                error = %err,
                "Failed to build native system tray menu"
            );
            ipc_err
        })?;

    let mut builder = TrayIconBuilder::with_id(TRAY_ICON_ID)
        .tooltip(TRAY_TOOLTIP)
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(handle_tray_menu_event)
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::DoubleClick {
                button: MouseButton::Left,
                ..
            } = event
            {
                if let Err(err) = open_or_focus_settings_window(tray.app_handle()) {
                    warn!(
                        module = MODULE_NAME,
                        action = "tray_double_click_open_settings_failed",
                        trace_id = %err.trace_id,
                        error = %err.message,
                        "Failed to open settings window from tray double-click"
                    );
                }
            }
        });

    if let Some(icon) = app.default_window_icon().cloned() {
        builder = builder.icon(icon);
    }

    builder.build(app).map_err(|err| {
        let ipc_err = IpcError::new("TRAY_BUILD_ERROR", format!("初始化系统托盘图标失败：{err}"));
        error!(
            module = MODULE_NAME,
            action = "build_tray_icon_failed",
            trace_id = %ipc_err.trace_id,
            error = %err,
            "Failed to build native system tray icon"
        );
        ipc_err
    })?;

    info!(
        module = MODULE_NAME,
        action = "setup_tray",
        "Initialized native system tray icon and context menu"
    );
    Ok(())
}

fn handle_tray_menu_event(app: &AppHandle, event: MenuEvent) {
    let Some(action) = classify_tray_menu_id(event.id().as_ref()) else {
        return;
    };

    match action {
        TrayMenuAction::OpenSettings => {
            if let Err(err) = open_or_focus_settings_window(app) {
                warn!(
                    module = MODULE_NAME,
                    action = "tray_open_settings_failed",
                    trace_id = %err.trace_id,
                    error = %err.message,
                    "Failed to open settings window from tray menu"
                );
            }
        }
        TrayMenuAction::UntopAll => {
            if let Some(state) = app.try_state::<AppState>() {
                if let Err(err) = state.kernel.run_batch_macro(BatchMacroAction::UntopAll) {
                    warn!(
                        module = MODULE_NAME,
                        action = "tray_untop_all_failed",
                        error = %err,
                        "Failed to run UntopAll batch macro from tray menu"
                    );
                } else {
                    info!(
                        module = MODULE_NAME,
                        action = "tray_untop_all",
                        "Triggered UntopAll batch macro from tray menu"
                    );
                }
            }
        }
        TrayMenuAction::ExitAllPip => {
            if let Some(state) = app.try_state::<AppState>() {
                if let Err(err) = state.kernel.run_batch_macro(BatchMacroAction::ExitAllPip) {
                    warn!(
                        module = MODULE_NAME,
                        action = "tray_exit_all_pip_failed",
                        error = %err,
                        "Failed to run ExitAllPip batch macro from tray menu"
                    );
                } else {
                    info!(
                        module = MODULE_NAME,
                        action = "tray_exit_all_pip",
                        "Triggered ExitAllPip batch macro from tray menu"
                    );
                }
            }
        }
        TrayMenuAction::RestoreAll => {
            if let Some(state) = app.try_state::<AppState>() {
                match state.kernel.restore_all_windows() {
                    Ok(restored_count) => {
                        info!(
                            module = MODULE_NAME,
                            action = "tray_restore_all",
                            restored_count,
                            "Restored all managed external windows from tray menu"
                        );
                    }
                    Err(err) => {
                        warn!(
                            module = MODULE_NAME,
                            action = "tray_restore_all_failed",
                            error = %err,
                            "Failed to restore all windows from tray menu"
                        );
                    }
                }
            }
        }
        TrayMenuAction::Quit => {
            info!(
                module = MODULE_NAME,
                action = "tray_quit_requested",
                "User requested application exit from system tray menu"
            );
            request_graceful_app_exit(app);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_menu_ids_classify_all_five_actions_and_reject_unknown() {
        assert_eq!(
            classify_tray_menu_id(MENU_ID_OPEN_SETTINGS),
            Some(TrayMenuAction::OpenSettings)
        );
        assert_eq!(
            classify_tray_menu_id(MENU_ID_UNTOP_ALL),
            Some(TrayMenuAction::UntopAll)
        );
        assert_eq!(
            classify_tray_menu_id(MENU_ID_EXIT_ALL_PIP),
            Some(TrayMenuAction::ExitAllPip)
        );
        assert_eq!(
            classify_tray_menu_id(MENU_ID_RESTORE_ALL),
            Some(TrayMenuAction::RestoreAll)
        );
        assert_eq!(
            classify_tray_menu_id(MENU_ID_QUIT),
            Some(TrayMenuAction::Quit)
        );
        assert_eq!(classify_tray_menu_id("unknown_item"), None);
    }
}
