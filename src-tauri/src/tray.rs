//! Native system tray icon, context menu, and left-double-click settings launcher.

use std::collections::BTreeMap;

use lumapane_core::{
    BatchMacroAction, HotkeyAction, HotkeyBindState, IpcError, SettingsAccentColor,
    SettingsThemeMode,
};
use serde_json::json;
use tauri::menu::{CheckMenuItemBuilder, Menu, MenuBuilder, MenuEvent, SubmenuBuilder};
use tauri::tray::{MouseButton, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, Wry};
use tracing::{error, info, warn};

use crate::commands::{
    emit_config_updated, forward_config_to_kernel, maybe_sync_os_autostart, AppState,
};
use crate::request_graceful_app_exit;
use crate::settings_window::{
    open_or_focus_settings_window, open_or_focus_settings_window_at_section,
    sync_open_settings_window_appearance,
};

const MODULE_NAME: &str = "tauri::tray";
const TRAY_ICON_ID: &str = "lumapane-main-tray";

/// Tauri event emitted to instruct an open Settings Center window to switch navigation section.
pub const NAVIGATE_SECTION_EVENT: &str = "navigate-section";

/// Menu item identifier for jumping straight to Hotkeys & Macros when startup conflicts exist.
pub const MENU_ID_FIX_HOTKEY_CONFLICTS: &str = "fix_hotkey_conflicts";

/// Menu item identifier for opening or focusing the Settings Center.
pub const MENU_ID_OPEN_SETTINGS: &str = "open_settings";

/// Menu item identifiers for switching Settings Center theme mode from the system tray.
pub const MENU_ID_SETTINGS_THEME_SYSTEM: &str = "settings_theme_system";
pub const MENU_ID_SETTINGS_THEME_LIGHT: &str = "settings_theme_light";
pub const MENU_ID_SETTINGS_THEME_DARK: &str = "settings_theme_dark";

/// Menu item identifiers for switching Settings Center accent color from the system tray.
pub const MENU_ID_SETTINGS_ACCENT_BLUE: &str = "settings_accent_blue";
pub const MENU_ID_SETTINGS_ACCENT_CYAN: &str = "settings_accent_cyan";
pub const MENU_ID_SETTINGS_ACCENT_EMERALD: &str = "settings_accent_emerald";
pub const MENU_ID_SETTINGS_ACCENT_AMBER: &str = "settings_accent_amber";
pub const MENU_ID_SETTINGS_ACCENT_CORAL: &str = "settings_accent_coral";
pub const MENU_ID_SETTINGS_ACCENT_VIOLET: &str = "settings_accent_violet";

/// Menu item identifier for clearing Always-on-Top across all managed windows.
pub const MENU_ID_UNTOP_ALL: &str = "untop_all";

/// Menu item identifier for closing all active Picture-in-Picture overlays.
pub const MENU_ID_EXIT_ALL_PIP: &str = "exit_all_pip";

/// Menu item identifier for restoring every managed external window to its baseline state.
pub const MENU_ID_RESTORE_ALL: &str = "restore_all";

/// Menu item identifier for exiting the LumaPane daemon cleanly.
pub const MENU_ID_QUIT: &str = "quit";

/// Native system tray tooltip text (Simplified Chinese default).
pub const TRAY_TOOLTIP: &str = "LumaPane — 轻量窗口增强引擎";

/// Canonical tray localization bucket matching frontend `SupportedLocale`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayLocale {
    ZhCn,
    ZhTw,
    EnUs,
    KoKr,
    DeDe,
}

impl TrayLocale {
    /// Resolves any BCP-47 language tag to one of the 5 supported tray locales.
    #[must_use]
    pub fn from_language(language: &str) -> Self {
        let lower = language.trim().to_ascii_lowercase();
        if lower == "zh-tw"
            || lower == "zh-hk"
            || lower == "zh-mo"
            || lower.starts_with("zh-hant")
        {
            Self::ZhTw
        } else if lower.starts_with("ko") {
            Self::KoKr
        } else if lower.starts_with("de") {
            Self::DeDe
        } else if lower.starts_with("en") {
            Self::EnUs
        } else {
            Self::ZhCn
        }
    }
}

/// Strongly-typed action routed from a tray context menu click.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayMenuAction {
    FixHotkeyConflicts,
    OpenSettings,
    SetSettingsTheme(SettingsThemeMode),
    SetSettingsAccent(SettingsAccentColor),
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
        MENU_ID_SETTINGS_THEME_SYSTEM => {
            Some(TrayMenuAction::SetSettingsTheme(SettingsThemeMode::System))
        }
        MENU_ID_SETTINGS_THEME_LIGHT => {
            Some(TrayMenuAction::SetSettingsTheme(SettingsThemeMode::Light))
        }
        MENU_ID_SETTINGS_THEME_DARK => {
            Some(TrayMenuAction::SetSettingsTheme(SettingsThemeMode::Dark))
        }
        MENU_ID_SETTINGS_ACCENT_BLUE => {
            Some(TrayMenuAction::SetSettingsAccent(SettingsAccentColor::Blue))
        }
        MENU_ID_SETTINGS_ACCENT_CYAN => {
            Some(TrayMenuAction::SetSettingsAccent(SettingsAccentColor::Cyan))
        }
        MENU_ID_SETTINGS_ACCENT_EMERALD => {
            Some(TrayMenuAction::SetSettingsAccent(SettingsAccentColor::Emerald))
        }
        MENU_ID_SETTINGS_ACCENT_AMBER => {
            Some(TrayMenuAction::SetSettingsAccent(SettingsAccentColor::Amber))
        }
        MENU_ID_SETTINGS_ACCENT_CORAL => {
            Some(TrayMenuAction::SetSettingsAccent(SettingsAccentColor::Coral))
        }
        MENU_ID_SETTINGS_ACCENT_VIOLET => {
            Some(TrayMenuAction::SetSettingsAccent(SettingsAccentColor::Violet))
        }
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
    let locale = TrayLocale::from_language(language);
    if conflict_count > 0 {
        match locale {
            TrayLocale::ZhCn => {
                format!("LumaPane — 有 {conflict_count} 项快捷键冲突，右键点击修复")
            }
            TrayLocale::ZhTw => {
                format!("LumaPane — 偵測到 {conflict_count} 項快速鍵衝突，右鍵點擊修復")
            }
            TrayLocale::EnUs => {
                format!("LumaPane — {conflict_count} hotkey conflict(s) detected (right-click to fix)")
            }
            TrayLocale::KoKr => {
                format!("LumaPane — 단축키 충돌 {conflict_count}건 감지됨 (우클릭으로 수정)")
            }
            TrayLocale::DeDe => {
                format!("LumaPane — {conflict_count} Tastenkürzel-Konflikt(e) erkannt (Rechtsklick zum Beheben)")
            }
        }
    } else {
        match locale {
            TrayLocale::ZhCn => TRAY_TOOLTIP.to_string(),
            TrayLocale::ZhTw => "LumaPane — 輕量視窗增強引擎".to_string(),
            TrayLocale::EnUs => "LumaPane — Lightweight Window Enhancement Engine".to_string(),
            TrayLocale::KoKr => "LumaPane — 경량 창 생산성 향상 엔진".to_string(),
            TrayLocale::DeDe => "LumaPane — Leichtgewichtige Fenster-Produktivitäts-Engine".to_string(),
        }
    }
}

fn format_conflict_menu_label(conflict_count: usize, locale: TrayLocale) -> String {
    match locale {
        TrayLocale::ZhCn => format!("⚠ {conflict_count} 项快捷键冲突 — 前往修复"),
        TrayLocale::ZhTw => format!("⚠ {conflict_count} 項快速鍵衝突 — 前往修復"),
        TrayLocale::EnUs => format!("⚠ {conflict_count} Hotkey Conflict(s) — Fix Now"),
        TrayLocale::KoKr => format!("⚠ 단축키 충돌 {conflict_count}건 — 지금 수정"),
        TrayLocale::DeDe => format!("⚠ {conflict_count} Tastenkürzel-Konflikt(e) — Jetzt beheben"),
    }
}

/// Localized system tray menu labels resolved from `general.language`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrayLabels {
    pub open_settings: &'static str,
    pub theme_submenu: &'static str,
    pub theme_mode_system: &'static str,
    pub theme_mode_light: &'static str,
    pub theme_mode_dark: &'static str,
    pub accent_blue: &'static str,
    pub accent_cyan: &'static str,
    pub accent_emerald: &'static str,
    pub accent_amber: &'static str,
    pub accent_coral: &'static str,
    pub accent_violet: &'static str,
    pub untop_all: &'static str,
    pub exit_all_pip: &'static str,
    pub restore_all: &'static str,
    pub quit: &'static str,
}

impl TrayLabels {
    /// Resolves localized tray menu labels for all supported locales.
    #[must_use]
    pub fn for_language(language: &str) -> Self {
        match TrayLocale::from_language(language) {
            TrayLocale::ZhCn => Self {
                open_settings: "打开设置中心",
                theme_submenu: "设置窗主题配色",
                theme_mode_system: "外观：跟随系统",
                theme_mode_light: "外观：浅色",
                theme_mode_dark: "外观：深色",
                accent_blue: "配色：云母蓝",
                accent_cyan: "配色：晴空青",
                accent_emerald: "配色：翡翠绿",
                accent_amber: "配色：琥珀金",
                accent_coral: "配色：珊瑚红",
                accent_violet: "配色：紫罗兰",
                untop_all: "一键解除所有置顶",
                exit_all_pip: "一键退出所有画中画",
                restore_all: "一键还原全部受管窗口",
                quit: "退出 LumaPane",
            },
            TrayLocale::ZhTw => Self {
                open_settings: "開啟設定中心",
                theme_submenu: "設定視窗主題配色",
                theme_mode_system: "外觀：跟隨系統",
                theme_mode_light: "外觀：淺色",
                theme_mode_dark: "外觀：深色",
                accent_blue: "配色：雲母藍",
                accent_cyan: "配色：晴空青",
                accent_emerald: "配色：翡翠綠",
                accent_amber: "配色：琥珀金",
                accent_coral: "配色：珊瑚紅",
                accent_violet: "配色：紫羅蘭",
                untop_all: "一鍵解除所有置頂",
                exit_all_pip: "一鍵結束所有畫中畫",
                restore_all: "一鍵還原全部受管視窗",
                quit: "結束 LumaPane",
            },
            TrayLocale::EnUs => Self {
                open_settings: "Open Settings Center",
                theme_submenu: "Settings Window Theme",
                theme_mode_system: "Mode: Follow System",
                theme_mode_light: "Mode: Light",
                theme_mode_dark: "Mode: Dark",
                accent_blue: "Accent: Mica Blue",
                accent_cyan: "Accent: Sky Cyan",
                accent_emerald: "Accent: Emerald Green",
                accent_amber: "Accent: Amber Gold",
                accent_coral: "Accent: Coral Red",
                accent_violet: "Accent: Violet",
                untop_all: "Untop All Windows",
                exit_all_pip: "Exit All Picture-in-Picture",
                restore_all: "Restore All Managed Windows",
                quit: "Quit LumaPane",
            },
            TrayLocale::KoKr => Self {
                open_settings: "설정 센터 열기",
                theme_submenu: "설정 창 테마 색상",
                theme_mode_system: "모드: 시스템 설정 따름",
                theme_mode_light: "모드: 라이트",
                theme_mode_dark: "모드: 다크",
                accent_blue: "강조색: 마이카 블루",
                accent_cyan: "강조색: 스카이 시안",
                accent_emerald: "강조색: 에메랄드 그린",
                accent_amber: "강조색: 앰버 골드",
                accent_coral: "강조색: 코랄 레드",
                accent_violet: "강조색: 바이올렛",
                untop_all: "모든 창 항상 위 해제",
                exit_all_pip: "모든 PiP 창 닫기",
                restore_all: "관리 중인 모든 창 복원",
                quit: "LumaPane 종료",
            },
            TrayLocale::DeDe => Self {
                open_settings: "Einstellungszentrale öffnen",
                theme_submenu: "Design des Einstellungsfensters",
                theme_mode_system: "Modus: Systemstandard",
                theme_mode_light: "Modus: Hell",
                theme_mode_dark: "Modus: Dunkel",
                accent_blue: "Akzent: Mica-Blau",
                accent_cyan: "Akzent: Himmel-Cyan",
                accent_emerald: "Akzent: Smaragdgrün",
                accent_amber: "Akzent: Bernsteingold",
                accent_coral: "Akzent: Korallenrot",
                accent_violet: "Akzent: Violett",
                untop_all: "Alle Fenster-Fixierungen aufheben",
                exit_all_pip: "Alle Bild-in-Bild-Fenster schließen",
                restore_all: "Alle verwalteten Fenster wiederherstellen",
                quit: "LumaPane beenden",
            },
        }
    }
}

fn build_tray_menu(
    app: &AppHandle,
    conflict_count: usize,
    language: &str,
    settings_theme: SettingsThemeMode,
    settings_accent: SettingsAccentColor,
) -> Result<Menu<Wry>, IpcError> {
    let locale = TrayLocale::from_language(language);
    let labels = TrayLabels::for_language(language);
    let mut builder = MenuBuilder::new(app);

    if conflict_count > 0 {
        let conflict_label = format_conflict_menu_label(conflict_count, locale);
        builder = builder
            .text(MENU_ID_FIX_HOTKEY_CONFLICTS, conflict_label)
            .separator();
    }

    let theme_system = CheckMenuItemBuilder::with_id(
        MENU_ID_SETTINGS_THEME_SYSTEM,
        labels.theme_mode_system,
    )
    .checked(settings_theme == SettingsThemeMode::System)
    .build(app)
    .map_err(|err| IpcError::new("TRAY_MENU_ERROR", format!("构建主题菜单失败：{err}")))?;

    let theme_light = CheckMenuItemBuilder::with_id(
        MENU_ID_SETTINGS_THEME_LIGHT,
        labels.theme_mode_light,
    )
    .checked(settings_theme == SettingsThemeMode::Light)
    .build(app)
    .map_err(|err| IpcError::new("TRAY_MENU_ERROR", format!("构建主题菜单失败：{err}")))?;

    let theme_dark = CheckMenuItemBuilder::with_id(
        MENU_ID_SETTINGS_THEME_DARK,
        labels.theme_mode_dark,
    )
    .checked(settings_theme == SettingsThemeMode::Dark)
    .build(app)
    .map_err(|err| IpcError::new("TRAY_MENU_ERROR", format!("构建主题菜单失败：{err}")))?;

    let accent_blue = CheckMenuItemBuilder::with_id(MENU_ID_SETTINGS_ACCENT_BLUE, labels.accent_blue)
        .checked(settings_accent == SettingsAccentColor::Blue)
        .build(app)
        .map_err(|err| IpcError::new("TRAY_MENU_ERROR", format!("构建配色菜单失败：{err}")))?;

    let accent_cyan = CheckMenuItemBuilder::with_id(MENU_ID_SETTINGS_ACCENT_CYAN, labels.accent_cyan)
        .checked(settings_accent == SettingsAccentColor::Cyan)
        .build(app)
        .map_err(|err| IpcError::new("TRAY_MENU_ERROR", format!("构建配色菜单失败：{err}")))?;

    let accent_emerald =
        CheckMenuItemBuilder::with_id(MENU_ID_SETTINGS_ACCENT_EMERALD, labels.accent_emerald)
            .checked(settings_accent == SettingsAccentColor::Emerald)
            .build(app)
            .map_err(|err| IpcError::new("TRAY_MENU_ERROR", format!("构建配色菜单失败：{err}")))?;

    let accent_amber =
        CheckMenuItemBuilder::with_id(MENU_ID_SETTINGS_ACCENT_AMBER, labels.accent_amber)
            .checked(settings_accent == SettingsAccentColor::Amber)
            .build(app)
            .map_err(|err| IpcError::new("TRAY_MENU_ERROR", format!("构建配色菜单失败：{err}")))?;

    let accent_coral =
        CheckMenuItemBuilder::with_id(MENU_ID_SETTINGS_ACCENT_CORAL, labels.accent_coral)
            .checked(settings_accent == SettingsAccentColor::Coral)
            .build(app)
            .map_err(|err| IpcError::new("TRAY_MENU_ERROR", format!("构建配色菜单失败：{err}")))?;

    let accent_violet =
        CheckMenuItemBuilder::with_id(MENU_ID_SETTINGS_ACCENT_VIOLET, labels.accent_violet)
            .checked(settings_accent == SettingsAccentColor::Violet)
            .build(app)
            .map_err(|err| IpcError::new("TRAY_MENU_ERROR", format!("构建配色菜单失败：{err}")))?;

    let theme_submenu = SubmenuBuilder::new(app, labels.theme_submenu)
        .item(&theme_system)
        .item(&theme_light)
        .item(&theme_dark)
        .separator()
        .item(&accent_blue)
        .item(&accent_cyan)
        .item(&accent_emerald)
        .item(&accent_amber)
        .item(&accent_coral)
        .item(&accent_violet)
        .build()
        .map_err(|err| IpcError::new("TRAY_MENU_ERROR", format!("构建主题子菜单失败：{err}")))?;

    builder
        .text(MENU_ID_OPEN_SETTINGS, labels.open_settings)
        .item(&theme_submenu)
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

fn current_tray_appearance_from_state(app: &AppHandle) -> (SettingsThemeMode, SettingsAccentColor) {
    app.try_state::<AppState>()
        .map(|state| {
            let cfg = state.coordinator.current_config();
            (cfg.general.settings_theme, cfg.general.settings_accent)
        })
        .unwrap_or_default()
}

/// Builds and registers the native Windows system tray icon and context menu.
pub fn setup_tray(app: &AppHandle) -> Result<(), IpcError> {
    let (conflict_count, language, settings_theme, settings_accent) = app
        .try_state::<AppState>()
        .map(|state| {
            let conflicts = count_hotkey_conflicts(&state.coordinator.current_hotkey_statuses());
            let cfg = state.coordinator.current_config();
            (
                conflicts,
                cfg.general.language.clone(),
                cfg.general.settings_theme,
                cfg.general.settings_accent,
            )
        })
        .unwrap_or_else(|| {
            (
                0,
                "zh-CN".to_string(),
                SettingsThemeMode::System,
                SettingsAccentColor::Blue,
            )
        });

    let menu = build_tray_menu(
        app,
        conflict_count,
        &language,
        settings_theme,
        settings_accent,
    )?;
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

/// Refreshes the live tray icon tooltip and context menu whenever hotkey conflict count,
/// UI language, or settings window appearance changes.
pub fn sync_tray_conflict_state(app: &AppHandle, conflict_count: usize, language: &str) {
    let Some(tray) = app.tray_by_id(TRAY_ICON_ID) else {
        return;
    };

    let (settings_theme, settings_accent) = current_tray_appearance_from_state(app);
    let tooltip = format_tray_tooltip(conflict_count, language);
    if let Err(err) = tray.set_tooltip(Some(tooltip)) {
        warn!(
            module = MODULE_NAME,
            action = "update_tray_tooltip_failed",
            error = %err,
            "Failed to update native tray tooltip"
        );
    }

    match build_tray_menu(
        app,
        conflict_count,
        language,
        settings_theme,
        settings_accent,
    ) {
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

fn apply_general_appearance_patch(app: &AppHandle, patch: serde_json::Value) {
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };

    let kernel = state.kernel.clone();
    let hotkeys = state.hotkeys.clone();
    let app_for_hotkeys = app.clone();

    match state.coordinator.patch_with_hooks(
        &patch,
        |cfg| forward_config_to_kernel(&kernel, cfg),
        |hk_cfg| hotkeys.rebind_hotkeys(&app_for_hotkeys, hk_cfg),
        maybe_sync_os_autostart,
    ) {
        Ok(result) => {
            emit_config_updated(app, &result.config);
            sync_open_settings_window_appearance(app, &result.config);
            sync_tray_conflict_state(
                app,
                count_hotkey_conflicts(&result.hotkey_statuses),
                &result.config.general.language,
            );
            info!(
                module = MODULE_NAME,
                action = "tray_update_settings_appearance",
                theme = ?result.config.general.settings_theme,
                accent = ?result.config.general.settings_accent,
                "Updated Settings Center appearance from tray menu"
            );
        }
        Err(err) => {
            warn!(
                module = MODULE_NAME,
                action = "tray_update_settings_appearance_failed",
                trace_id = %err.trace_id,
                error = %err.message,
                "Failed to update Settings Center appearance from tray menu"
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
        TrayMenuAction::SetSettingsTheme(mode) => {
            apply_general_appearance_patch(app, json!({ "general": { "settingsTheme": mode } }));
        }
        TrayMenuAction::SetSettingsAccent(accent) => {
            apply_general_appearance_patch(app, json!({ "general": { "settingsAccent": accent } }));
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
            classify_tray_menu_id(MENU_ID_SETTINGS_THEME_SYSTEM),
            Some(TrayMenuAction::SetSettingsTheme(SettingsThemeMode::System))
        );
        assert_eq!(
            classify_tray_menu_id(MENU_ID_SETTINGS_THEME_LIGHT),
            Some(TrayMenuAction::SetSettingsTheme(SettingsThemeMode::Light))
        );
        assert_eq!(
            classify_tray_menu_id(MENU_ID_SETTINGS_THEME_DARK),
            Some(TrayMenuAction::SetSettingsTheme(SettingsThemeMode::Dark))
        );
        assert_eq!(
            classify_tray_menu_id(MENU_ID_SETTINGS_ACCENT_EMERALD),
            Some(TrayMenuAction::SetSettingsAccent(SettingsAccentColor::Emerald))
        );
        assert_eq!(
            classify_tray_menu_id(MENU_ID_SETTINGS_ACCENT_VIOLET),
            Some(TrayMenuAction::SetSettingsAccent(SettingsAccentColor::Violet))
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
    fn tray_labels_resolve_for_all_supported_locales() {
        let zh = TrayLabels::for_language("zh-CN");
        assert_eq!(zh.open_settings, "打开设置中心");
        assert_eq!(zh.quit, "退出 LumaPane");

        let zh_tw = TrayLabels::for_language("zh-TW");
        assert_eq!(zh_tw.open_settings, "開啟設定中心");
        assert_eq!(zh_tw.quit, "結束 LumaPane");

        let en = TrayLabels::for_language("en-US");
        assert_eq!(en.open_settings, "Open Settings Center");
        assert_eq!(en.quit, "Quit LumaPane");

        let ko = TrayLabels::for_language("ko-KR");
        assert_eq!(ko.open_settings, "설정 센터 열기");
        assert_eq!(ko.quit, "LumaPane 종료");

        let de = TrayLabels::for_language("de-DE");
        assert_eq!(de.open_settings, "Einstellungszentrale öffnen");
        assert_eq!(de.quit, "LumaPane beenden");
    }

    #[test]
    fn tray_tooltip_reflects_conflict_count_and_language() {
        assert_eq!(format_tray_tooltip(0, "zh-CN"), TRAY_TOOLTIP);
        assert!(format_tray_tooltip(3, "zh-CN").contains("3 项快捷键冲突"));
        assert!(format_tray_tooltip(2, "zh-TW").contains("2 項快速鍵衝突"));
        assert!(format_tray_tooltip(0, "en-US").contains("Lightweight Window Enhancement Engine"));
        assert!(format_tray_tooltip(2, "en-US").contains("2 hotkey conflict"));
        assert!(format_tray_tooltip(1, "ko-KR").contains("단축키 충돌 1건"));
        assert!(format_tray_tooltip(4, "de-DE").contains("4 Tastenkürzel-Konflikt"));
    }
}
