//! LumaPane Tauri v2 host library.
//!
//! Coordinates the native Rust core crates, single-instance handoff, system tray,
//! main-thread global hotkeys, 300ms debounced configuration persistence, and the
//! on-demand Mica settings WebView2 window without keeping any WebView2 resident at startup.

pub mod commands;
pub mod hotkeys;
pub mod logging;
pub mod settings_window;
pub mod tray;

use std::env;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::thread;

use lumapane_core::{
    AppConfig, ConfigStore, DataPaths, HotkeyBindState, OverlayConfigMutation, RecoveryLedgerStore,
};
use lumapane_overlay::OverlayManager;
use lumapane_win32::{
    is_current_process_elevated, parse_startup_cli_flags, request_uac_elevation_relaunch,
    show_tray_balloon_notification, wait_for_process_exit, KernelHandle, KernelSpawnOptions,
    Win32Error,
};
use serde_json::json;
use tauri::{AppHandle, Emitter, Manager, RunEvent};
use tracing::{error, info, warn};

use crate::commands::{
    canonicalize_hotkeys_lenient, maybe_sync_os_autostart, AppState, ConfigCoordinator,
    DebouncedConfigSaver, CONFIG_SAVE_DEBOUNCE,
};
use crate::hotkeys::HotkeyBridge;
use crate::settings_window::{
    open_or_focus_settings_window, should_prevent_daemon_exit, SETTINGS_WINDOW_LABEL,
};

const MODULE_NAME: &str = "tauri::host";
const ISOLATED_DATA_DIR_ENV: &str = "LUMAPANE_DATA_DIR";
const ELEVATED_RELAUNCH_WAIT_MS: u32 = 5_000;

/// Parsed host CLI flags combining `lumapane_win32::StartupCliFlags` with `--quit` daemon shutdown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HostCliFlags {
    pub elevated_relaunch: bool,
    pub wait_pid: Option<u32>,
    pub open_settings: bool,
    pub quit: bool,
}

impl HostCliFlags {
    /// Parses full `argv` slices (including `argv[0]` executable path).
    #[must_use]
    pub fn parse<I, S>(args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let collected: Vec<String> = args
            .into_iter()
            .map(|item| item.as_ref().to_string())
            .collect();
        let startup = parse_startup_cli_flags(&collected);
        let quit = collected.iter().skip(1).any(|arg| arg.trim() == "--quit");

        Self {
            elevated_relaunch: startup.elevated_relaunch,
            wait_pid: startup.wait_pid,
            open_settings: startup.open_settings,
            quit,
        }
    }
}

/// Action executed by the running primary daemon when a secondary `lumapane.exe` invocation forwards `argv`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecondInstanceAction {
    /// Gracefully restores managed windows, flushes config, and exits the daemon (`--quit`).
    Quit,
    /// Opens or focuses the on-demand Settings Center window (default relaunch or `--open-settings`).
    OpenSettings,
}

/// Classifies forwarded `argv` from `tauri-plugin-single-instance`.
#[must_use]
pub fn classify_second_instance_args(argv: &[String]) -> SecondInstanceAction {
    let has_quit = argv.iter().skip(1).any(|arg| arg.trim() == "--quit");
    if has_quit {
        SecondInstanceAction::Quit
    } else {
        SecondInstanceAction::OpenSettings
    }
}

/// Performs idempotent shutdown cleanup: flushes pending debounced config writes, unregisters
/// OS global hotkeys, and shuts down the Win32 kernel so all managed external windows are restored.
pub fn perform_shutdown_cleanup(app: &AppHandle) {
    if let Some(state) = app.try_state::<AppState>() {
        if let Err(err) = state.coordinator.saver().shutdown_and_flush() {
            warn!(
                module = MODULE_NAME,
                action = "shutdown_flush_config_failed",
                error = %err,
                "Failed to flush pending config write during shutdown"
            );
        }

        state.hotkeys.shutdown(app);

        if let Err(err) = state.kernel.shutdown() {
            warn!(
                module = MODULE_NAME,
                action = "shutdown_kernel_failed",
                error = %err,
                "Win32 kernel reported an error during graceful shutdown"
            );
        }
    }

    if let Some(settings_win) = app.get_webview_window(SETTINGS_WINDOW_LABEL) {
        let _ = settings_win.destroy();
    }
}

/// Flushes pending configuration, unregisters hotkeys, shuts down the Win32 kernel (restoring all windows),
/// and requests event-loop termination so Tauri cleans up resources on the owning main thread.
pub fn request_graceful_app_exit(app: &AppHandle) {
    if let Some(state) = app.try_state::<AppState>() {
        if !state.mark_explicit_quit_requested() {
            return;
        }
    }

    info!(
        module = MODULE_NAME,
        action = "request_graceful_app_exit",
        "Executing graceful daemon shutdown and window restoration"
    );

    perform_shutdown_cleanup(app);
    app.exit(0);
}

/// Starts the LumaPane host application runtime.
pub fn run() {
    let raw_args: Vec<String> = env::args().collect();
    let cli_flags = HostCliFlags::parse(&raw_args);

    if cli_flags.elevated_relaunch {
        if let Some(old_pid) = cli_flags.wait_pid {
            let _ = wait_for_process_exit(old_pid, ELEVATED_RELAUNCH_WAIT_MS);
        }
    }

    let exe_path = env::current_exe().unwrap_or_else(|_| PathBuf::from("lumapane.exe"));
    let exe_dir = exe_path.parent().unwrap_or_else(|| Path::new("."));
    let data_paths = DataPaths::resolve_from_env(exe_dir);

    let _log_guard = logging::init_logging(&data_paths.log_dir, "info")
        .ok()
        .flatten();

    info!(
        module = MODULE_NAME,
        action = "host_startup_begin",
        core_version = lumapane_core::crate_version(),
        win32_version = lumapane_win32::crate_version(),
        overlay_version = lumapane_overlay::crate_version(),
        is_portable = data_paths.is_portable,
        is_elevated = is_current_process_elevated(),
        elevated_relaunch = cli_flags.elevated_relaunch,
        open_settings = cli_flags.open_settings,
        quit_flag = cli_flags.quit,
        "Starting LumaPane host process"
    );

    let data_paths_for_setup = data_paths.clone();
    let exe_path_for_setup = exe_path.clone();

    let build_result = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(move |app, argv, _cwd| {
            match classify_second_instance_args(&argv) {
                SecondInstanceAction::Quit => {
                    info!(
                        module = MODULE_NAME,
                        action = "single_instance_quit_handoff",
                        "Received --quit handoff from secondary invocation; deferring graceful exit outside WM_COPYDATA"
                    );
                    let app_for_quit = app.clone();
                    if let Err(err) = app.run_on_main_thread(move || {
                        request_graceful_app_exit(&app_for_quit);
                    }) {
                        warn!(
                            module = MODULE_NAME,
                            action = "defer_quit_main_thread_failed",
                            error = %err,
                            "Failed to queue deferred --quit on main thread; spawning fallback exit worker"
                        );
                        let app_fallback = app.clone();
                        if let Err(spawn_err) = thread::Builder::new()
                            .name("lumapane-quit-handoff".to_string())
                            .spawn(move || {
                                request_graceful_app_exit(&app_fallback);
                            })
                        {
                            warn!(
                                module = MODULE_NAME,
                                action = "spawn_quit_fallback_failed",
                                error = %spawn_err,
                                "Fallback thread spawn failed; executing graceful exit inline"
                            );
                            request_graceful_app_exit(app);
                        }
                    }
                }
                SecondInstanceAction::OpenSettings => {
                    info!(
                        module = MODULE_NAME,
                        action = "single_instance_open_settings_handoff",
                        "Received secondary invocation; opening or focusing Settings Center"
                    );
                    if let Err(err) = open_or_focus_settings_window(app) {
                        warn!(
                            module = MODULE_NAME,
                            action = "single_instance_open_settings_failed",
                            trace_id = %err.trace_id,
                            error = %err.message,
                            "Failed to open Settings Center on secondary invocation"
                        );
                    }
                }
            }
        }))
        .invoke_handler(tauri::generate_handler![
            commands::get_config,
            commands::patch_config,
            commands::reset_config,
            commands::export_config_json,
            commands::import_config_json,
            commands::get_runtime_status,
            commands::list_running_apps,
            commands::save_app_profile,
            commands::delete_app_profile,
            commands::request_admin_restart,
            commands::restore_all_windows,
            commands::trigger_batch_macro,
            commands::set_hotkeys_suspended,
            commands::probe_hotkey_availability,
            commands::capture_hotkey_conflict_owner,
        ])
        .setup(move |app| {
            if cli_flags.quit {
                info!(
                    module = MODULE_NAME,
                    action = "quit_flag_no_running_daemon",
                    "Invoked with --quit while no primary daemon was running; exiting cleanly"
                );
                tauri_plugin_single_instance::destroy(app.handle());
                app.handle().cleanup_before_exit();
                std::process::exit(0);
            }

            let config_store = ConfigStore::from_data_paths(&data_paths_for_setup);
            let mut initial_config = match config_store.load_or_recover() {
                Ok((cfg, recovered_backup)) => {
                    if let Some(backup_path) = recovered_backup {
                        warn!(
                            module = MODULE_NAME,
                            action = "config_recovered_from_corrupt",
                            backup = %backup_path.display(),
                            "Backed up corrupt config.json and reset to defaults"
                        );
                    }
                    cfg
                }
                Err(err) => {
                    warn!(
                        module = MODULE_NAME,
                        action = "config_load_fallback_default",
                        error = %err,
                        "Failed to load config.json; continuing with in-memory default configuration"
                    );
                    AppConfig::default()
                }
            };
            canonicalize_hotkeys_lenient(&mut initial_config.hotkeys);

            let is_elevated = is_current_process_elevated();
            if initial_config.general.run_as_admin
                && !is_elevated
                && env::var_os(ISOLATED_DATA_DIR_ENV).is_none()
                && !cli_flags.elevated_relaunch
            {
                match request_uac_elevation_relaunch(
                    &exe_path_for_setup,
                    std::process::id(),
                    cli_flags.open_settings,
                ) {
                    Ok(()) => {
                        info!(
                            module = MODULE_NAME,
                            action = "startup_auto_elevate_handoff",
                            "Spawned elevated LumaPane child on startup; exiting non-elevated parent"
                        );
                        tauri_plugin_single_instance::destroy(app.handle());
                        app.handle().cleanup_before_exit();
                        std::process::exit(0);
                    }
                    Err(Win32Error::UacCancelled) => {
                        warn!(
                            module = MODULE_NAME,
                            action = "startup_auto_elevate_cancelled",
                            "User cancelled startup UAC prompt; continuing with standard user privileges"
                        );
                    }
                    Err(err) => {
                        warn!(
                            module = MODULE_NAME,
                            action = "startup_auto_elevate_failed",
                            error = %err,
                            "Startup UAC elevation attempt failed; continuing with standard user privileges"
                        );
                    }
                }
            }

            if initial_config.general.launch_at_startup && is_elevated {
                let _ = maybe_sync_os_autostart(
                    initial_config.general.launch_at_startup,
                    initial_config.general.run_as_admin,
                );
            }

            let initial_config_arc = Arc::new(initial_config);
            let ledger_store =
                RecoveryLedgerStore::new(data_paths_for_setup.ledger_file.clone());
            let overlay_mutation_sink: Arc<OnceLock<(Arc<ConfigCoordinator>, AppHandle)>> =
                Arc::new(OnceLock::new());
            let sink_for_kernel = Arc::clone(&overlay_mutation_sink);
            let sink_for_memory = Arc::clone(&overlay_mutation_sink);
            let mut spawn_options =
                KernelSpawnOptions::new(Arc::clone(&initial_config_arc), ledger_store);
            spawn_options.on_overlay_config_mutation = Some(Arc::new(move |mutation| {
                let Some((coordinator, app_handle)) = sink_for_kernel.get() else {
                    return;
                };
                let patch = match mutation {
                    OverlayConfigMutation::SetPipHideOriginal(hide) => {
                        json!({ "pip": { "hideOriginalWindow": hide } })
                    }
                    OverlayConfigMutation::SetSpotlightCircleRadius(r) => {
                        json!({ "spotlight": { "circleRadiusPx": r } })
                    }
                    OverlayConfigMutation::SetSpotlightBandHeight(h) => {
                        json!({ "spotlight": { "bandHeightPx": h } })
                    }
                    OverlayConfigMutation::SetSpotlightDimOpacity(p) => {
                        json!({ "spotlight": { "dimOpacityPercent": p } })
                    }
                    OverlayConfigMutation::SetSpotlightScope(s) => {
                        json!({ "spotlight": { "defaultScope": s } })
                    }
                    OverlayConfigMutation::SetSpotlightShape(sh) => {
                        json!({ "spotlight": { "defaultShape": sh } })
                    }
                    OverlayConfigMutation::SetPaperWarmth(w) => {
                        json!({ "filters": { "paperWarmth": w } })
                    }
                    OverlayConfigMutation::SetDimmerLevel(level) => {
                        json!({ "filters": { "dimmerLevel": level } })
                    }
                    OverlayConfigMutation::SetAcrylicOpacity(p) => {
                        json!({ "filters": { "acrylicOpacityPercent": p } })
                    }
                    OverlayConfigMutation::SetAcrylicBlurRadius(r) => {
                        json!({ "filters": { "acrylicBlurRadius": r } })
                    }
                };
                match coordinator.patch_with_hooks(
                    &patch,
                    |_| Ok(()),
                    |_| coordinator.current_hotkey_statuses(),
                    |_, _| Vec::new(),
                ) {
                    Ok(result) => {
                        let _ = app_handle.emit(commands::CONFIG_UPDATED_EVENT, &result.config);
                    }
                    Err(err) => {
                        warn!(
                            module = MODULE_NAME,
                            action = "overlay_config_mutation_persist_failed",
                            error = %err.message,
                            "Failed to persist overlay-originated configuration mutation"
                        );
                    }
                }
            }));
            spawn_options.on_remembered_app_state_changed = Some(Arc::new(move |record| {
                let Some((coordinator, app_handle)) = sink_for_memory.get() else {
                    return;
                };
                let mut next_list = coordinator
                    .current_config()
                    .app_rules
                    .remembered_apps
                    .clone();
                if record.state.is_empty() {
                    next_list.retain(|item| item.exe_name != record.exe_name);
                } else if let Some(existing) = next_list
                    .iter_mut()
                    .find(|item| item.exe_name == record.exe_name)
                {
                    existing.state = record.state;
                    existing.updated_at_ms = record.updated_at_ms;
                    if existing.display_name.is_none() {
                        existing.display_name = record.display_name;
                    }
                } else {
                    next_list.push(record);
                }
                let patch = json!({ "appRules": { "rememberedApps": next_list } });
                match coordinator.patch_with_hooks(
                    &patch,
                    |_| Ok(()),
                    |_| coordinator.current_hotkey_statuses(),
                    |_, _| Vec::new(),
                ) {
                    Ok(result) => {
                        let _ = app_handle.emit(commands::CONFIG_UPDATED_EVENT, &result.config);
                    }
                    Err(err) => {
                        warn!(
                            module = MODULE_NAME,
                            action = "remembered_app_state_persist_failed",
                            error = %err.message,
                            "Failed to persist remembered per-app window state"
                        );
                    }
                }
            }));
            let current_pid = std::process::id();

            let kernel = KernelHandle::spawn(spawn_options, move |cfg| {
                OverlayManager::new(Some(current_pid), cfg)
            })
            .map_err(|err| -> Box<dyn std::error::Error> {
                error!(
                    module = MODULE_NAME,
                    action = "kernel_spawn_failed",
                    error = %err,
                    "Fatal failure spawning resident Win32 kernel thread"
                );
                Box::new(err)
            })?;

            let (hotkey_bridge, initial_hotkey_statuses) =
                HotkeyBridge::init_on_main_thread(&initial_config_arc.hotkeys, kernel.clone());
            let startup_conflict_combos: Vec<String> = initial_hotkey_statuses
                .values()
                .filter_map(|state| match state {
                    HotkeyBindState::SystemConflict { canonical, .. } => Some(canonical.clone()),
                    _ => None,
                })
                .collect();
            let startup_conflict_count = tray::count_hotkey_conflicts(&initial_hotkey_statuses);

            let saver = DebouncedConfigSaver::new(config_store, CONFIG_SAVE_DEBOUNCE);
            let coordinator = Arc::new(ConfigCoordinator::new(
                Arc::clone(&initial_config_arc),
                initial_hotkey_statuses,
                saver,
            ));
            let _ = overlay_mutation_sink.set((Arc::clone(&coordinator), app.handle().clone()));

            app.manage(AppState::new(
                data_paths_for_setup,
                coordinator,
                kernel,
                hotkey_bridge,
            ));

            if let Err(err) = tray::setup_tray(app.handle()) {
                warn!(
                    module = MODULE_NAME,
                    action = "setup_tray_non_fatal_warning",
                    trace_id = %err.trace_id,
                    error = %err.message,
                    "System tray initialization returned an error; daemon continuing"
                );
            } else if startup_conflict_count > 0 {
                tray::sync_tray_conflict_state(
                    app.handle(),
                    startup_conflict_count,
                    &initial_config_arc.general.language,
                );
            }

            if !startup_conflict_combos.is_empty() && env::var_os(ISOLATED_DATA_DIR_ENV).is_none() {
                let joined = startup_conflict_combos.join("、");
                warn!(
                    module = MODULE_NAME,
                    action = "startup_hotkey_system_conflicts",
                    conflict_count = startup_conflict_combos.len(),
                    conflicts = %joined,
                    "Startup detected system-occupied hotkeys; notifying user via tray balloon"
                );
                let is_en = initial_config_arc
                    .general
                    .language
                    .trim()
                    .to_ascii_lowercase()
                    .starts_with("en");
                if is_en {
                    show_tray_balloon_notification(
                        "LumaPane Hotkey Conflicts Detected",
                        &format!(
                            "Occupied by another app: {}. Right-click the tray icon to fix with one click.",
                            startup_conflict_combos.join(", ")
                        ),
                    );
                } else {
                    show_tray_balloon_notification(
                        "LumaPane 快捷键冲突提醒",
                        &format!(
                            "以下快捷键已被其他软件占用：{joined}。请右键点击托盘图标前往“快捷键与批量宏”一键换绑。"
                        ),
                    );
                }
            }

            if cli_flags.open_settings {
                if let Err(err) = open_or_focus_settings_window(app.handle()) {
                    warn!(
                        module = MODULE_NAME,
                        action = "startup_open_settings_failed",
                        trace_id = %err.trace_id,
                        error = %err.message,
                        "Failed to open Settings Center requested via --open-settings"
                    );
                }
            }

            info!(
                module = MODULE_NAME,
                action = "host_daemon_ready",
                "LumaPane resident tray daemon initialized with zero resident WebView2 processes"
            );
            Ok(())
        })
        .build(tauri::generate_context!());

    let app = match build_result {
        Ok(app) => app,
        Err(err) => {
            error!(
                module = MODULE_NAME,
                action = "tauri_build_failed",
                error = %err,
                "Failed to build Tauri host application"
            );
            std::process::exit(1);
        }
    };

    app.run(|app_handle, event| match event {
        RunEvent::ExitRequested { api, .. } => {
            let explicit_quit = app_handle
                .try_state::<AppState>()
                .is_some_and(|state| state.is_explicit_quit_requested());

            if should_prevent_daemon_exit(explicit_quit) {
                api.prevent_exit();
            } else {
                perform_shutdown_cleanup(app_handle);
            }
        }
        RunEvent::Exit => {
            perform_shutdown_cleanup(app_handle);
        }
        _ => {}
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_links_all_workspace_crates() {
        assert_eq!(lumapane_core::crate_version(), "0.1.0");
        assert_eq!(lumapane_win32::crate_version(), "0.1.0");
        assert_eq!(lumapane_overlay::crate_version(), "0.1.0");
    }

    #[test]
    fn parses_quit_open_settings_and_elevated_relaunch_wait_pid_flags() {
        let quit_flags = HostCliFlags::parse(["lumapane.exe", "--quit"]);
        assert!(quit_flags.quit);
        assert!(!quit_flags.open_settings);
        assert!(!quit_flags.elevated_relaunch);
        assert_eq!(quit_flags.wait_pid, None);

        let open_flags = HostCliFlags::parse(["lumapane.exe", "--open-settings"]);
        assert!(open_flags.open_settings);
        assert!(!open_flags.quit);

        let relaunch_flags = HostCliFlags::parse([
            "lumapane.exe",
            "--elevated-relaunch",
            "--wait-pid=1234",
            "--open-settings",
        ]);
        assert!(relaunch_flags.elevated_relaunch);
        assert_eq!(relaunch_flags.wait_pid, Some(1234));
        assert!(relaunch_flags.open_settings);
        assert!(!relaunch_flags.quit);

        let split_wait =
            HostCliFlags::parse(["lumapane.exe", "--elevated-relaunch", "--wait-pid", "5678"]);
        assert!(split_wait.elevated_relaunch);
        assert_eq!(split_wait.wait_pid, Some(5678));

        assert_eq!(
            classify_second_instance_args(&["C:\\lumapane.exe".into(), "--quit".into()]),
            SecondInstanceAction::Quit
        );
        assert_eq!(
            classify_second_instance_args(&["C:\\lumapane.exe".into(), "--open-settings".into()]),
            SecondInstanceAction::OpenSettings
        );
        assert_eq!(
            classify_second_instance_args(&["C:\\lumapane.exe".into()]),
            SecondInstanceAction::OpenSettings
        );
    }
}
