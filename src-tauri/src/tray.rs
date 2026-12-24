//! Native system tray icon, context menu, and left-double-click settings launcher.

use std::collections::BTreeMap;

use lumapane_core::{BatchMacroAction, HotkeyAction, HotkeyBindState, IpcError};
use tauri::menu::{Menu, MenuBuilder, MenuEvent};
use tauri::tray::{MouseButton, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, Wry};
use tracing::{error, info, warn};

use crate::commands::AppState;
use crate::request_graceful_app_exit;
use crate::settings_window::{
    open_or_focus_settings_window, open_or_focus_settings_window_at_section,
};

const MODULE_NAME: &str = "tauri::tray";
const TRAY_ICON_ID: &str = "lumapane-main-tray";

/// Tauri event emitted to instruct an open Settings Center window to switch navigation section.
pub const NAVIGATE_SECTION_EVENT: &str = "navigate-section";

/// Menu item identifier for jumping straight to Hotkeys & Macros when startup conflicts exist.
pub const MENU_ID_FIX_HOTKEY_CONFLICTS: &str = "fix_hotkey_conflicts";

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
    FixHotkeyConflicts,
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
        MENU_ID_FIX_HOTKEY_CONFLICTS => Some(TrayMenuAction::FixHotkeyConflicts),
        MENU_ID_OPEN_SETTINGS => Some(TrayMenuAction::OpenSettings),
        MENU_ID_UNTOP_ALL => Some(TrayMenuAction::UntopAll),
        MENU_ID_EXIT_ALL_PIP => Some(TrayMenuAction::ExitAllPip),
        MENU_ID_RESTORE_ALL => Some(TrayMenuAction::RestoreAll),
        MENU_ID_QUIT => Some(TrayMenuAction::Quit),
        _ => None,
    }
}

/// Counts hotkey bindings currently in conflict (`SystemConflict`, `InternalConflict`, or `Invalid`).
#[must_use]
pub fn count_hotkey_conflicts(statuses: &BTreeMap<HotkeyAction, HotkeyBindState>) -> usize {
    statuses
        .values()
        .filter(|state| {
            matches!(
                state,
                HotkeyBindState::SystemConflict { .. }
                    | HotkeyBindState::InternalConflict { .. }
                    | HotkeyBindState::Invalid { .. }
            )
        })
        .count()
}

/// Formats the localized tray tooltip text, highlighting active hotkey conflicts when present.
#[must_use]
pub fn format_tray_tooltip(conflict_count: usize, language: &str) -> String {
    let is_en = language.trim().to_ascii_lowercase().starts_with("en");
    if conflict_count > 0 {
        if is_en {
            format!("LumaPane — {conflict_count} hotkey conflict(s) detected (right-click to fix)")
        } else {
            format!("LumaPane — 有 {conflict_count} 项快捷键冲突，右键点击修复")
        }
    } else if is_en {
        "LumaPane — Lightweight Window Enhancement Engine".to_string()
    } else {
        TRAY_TOOLTIP.to_string()
    }
}

/// Localized system tray menu labels resolved from `general.language`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrayLabels {
    pub open_settings: &'static str,
    pub untop_all: &'static str,
    pub exit_all_pip: &'static str,
    pub restore_all: &'static str,
    pub quit: &'static str,
}

impl TrayLabels {
    /// Resolves localized tray menu labels for `"zh-CN"` or `"en-US"`.
    #[must_use]
    pub fn for_language(language: &str) -> Self {
        if language.trim().to_ascii_lowercase().starts_with("en") {
            Self {
                open_settings: "Open Settings Center",
                untop_all: "Untop All Windows",
                exit_all_pip: "Exit All Picture-in-Picture",
                restore_all: "Restore All Managed Windows",
                quit: "Quit LumaPane",
            }
        } else {
            Self {
                open_settings: "打开设置中心",
                untop_all: "一键解除所有置顶",
                exit_all_pip: "一键退出所有画中画",
                restore_all: "一键还原全部受管窗口",
                quit: "退出 LumaPane",
            }
        }
    }
}

fn build_tray_menu(
    app: &AppHandle,
    conflict_count: usize,
    language: &str,
) -> Result<Menu<Wry>, IpcError> {
    let is_en = language.trim().to_ascii_lowercase().starts_with("en");
    let labels = TrayLabels::for_language(language);
    let mut builder = MenuBuilder::new(app);

    if conflict_count > 0 {
        let conflict_label = if is_en {
            format!("⚠ {conflict_count} Hotkey Conflict(s) — Fix Now")
        } else {
            format!("⚠ {conflict_count} 项快捷键冲突 — 前往修复")
        };
        builder = builder
            .text(MENU_ID_FIX_HOTKEY_CONFLICTS, conflict_label)
            .separator();
    }

    builder
        .text(MENU_ID_OPEN_SETTINGS, labels.open_settings)
        .separator()
        .text(MENU_ID_UNTOP_ALL, labels.untop_all)
        .text(MENU_ID_EXIT_ALL_PIP, labels.exit_all_pip)
        .text(MENU_ID_RESTORE_ALL, labels.restore_all)
        .separator()
        .text(MENU_ID_QUIT, labels.quit)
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
        })
}

/// Builds and registers the native Windows system tray icon and context menu.
pub fn setup_tray(app: &AppHandle) -> Result<(), IpcError> {
    let (conflict_count, language) = app
        .try_state::<AppState>()
        .map(|state| {
            let conflicts = count_hotkey_conflicts(&state.coordinator.current_hotkey_statuses());
            let lang = state.coordinator.current_config().general.language.clone();
            (conflicts, lang)
        })
        .unwrap_or_else(|| (0, "zh-CN".to_string()));

    let menu = build_tray_menu(app, conflict_count, &language)?;
    let tooltip = format_tray_tooltip(conflict_count, &language);

    let builder = TrayIconBuilder::with_id(TRAY_ICON_ID)
        .icon(tauri::include_image!("icons/32x32.png"))
        .tooltip(&tooltip)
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
        conflict_count,
        "Initialized native system tray icon and context menu"
    );
    Ok(())
}

/// Refreshes the live tray icon tooltip and context menu whenever hotkey conflict count or UI language changes.
pub fn sync_tray_conflict_state(app: &AppHandle, conflict_count: usize, language: &str) {
    let Some(tray) = app.tray_by_id(TRAY_ICON_ID) else {
        return;
    };

    let tooltip = format_tray_tooltip(conflict_count, language);
    if let Err(err) = tray.set_tooltip(Some(tooltip)) {
        warn!(
            module = MODULE_NAME,
            action = "update_tray_tooltip_failed",
            error = %err,
            "Failed to update native tray tooltip"
        );
    }

    match build_tray_menu(app, conflict_count, language) {
        Ok(menu) => {
            if let Err(err) = tray.set_menu(Some(menu)) {
                warn!(
                    module = MODULE_NAME,
                    action = "update_tray_menu_failed",
                    error = %err,
                    "Failed to update native tray context menu"
                );
            }
        }
        Err(err) => {
            warn!(
                module = MODULE_NAME,
                action = "rebuild_tray_menu_failed",
                error = %err.message,
                "Failed to rebuild native tray context menu"
            );
        }
    }
}

fn handle_tray_menu_event(app: &AppHandle, event: MenuEvent) {
    let Some(action) = classify_tray_menu_id(event.id().as_ref()) else {
        return;
    };

    match action {
        TrayMenuAction::FixHotkeyConflicts => {
            if let Err(err) = open_or_focus_settings_window_at_section(app, Some("hotkeys-macros"))
            {
                warn!(
                    module = MODULE_NAME,
                    action = "tray_fix_conflicts_open_settings_failed",
                    trace_id = %err.trace_id,
                    error = %err.message,
                    "Failed to open Hotkeys & Macros settings page from tray conflict menu item"
                );
            }
        }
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
    fn tray_menu_ids_classify_all_actions_and_reject_unknown() {
        assert_eq!(
            classify_tray_menu_id(MENU_ID_FIX_HOTKEY_CONFLICTS),
            Some(TrayMenuAction::FixHotkeyConflicts)
        );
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

    #[test]
    fn tray_labels_resolve_for_zh_and_en() {
        let zh = TrayLabels::for_language("zh-CN");
        assert_eq!(zh.open_settings, "打开设置中心");
        assert_eq!(zh.quit, "退出 LumaPane");

        let en = TrayLabels::for_language("en-US");
        assert_eq!(en.open_settings, "Open Settings Center");
        assert_eq!(en.quit, "Quit LumaPane");
    }

    #[test]
    fn tray_tooltip_reflects_conflict_count_and_language() {
        assert_eq!(format_tray_tooltip(0, "zh-CN"), TRAY_TOOLTIP);
        assert!(format_tray_tooltip(3, "zh-CN").contains("3 项快捷键冲突"));
        assert!(format_tray_tooltip(0, "en-US").contains("Lightweight Window Enhancement Engine"));
        assert!(format_tray_tooltip(2, "en-US").contains("2 hotkey conflict"));
    }
}
