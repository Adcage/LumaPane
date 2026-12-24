//! 300ms debounced atomic configuration persistence, `AppState`, and all 15 typed Tauri IPC commands.

use std::collections::BTreeMap;
use std::env;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use lumapane_core::{
    match_likely_hotkey_owners, normalize_exe_name, parse_and_normalize_hotkey_for_action,
    AppConfig, BatchMacroAction, ConfigStore, CoreError, CoreResult, DataPaths, HotkeyAction,
    HotkeyBindState, HotkeyOwnerCaptureResult, HotkeyProbeResult, HotkeysConfig, IpcError,
    PatchConfigResult, RunningAppInfo, RuntimeStatus, SavedAppProfile,
};
use lumapane_win32::{
    enumerate_running_apps, is_current_process_elevated, request_uac_elevation_relaunch,
    sync_system_autostart, KernelHandle,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::{AppHandle, Emitter, Manager, State};
use tracing::{debug, error, info, warn};

use crate::hotkeys::HotkeyBridge;
use crate::request_graceful_app_exit;
use crate::settings_window::SETTINGS_WINDOW_LABEL;

const MODULE_NAME: &str = "tauri::commands";
const ISOLATED_DATA_DIR_ENV: &str = "LUMAPANE_DATA_DIR";

static PROFILE_ID_SEQ: AtomicU64 = AtomicU64::new(1);

/// Tauri event emitted whenever `AppConfig` is mutated via patch, reset, import, or profile save/delete.
pub const CONFIG_UPDATED_EVENT: &str = "config-updated";

/// Default debounce quiet window (`300ms`) before coalesced slider updates flush to `config.json`.
pub const CONFIG_SAVE_DEBOUNCE: Duration = Duration::from_millis(300);

/// Result payload returned by `restore_all_windows` matching frontend `RestoreWindowsResult`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoreWindowsResult {
    pub restored_count: usize,
}

struct DebouncePendingState {
    pending: Option<(u64, AppConfig)>,
    deadline: Option<Instant>,
    next_generation: u64,
    shutdown: bool,
}

struct DebounceShared {
    state: Mutex<DebouncePendingState>,
    cvar: Condvar,
    write_lock: Mutex<u64>,
    save_count: AtomicU64,
    store: ConfigStore,
    debounce: Duration,
}

impl DebounceShared {
    fn persist_generation(&self, generation: u64, config: &AppConfig) -> CoreResult<()> {
        let mut last_written = match self.write_lock.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };

        if *last_written >= generation {
            return Ok(());
        }

        self.store.save(config)?;
        *last_written = generation;
        self.save_count.fetch_add(1, Ordering::AcqRel);
        Ok(())
    }
}

/// Coalesces rapid in-memory `AppConfig` mutations into a single atomic disk write after a quiet period,
/// while supporting immediate synchronous flushes on profile edits, imports, resets, and shutdown.
#[derive(Clone)]
pub struct DebouncedConfigSaver {
    shared: Arc<DebounceShared>,
    worker: Arc<Mutex<Option<JoinHandle<()>>>>,
}

impl DebouncedConfigSaver {
    /// Spawns the background debounce worker targeting `store` with the given `debounce` window.
    #[must_use]
    pub fn new(store: ConfigStore, debounce: Duration) -> Self {
        let shared = Arc::new(DebounceShared {
            state: Mutex::new(DebouncePendingState {
                pending: None,
                deadline: None,
                next_generation: 0,
                shutdown: false,
            }),
            cvar: Condvar::new(),
            write_lock: Mutex::new(0),
            save_count: AtomicU64::new(0),
            store,
            debounce,
        });

        let shared_for_worker = Arc::clone(&shared);
        let handle = thread::Builder::new()
            .name("lumapane-config-saver".to_string())
            .spawn(move || run_debounce_worker(shared_for_worker))
            .ok();

        Self {
            shared,
            worker: Arc::new(Mutex::new(handle)),
        }
    }

    /// Borrows the underlying [`ConfigStore`].
    #[must_use]
    pub fn store(&self) -> &ConfigStore {
        &self.shared.store
    }

    /// Returns the cumulative number of completed disk writes performed through this saver.
    #[must_use]
    pub fn save_count(&self) -> u64 {
        self.shared.save_count.load(Ordering::Acquire)
    }

    /// Schedules `config` to be atomically persisted after the debounce quiet window resets.
    pub fn schedule_save(&self, config: AppConfig) {
        let mut guard = match self.shared.state.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        guard.next_generation += 1;
        let generation = guard.next_generation;
        guard.pending = Some((generation, config));
        guard.deadline = Some(Instant::now() + self.shared.debounce);
        self.shared.cvar.notify_all();
    }

    /// Immediately writes any pending debounced configuration to disk without waiting for the timer.
    pub fn flush_now(&self) -> CoreResult<()> {
        let taken = {
            let mut guard = match self.shared.state.lock() {
                Ok(guard) => guard,
                Err(poisoned) => poisoned.into_inner(),
            };
            guard.deadline = None;
            guard.pending.take()
        };

        if let Some((generation, config)) = taken {
            self.shared.persist_generation(generation, &config)?;
        } else {
            // Synchronize with any in-flight background worker disk write so callers know disk is up to date.
            let _sync_guard = match self.shared.write_lock.lock() {
                Ok(guard) => guard,
                Err(poisoned) => poisoned.into_inner(),
            };
        }

        Ok(())
    }

    /// Cancels any pending debounced snapshot and writes `config` to disk immediately.
    pub fn save_immediate(&self, config: &AppConfig) -> CoreResult<()> {
        let generation = {
            let mut guard = match self.shared.state.lock() {
                Ok(guard) => guard,
                Err(poisoned) => poisoned.into_inner(),
            };
            guard.next_generation += 1;
            guard.pending = None;
            guard.deadline = None;
            guard.next_generation
        };
        self.shared.cvar.notify_all();
        self.shared.persist_generation(generation, config)
    }

    /// Flushes any pending configuration and terminates the background debounce worker thread.
    pub fn shutdown_and_flush(&self) -> CoreResult<()> {
        let flush_res = self.flush_now();

        {
            let mut guard = match self.shared.state.lock() {
                Ok(guard) => guard,
                Err(poisoned) => poisoned.into_inner(),
            };
            guard.shutdown = true;
        }
        self.shared.cvar.notify_all();

        let join_handle = {
            let mut slot = match self.worker.lock() {
                Ok(guard) => guard,
                Err(poisoned) => poisoned.into_inner(),
            };
            slot.take()
        };

        if let Some(handle) = join_handle {
            if handle.thread().id() != thread::current().id() {
                let _ = handle.join();
            }
        }

        flush_res
    }
}

fn run_debounce_worker(shared: Arc<DebounceShared>) {
    loop {
        let ready_to_write = {
            let mut guard = match shared.state.lock() {
                Ok(guard) => guard,
                Err(poisoned) => poisoned.into_inner(),
            };

            loop {
                if guard.shutdown && guard.pending.is_none() {
                    return;
                }

                if let Some(deadline) = guard.deadline {
                    let now = Instant::now();
                    if !guard.shutdown && now < deadline {
                        let wait_for = deadline.saturating_duration_since(now);
                        guard = match shared.cvar.wait_timeout(guard, wait_for) {
                            Ok((g, _)) => g,
                            Err(poisoned) => poisoned.into_inner().0,
                        };
                        continue;
                    }
                }

                if let Some(item) = guard.pending.take() {
                    guard.deadline = None;
                    break item;
                }

                if guard.shutdown {
                    return;
                }

                guard = match shared.cvar.wait(guard) {
                    Ok(g) => g,
                    Err(poisoned) => poisoned.into_inner(),
                };
            }
        };

        let (generation, config) = ready_to_write;
        if let Err(err) = shared.persist_generation(generation, &config) {
            error!(
                module = MODULE_NAME,
                action = "debounced_config_save_failed",
                generation,
                error = %err,
                "Failed to persist debounced configuration snapshot to disk"
            );
        } else {
            debug!(
                module = MODULE_NAME,
                action = "debounced_config_saved",
                generation,
                "Persisted coalesced debounced configuration snapshot to disk"
            );
        }
    }
}

/// Normalizes valid/disabled hotkey strings in `cfg` to canonical format while leaving malformed
/// expressions intact so `analyze_hotkeys_config` can report `HotkeyBindState::Invalid`.
pub fn canonicalize_hotkeys_lenient(cfg: &mut HotkeysConfig) -> bool {
    let mut changed = false;

    for action in HotkeyAction::ALL {
        let current = action.get_from_config(cfg);
        let replacement = match parse_and_normalize_hotkey_for_action(action, current) {
            Ok(None) => Some(String::new()),
            Ok(Some(parsed)) => Some(parsed.canonical),
            Err(_) => None,
        };

        if let Some(next_val) = replacement {
            if next_val != current {
                action.set_in_config(cfg, next_val);
                changed = true;
            }
        }
    }

    changed
}

/// Validates a [`SavedAppProfile`], normalizes `exe_name` via `normalize_exe_name`, and compiles `title_regex`.
pub fn normalize_and_validate_profile(
    mut profile: SavedAppProfile,
) -> Result<SavedAppProfile, IpcError> {
    let trimmed_id = profile.id.trim();
    profile.id = if trimmed_id.is_empty() {
        let millis = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        let seq = PROFILE_ID_SEQ.fetch_add(1, Ordering::Relaxed);
        format!("profile-{millis:x}-{seq:04x}")
    } else {
        trimmed_id.to_string()
    };

    let normalized_exe = normalize_exe_name(&profile.exe_name);
    if normalized_exe.is_empty() {
        return Err(IpcError::from(CoreError::Validation {
            field: "appRules.savedProfiles.exeName",
            message: "应用进程名（exeName）不能为空".to_string(),
        }));
    }
    profile.exe_name = normalized_exe;

    profile.class_pattern = profile
        .class_pattern
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    profile.title_regex = profile.title_regex.filter(|s| !s.is_empty());

    let mut validation_probe = AppConfig::default();
    validation_probe
        .app_rules
        .saved_profiles
        .push(profile.clone());
    validation_probe
        .validate_and_clamp()
        .map_err(IpcError::from)?;

    let clamped_profile = validation_probe
        .app_rules
        .saved_profiles
        .into_iter()
        .next()
        .unwrap_or(profile);

    let has_active_rule = clamped_profile.topmost.is_some()
        || clamped_profile.opacity_percent.is_some()
        || clamped_profile.click_through.is_some()
        || clamped_profile.shader_effects.is_any_active()
        || clamped_profile.acrylic_mode == Some(true)
        || clamped_profile.spotlight_enabled == Some(true)
        || clamped_profile.pip_crop_norm.is_some();

    if !has_active_rule {
        return Err(IpcError::from(CoreError::Validation {
            field: "appRules.savedProfiles",
            message: "请至少启用一项窗口增强规则后再保存".to_string(),
        }));
    }

    Ok(clamped_profile)
}

fn parse_and_prepare_imported_config(raw_json: &str) -> Result<AppConfig, IpcError> {
    let mut imported: AppConfig = serde_json::from_str(raw_json)
        .map_err(CoreError::from)
        .map_err(IpcError::from)?;
    imported.validate_and_clamp().map_err(IpcError::from)?;
    canonicalize_hotkeys_lenient(&mut imported.hotkeys);
    Ok(imported)
}

/// Pure testable configuration state coordinator shared across Tauri IPC commands and unit tests.
///
/// Note: `flush_now()` and `shutdown_and_flush()` on `saver()` intentionally do NOT acquire
/// `mutation_lock`, preventing any main-thread window-close/shutdown deadlock against a worker
/// thread awaiting `run_on_main_thread` inside `on_rebind_hotkeys`.
pub struct ConfigCoordinator {
    mutation_lock: Mutex<()>,
    config: RwLock<Arc<AppConfig>>,
    hotkey_statuses: RwLock<BTreeMap<HotkeyAction, HotkeyBindState>>,
    saver: DebouncedConfigSaver,
}

impl ConfigCoordinator {
    /// Creates a coordinator seeded with `initial_config`, `initial_hotkeys`, and `saver`.
    #[must_use]
    pub fn new(
        initial_config: Arc<AppConfig>,
        initial_hotkeys: BTreeMap<HotkeyAction, HotkeyBindState>,
        saver: DebouncedConfigSaver,
    ) -> Self {
        Self {
            mutation_lock: Mutex::new(()),
            config: RwLock::new(initial_config),
            hotkey_statuses: RwLock::new(initial_hotkeys),
            saver,
        }
    }

    fn lock_mutations(&self) -> std::sync::MutexGuard<'_, ()> {
        match self.mutation_lock.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }

    /// Returns the current immutable `Arc<AppConfig>` snapshot.
    #[must_use]
    pub fn current_config(&self) -> Arc<AppConfig> {
        match self.config.read() {
            Ok(guard) => Arc::clone(&guard),
            Err(poisoned) => Arc::clone(&poisoned.into_inner()),
        }
    }

    /// Returns the latest cached hotkey binding states.
    #[must_use]
    pub fn current_hotkey_statuses(&self) -> BTreeMap<HotkeyAction, HotkeyBindState> {
        match self.hotkey_statuses.read() {
            Ok(guard) => guard.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        }
    }

    /// Borrows the [`DebouncedConfigSaver`].
    #[must_use]
    pub fn saver(&self) -> &DebouncedConfigSaver {
        &self.saver
    }

    fn set_current_config(&self, next: Arc<AppConfig>) {
        let mut guard = match self.config.write() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        *guard = next;
    }

    /// Replaces the cached hotkey binding statuses (e.g. after resuming suspended hotkeys).
    pub fn update_hotkey_statuses(&self, statuses: BTreeMap<HotkeyAction, HotkeyBindState>) {
        self.set_hotkey_statuses(statuses);
    }

    fn set_hotkey_statuses(&self, statuses: BTreeMap<HotkeyAction, HotkeyBindState>) {
        let mut guard = match self.hotkey_statuses.write() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        *guard = statuses;
    }

    /// Applies a deep JSON patch at 0ms in-memory, invokes side-effect hooks, and schedules a 300ms save.
    pub fn patch_with_hooks<K, H, A>(
        &self,
        patch: &Value,
        on_kernel_update: K,
        on_rebind_hotkeys: H,
        on_sync_autostart: A,
    ) -> Result<PatchConfigResult, IpcError>
    where
        K: FnOnce(Arc<AppConfig>) -> Result<(), IpcError>,
        H: FnOnce(&HotkeysConfig) -> BTreeMap<HotkeyAction, HotkeyBindState>,
        A: FnOnce(bool, bool) -> Vec<String>,
    {
        let _mutation_guard = self.lock_mutations();
        let previous = self.current_config();
        let mut next = previous.apply_json_patch(patch).map_err(IpcError::from)?;
        canonicalize_hotkeys_lenient(&mut next.hotkeys);

        let hotkeys_changed = previous.hotkeys != next.hotkeys;
        let autostart_changed = previous.general.launch_at_startup
            != next.general.launch_at_startup
            || previous.general.run_as_admin != next.general.run_as_admin;

        let next_arc = Arc::new(next);
        on_kernel_update(Arc::clone(&next_arc))?;
        self.set_current_config(Arc::clone(&next_arc));
        self.saver.schedule_save((*next_arc).clone());

        let hotkey_statuses = if hotkeys_changed {
            let rebound = on_rebind_hotkeys(&next_arc.hotkeys);
            self.set_hotkey_statuses(rebound.clone());
            rebound
        } else {
            self.current_hotkey_statuses()
        };

        let warnings = if autostart_changed {
            on_sync_autostart(
                next_arc.general.launch_at_startup,
                next_arc.general.run_as_admin,
            )
        } else {
            Vec::new()
        };

        Ok(PatchConfigResult {
            config: (*next_arc).clone(),
            hotkey_statuses,
            warnings,
        })
    }

    /// Resets configuration to `AppConfig::default()` and flushes to disk immediately.
    pub fn reset_with_hooks<K, H, A>(
        &self,
        on_kernel_update: K,
        on_rebind_hotkeys: H,
        on_sync_autostart: A,
    ) -> Result<PatchConfigResult, IpcError>
    where
        K: FnOnce(Arc<AppConfig>) -> Result<(), IpcError>,
        H: FnOnce(&HotkeysConfig) -> BTreeMap<HotkeyAction, HotkeyBindState>,
        A: FnOnce(bool, bool) -> Vec<String>,
    {
        let _mutation_guard = self.lock_mutations();
        let previous = self.current_config();
        let mut default_cfg = AppConfig::default();
        canonicalize_hotkeys_lenient(&mut default_cfg.hotkeys);

        let autostart_changed = previous.general.launch_at_startup
            != default_cfg.general.launch_at_startup
            || previous.general.run_as_admin != default_cfg.general.run_as_admin;

        let next_arc = Arc::new(default_cfg);
        on_kernel_update(Arc::clone(&next_arc))?;
        self.saver
            .save_immediate(&next_arc)
            .map_err(IpcError::from)?;
        self.set_current_config(Arc::clone(&next_arc));

        let hotkey_statuses = on_rebind_hotkeys(&next_arc.hotkeys);
        self.set_hotkey_statuses(hotkey_statuses.clone());

        let warnings = if autostart_changed {
            on_sync_autostart(
                next_arc.general.launch_at_startup,
                next_arc.general.run_as_admin,
            )
        } else {
            Vec::new()
        };

        Ok(PatchConfigResult {
            config: (*next_arc).clone(),
            hotkey_statuses,
            warnings,
        })
    }

    /// Exports the current configuration as formatted JSON.
    pub fn export_json(&self) -> Result<String, IpcError> {
        let current = self.current_config();
        self.saver
            .store()
            .export_json(&current)
            .map_err(IpcError::from)
    }

    /// Validates and imports a raw JSON string, saves immediately to disk, and invokes side-effect hooks.
    pub fn import_with_hooks<K, H, A>(
        &self,
        raw_json: &str,
        on_kernel_update: K,
        on_rebind_hotkeys: H,
        on_sync_autostart: A,
    ) -> Result<PatchConfigResult, IpcError>
    where
        K: FnOnce(Arc<AppConfig>) -> Result<(), IpcError>,
        H: FnOnce(&HotkeysConfig) -> BTreeMap<HotkeyAction, HotkeyBindState>,
        A: FnOnce(bool, bool) -> Vec<String>,
    {
        let _mutation_guard = self.lock_mutations();
        let imported = parse_and_prepare_imported_config(raw_json)?;
        let previous = self.current_config();

        let autostart_changed = previous.general.launch_at_startup
            != imported.general.launch_at_startup
            || previous.general.run_as_admin != imported.general.run_as_admin;

        let next_arc = Arc::new(imported);
        on_kernel_update(Arc::clone(&next_arc))?;
        self.saver
            .save_immediate(&next_arc)
            .map_err(IpcError::from)?;
        self.set_current_config(Arc::clone(&next_arc));

        let hotkey_statuses = on_rebind_hotkeys(&next_arc.hotkeys);
        self.set_hotkey_statuses(hotkey_statuses.clone());

        let warnings = if autostart_changed {
            on_sync_autostart(
                next_arc.general.launch_at_startup,
                next_arc.general.run_as_admin,
            )
        } else {
            Vec::new()
        };

        Ok(PatchConfigResult {
            config: (*next_arc).clone(),
            hotkey_statuses,
            warnings,
        })
    }

    /// Validates, normalizes, and upserts a [`SavedAppProfile`] by `id`, flushing immediately to disk.
    pub fn save_profile_with_hook<K>(
        &self,
        profile: SavedAppProfile,
        on_kernel_update: K,
    ) -> Result<AppConfig, IpcError>
    where
        K: FnOnce(Arc<AppConfig>) -> Result<(), IpcError>,
    {
        let _mutation_guard = self.lock_mutations();
        let validated = normalize_and_validate_profile(profile)?;
        let mut next = (*self.current_config()).clone();

        if let Some(existing) = next
            .app_rules
            .saved_profiles
            .iter_mut()
            .find(|item| item.id == validated.id)
        {
            *existing = validated;
        } else {
            next.app_rules.saved_profiles.push(validated);
        }

        let next_arc = Arc::new(next);
        on_kernel_update(Arc::clone(&next_arc))?;
        self.saver
            .save_immediate(&next_arc)
            .map_err(IpcError::from)?;
        self.set_current_config(Arc::clone(&next_arc));

        Ok((*next_arc).clone())
    }

    /// Deletes a saved profile by `profile_id` and flushes immediately to disk.
    pub fn delete_profile_with_hook<K>(
        &self,
        profile_id: &str,
        on_kernel_update: K,
    ) -> Result<AppConfig, IpcError>
    where
        K: FnOnce(Arc<AppConfig>) -> Result<(), IpcError>,
    {
        let _mutation_guard = self.lock_mutations();
        let mut next = (*self.current_config()).clone();
        next.app_rules
            .saved_profiles
            .retain(|item| item.id != profile_id);

        let next_arc = Arc::new(next);
        on_kernel_update(Arc::clone(&next_arc))?;
        self.saver
            .save_immediate(&next_arc)
            .map_err(IpcError::from)?;
        self.set_current_config(Arc::clone(&next_arc));

        Ok((*next_arc).clone())
    }
}

/// Shared host application state managed on the Tauri [`AppHandle`].
pub struct AppState {
    pub data_paths: DataPaths,
    pub coordinator: Arc<ConfigCoordinator>,
    pub kernel: KernelHandle,
    pub hotkeys: HotkeyBridge,
    explicit_quit_requested: AtomicBool,
}

impl AppState {
    /// Constructs shared host application state.
    #[must_use]
    pub fn new(
        data_paths: DataPaths,
        coordinator: Arc<ConfigCoordinator>,
        kernel: KernelHandle,
        hotkeys: HotkeyBridge,
    ) -> Self {
        Self {
            data_paths,
            coordinator,
            kernel,
            hotkeys,
            explicit_quit_requested: AtomicBool::new(false),
        }
    }

    /// Returns `true` after an explicit quit (tray quit, `--quit` CLI, or UAC relaunch retirement) was requested.
    #[must_use]
    pub fn is_explicit_quit_requested(&self) -> bool {
        self.explicit_quit_requested.load(Ordering::Acquire)
    }

    /// Atomically marks explicit quit as requested, returning `true` only on the first transition.
    pub fn mark_explicit_quit_requested(&self) -> bool {
        !self.explicit_quit_requested.swap(true, Ordering::AcqRel)
    }
}

/// Pure warning evaluator reporting privilege downgrades or OS autostart sync failures honestly.
#[must_use]
pub fn evaluate_autostart_warnings(
    launch_at_startup: bool,
    run_as_admin: bool,
    is_elevated: bool,
    sync_error: Option<&str>,
) -> Vec<String> {
    let mut warnings = Vec::new();
    if run_as_admin && !is_elevated {
        if launch_at_startup {
            warnings.push(
                "当前进程未以管理员身份运行，开机自启已暂时降级为普通模式；点击「立即提权重启」后将自动注册管理员计划任务。"
                    .to_string(),
            );
        } else {
            warnings.push(
                "已开启「以管理员权限常驻」，但当前进程尚未提权；请点击「立即提权重启」以立即操控管理员窗口。"
                    .to_string(),
            );
        }
    }
    if let Some(err_msg) = sync_error {
        warnings.push(format!("系统开机自启同步失败：{err_msg}"));
    }
    warnings
}

/// Synchronizes Windows Registry / Task Scheduler autostart when not running inside an isolated test directory,
/// returning any user-facing downgrade or failure warnings.
pub fn maybe_sync_os_autostart(launch_at_startup: bool, run_as_admin: bool) -> Vec<String> {
    if env::var_os(ISOLATED_DATA_DIR_ENV).is_some() {
        debug!(
            module = MODULE_NAME,
            action = "skip_autostart_sync_isolated_env",
            "Skipped OS autostart mutation because LUMAPANE_DATA_DIR is set"
        );
        return Vec::new();
    }

    let Ok(exe_path) = env::current_exe() else {
        warn!(
            module = MODULE_NAME,
            action = "sync_autostart_current_exe_failed",
            "Unable to resolve current executable path for OS autostart sync"
        );
        return vec!["无法解析当前程序路径，未能同步系统开机自启配置。".to_string()];
    };

    let is_elevated = is_current_process_elevated();
    let effective_admin = run_as_admin && is_elevated;
    let sync_err = match sync_system_autostart(
        launch_at_startup,
        effective_admin,
        is_elevated,
        &exe_path,
    ) {
        Ok(()) => {
            info!(
                module = MODULE_NAME,
                action = "sync_system_autostart",
                launch_at_startup,
                effective_admin,
                is_elevated,
                "Synchronized OS autostart configuration"
            );
            None
        }
        Err(err) => {
            warn!(
                module = MODULE_NAME,
                action = "sync_system_autostart_failed",
                launch_at_startup,
                run_as_admin,
                is_elevated,
                error = %err,
                "Failed to synchronize OS autostart configuration"
            );
            Some(err.to_string())
        }
    };

    evaluate_autostart_warnings(
        launch_at_startup,
        run_as_admin,
        is_elevated,
        sync_err.as_deref(),
    )
}

pub(crate) fn emit_config_updated(app: &AppHandle, config: &AppConfig) {
    if let Err(err) = app.emit(CONFIG_UPDATED_EVENT, config) {
        debug!(
            module = MODULE_NAME,
            action = "emit_config_updated_ignored",
            error = %err,
            "Ignored error emitting config-updated event"
        );
    }
}

pub(crate) fn forward_config_to_kernel(
    kernel: &KernelHandle,
    cfg: Arc<AppConfig>,
) -> Result<(), IpcError> {
    kernel.update_config(cfg).map_err(|err| {
        let ipc_err = IpcError::from(err);
        error!(
            module = MODULE_NAME,
            action = "kernel_update_config_failed",
            trace_id = %ipc_err.trace_id,
            error = %ipc_err.message,
            "Failed to push updated configuration snapshot to Win32 kernel"
        );
        ipc_err
    })
}

#[tauri::command]
pub async fn get_config(state: State<'_, AppState>) -> Result<AppConfig, IpcError> {
    Ok((*state.coordinator.current_config()).clone())
}

#[tauri::command]
pub async fn patch_config(
    app: AppHandle,
    state: State<'_, AppState>,
    patch: Value,
) -> Result<PatchConfigResult, IpcError> {
    let kernel = state.kernel.clone();
    let hotkeys = state.hotkeys.clone();
    let app_for_hotkeys = app.clone();

    let result = state.coordinator.patch_with_hooks(
        &patch,
        |cfg| forward_config_to_kernel(&kernel, cfg),
        |hk_cfg| hotkeys.rebind_hotkeys(&app_for_hotkeys, hk_cfg),
        maybe_sync_os_autostart,
    )?;

    emit_config_updated(&app, &result.config);
    crate::settings_window::sync_open_settings_window_appearance(&app, &result.config);
    crate::tray::sync_tray_conflict_state(
        &app,
        crate::tray::count_hotkey_conflicts(&result.hotkey_statuses),
        &result.config.general.language,
    );
    Ok(result)
}

#[tauri::command]
pub async fn reset_config(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<PatchConfigResult, IpcError> {
    let kernel = state.kernel.clone();
    let hotkeys = state.hotkeys.clone();
    let app_for_hotkeys = app.clone();

    let result = state.coordinator.reset_with_hooks(
        |cfg| forward_config_to_kernel(&kernel, cfg),
        |hk_cfg| hotkeys.rebind_hotkeys(&app_for_hotkeys, hk_cfg),
        maybe_sync_os_autostart,
    )?;

    info!(
        module = MODULE_NAME,
        action = "reset_config",
        "Reset configuration to defaults and flushed to disk"
    );
    emit_config_updated(&app, &result.config);
    crate::settings_window::sync_open_settings_window_appearance(&app, &result.config);
    crate::tray::sync_tray_conflict_state(
        &app,
        crate::tray::count_hotkey_conflicts(&result.hotkey_statuses),
        &result.config.general.language,
    );
    Ok(result)
}

#[tauri::command]
pub async fn export_config_json(state: State<'_, AppState>) -> Result<String, IpcError> {
    state.coordinator.export_json()
}

#[tauri::command]
pub async fn import_config_json(
    app: AppHandle,
    state: State<'_, AppState>,
    raw_json: String,
) -> Result<PatchConfigResult, IpcError> {
    let kernel = state.kernel.clone();
    let hotkeys = state.hotkeys.clone();
    let app_for_hotkeys = app.clone();

    let result = state.coordinator.import_with_hooks(
        &raw_json,
        |cfg| forward_config_to_kernel(&kernel, cfg),
        |hk_cfg| hotkeys.rebind_hotkeys(&app_for_hotkeys, hk_cfg),
        maybe_sync_os_autostart,
    )?;

    info!(
        module = MODULE_NAME,
        action = "import_config_json",
        "Imported and persisted external JSON configuration"
    );
    emit_config_updated(&app, &result.config);
    crate::settings_window::sync_open_settings_window_appearance(&app, &result.config);
    crate::tray::sync_tray_conflict_state(
        &app,
        crate::tray::count_hotkey_conflicts(&result.hotkey_statuses),
        &result.config.general.language,
    );
    Ok(result)
}

#[tauri::command]
pub async fn get_runtime_status(state: State<'_, AppState>) -> Result<RuntimeStatus, IpcError> {
    let stats = state.kernel.query_stats().map_err(IpcError::from)?;

    Ok(RuntimeStatus {
        is_elevated: is_current_process_elevated(),
        is_portable: state.data_paths.is_portable,
        managed_window_count: stats.managed_window_count,
        topmost_window_count: stats.topmost_window_count,
        pip_window_count: stats.pip_window_count,
        anchor_count: stats.anchor_count,
        filter_overlay_count: stats.filter_overlay_count,
        hotkey_statuses: state.coordinator.current_hotkey_statuses(),
        gpu: state.kernel.gpu_adapter().cloned(),
    })
}

#[tauri::command]
pub async fn list_running_apps(
    state: State<'_, AppState>,
) -> Result<Vec<RunningAppInfo>, IpcError> {
    let current_pid = std::process::id();
    let managed_profiles = state.kernel.query_managed_profiles().unwrap_or_default();
    let mut apps =
        tauri::async_runtime::spawn_blocking(move || enumerate_running_apps(Some(current_pid)))
            .await
            .map_err(|err| {
                let ipc_err =
                    IpcError::new("IPC_ERROR", format!("枚举当前运行桌面应用失败：{err}"));
                error!(
                    module = MODULE_NAME,
                    action = "list_running_apps_join_failed",
                    trace_id = %ipc_err.trace_id,
                    error = %err,
                    "Blocking task failed while enumerating running applications"
                );
                ipc_err
            })?;

    for app in &mut apps {
        if let Some(snapshot) = managed_profiles.get(&app.hwnd) {
            app.active_profile_snapshot = Some(snapshot.clone());
        }
    }

    Ok(apps)
}

#[tauri::command]
pub async fn save_app_profile(
    app: AppHandle,
    state: State<'_, AppState>,
    profile: SavedAppProfile,
) -> Result<AppConfig, IpcError> {
    let kernel = state.kernel.clone();
    let updated = state
        .coordinator
        .save_profile_with_hook(profile, |cfg| forward_config_to_kernel(&kernel, cfg))?;

    info!(
        module = MODULE_NAME,
        action = "save_app_profile",
        total_profiles = updated.app_rules.saved_profiles.len(),
        "Saved application profile and flushed configuration"
    );
    emit_config_updated(&app, &updated);
    Ok(updated)
}

#[tauri::command]
pub async fn delete_app_profile(
    app: AppHandle,
    state: State<'_, AppState>,
    profile_id: String,
) -> Result<AppConfig, IpcError> {
    let kernel = state.kernel.clone();
    let updated = state
        .coordinator
        .delete_profile_with_hook(&profile_id, |cfg| forward_config_to_kernel(&kernel, cfg))?;

    info!(
        module = MODULE_NAME,
        action = "delete_app_profile",
        total_profiles = updated.app_rules.saved_profiles.len(),
        "Deleted application profile and flushed configuration"
    );
    emit_config_updated(&app, &updated);
    Ok(updated)
}

#[tauri::command]
pub async fn request_admin_restart(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), IpcError> {
    if is_current_process_elevated() {
        info!(
            module = MODULE_NAME,
            action = "request_admin_restart_already_elevated",
            "Current process is already running with administrator elevation"
        );
        return Ok(());
    }

    state
        .coordinator
        .saver()
        .flush_now()
        .map_err(IpcError::from)?;

    let exe_path = env::current_exe()
        .map_err(|err| IpcError::new("IO_ERROR", format!("无法定位当前可执行文件路径：{err}")))?;
    let open_settings = app.get_webview_window(SETTINGS_WINDOW_LABEL).is_some();

    request_uac_elevation_relaunch(&exe_path, std::process::id(), open_settings)
        .map_err(IpcError::from)?;

    info!(
        module = MODULE_NAME,
        action = "request_admin_restart_handoff",
        open_settings,
        "UAC elevation relaunch succeeded; retiring non-elevated instance"
    );

    let app_for_exit = app.clone();
    if let Err(err) = thread::Builder::new()
        .name("lumapane-uac-retire".to_string())
        .spawn(move || {
            thread::sleep(Duration::from_millis(25));
            request_graceful_app_exit(&app_for_exit);
        })
    {
        warn!(
            module = MODULE_NAME,
            action = "spawn_uac_retire_thread_failed",
            error = %err,
            "Failed to spawn deferred retirement thread; triggering graceful exit directly"
        );
        request_graceful_app_exit(&app);
    }

    Ok(())
}

#[tauri::command]
pub async fn restore_all_windows(
    state: State<'_, AppState>,
) -> Result<RestoreWindowsResult, IpcError> {
    let restored_count = state.kernel.restore_all_windows().map_err(IpcError::from)?;
    info!(
        module = MODULE_NAME,
        action = "restore_all_windows",
        restored_count,
        "Restored all managed external windows via IPC command"
    );
    Ok(RestoreWindowsResult { restored_count })
}

#[tauri::command]
pub async fn trigger_batch_macro(
    state: State<'_, AppState>,
    action: BatchMacroAction,
) -> Result<(), IpcError> {
    state
        .kernel
        .run_batch_macro(action)
        .map_err(IpcError::from)?;
    info!(
        module = MODULE_NAME,
        action = "trigger_batch_macro",
        macro_action = ?action,
        "Dispatched batch macro via IPC command"
    );
    Ok(())
}

#[tauri::command]
pub async fn set_hotkeys_suspended(
    app: AppHandle,
    state: State<'_, AppState>,
    suspended: bool,
) -> Result<(), IpcError> {
    let _ = state.kernel.set_modifier_wheel_suspended(suspended);
    let cfg = state.coordinator.current_config();
    if let Some(statuses) = state.hotkeys.set_suspended(&app, suspended, &cfg.hotkeys) {
        state.coordinator.update_hotkey_statuses(statuses.clone());
        crate::tray::sync_tray_conflict_state(
            &app,
            crate::tray::count_hotkey_conflicts(&statuses),
            &cfg.general.language,
        );
    }
    Ok(())
}

#[tauri::command]
pub async fn probe_hotkey_availability(
    app: AppHandle,
    state: State<'_, AppState>,
    combo: String,
    action: Option<HotkeyAction>,
) -> Result<HotkeyProbeResult, IpcError> {
    let cfg = state.coordinator.current_config();
    let mut result = state
        .hotkeys
        .probe_availability(&app, &combo, &cfg.hotkeys, action);
    if !result.available && !result.canonical.is_empty() {
        let canonical = result.canonical.clone();
        let owners = tauri::async_runtime::spawn_blocking(move || {
            let running_exes = lumapane_win32::enumerate_running_process_names();
            match_likely_hotkey_owners(&canonical, &running_exes)
        })
        .await
        .unwrap_or_default();
        result.likely_owners = owners;
    }
    Ok(result)
}

#[tauri::command]
pub async fn capture_hotkey_conflict_owner(
    app: AppHandle,
    state: State<'_, AppState>,
    timeout_ms: Option<u64>,
) -> Result<HotkeyOwnerCaptureResult, IpcError> {
    let cfg = state.coordinator.current_config();
    let effective_timeout_ms = timeout_ms.unwrap_or(5_000).clamp(500, 10_000);
    let current_pid = std::process::id();

    let _ = state.hotkeys.set_suspended(&app, true, &cfg.hotkeys);

    let capture_res = tauri::async_runtime::spawn_blocking(move || {
        lumapane_win32::capture_foreground_or_popup_owner(current_pid, effective_timeout_ms)
    })
    .await;

    let latest_cfg = state.coordinator.current_config();
    if let Some(statuses) = state.hotkeys.set_suspended(&app, false, &latest_cfg.hotkeys) {
        state.coordinator.update_hotkey_statuses(statuses.clone());
        crate::tray::sync_tray_conflict_state(
            &app,
            crate::tray::count_hotkey_conflicts(&statuses),
            &latest_cfg.general.language,
        );
    }

    match capture_res {
        Ok(result) => Ok(result),
        Err(err) => Err(IpcError::new(
            "HOTKEY_OWNER_CAPTURE_FAILED",
            format!("定位快捷键占用程序时发生内部错误：{err}"),
        )),
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
    use std::thread;
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

    use lumapane_core::analyze_hotkeys_config;
    use serde_json::json;

    use super::*;

    static CMD_TEST_SEQ: AtomicU64 = AtomicU64::new(1);

    struct TempStoreDir {
        dir: PathBuf,
    }

    impl TempStoreDir {
        fn new(label: &str) -> Self {
            let seq = CMD_TEST_SEQ.fetch_add(1, Ordering::Relaxed);
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos();
            let dir = std::env::temp_dir().join(format!(
                "lumapane_tauri_cmd_{label}_{}_{}_{}",
                std::process::id(),
                nanos,
                seq
            ));
            fs::create_dir_all(&dir).expect("create temp dir");
            Self { dir }
        }

        fn config_store(&self) -> ConfigStore {
            ConfigStore::new(self.dir.join("config.json"))
        }
    }

    impl Drop for TempStoreDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    #[test]
    fn debounced_config_saver_coalesces_ten_rapid_updates_into_single_disk_write() {
        let temp = TempStoreDir::new("coalesce_10");
        let store = temp.config_store();
        let saver = DebouncedConfigSaver::new(store.clone(), Duration::from_millis(300));

        for idx in 1..=10_u8 {
            let mut cfg = AppConfig::default();
            cfg.opacity.default_opacity_percent = 50 + idx;
            saver.schedule_save(cfg);
            thread::sleep(Duration::from_millis(4));
        }

        assert_eq!(saver.save_count(), 0);

        let deadline = Instant::now() + Duration::from_millis(1200);
        while saver.save_count() == 0 && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(20));
        }

        assert_eq!(saver.save_count(), 1);
        let (on_disk, backup) = store.load_or_recover().expect("read saved config");
        assert!(backup.is_none());
        assert_eq!(on_disk.opacity.default_opacity_percent, 60);

        saver.shutdown_and_flush().expect("clean shutdown");
        assert_eq!(saver.save_count(), 1);
    }

    #[test]
    fn debounced_config_saver_flush_now_persists_immediately_without_duplicate_later_write() {
        let temp = TempStoreDir::new("flush_now");
        let store = temp.config_store();
        let saver = DebouncedConfigSaver::new(store.clone(), Duration::from_millis(300));

        let mut cfg = AppConfig::default();
        cfg.topmost.border_width = 6;
        saver.schedule_save(cfg);

        saver.flush_now().expect("immediate flush");
        assert_eq!(saver.save_count(), 1);

        let (loaded, _) = store.load_or_recover().expect("load after flush_now");
        assert_eq!(loaded.topmost.border_width, 6);

        thread::sleep(Duration::from_millis(360));
        assert_eq!(saver.save_count(), 1);

        saver.shutdown_and_flush().expect("clean shutdown");
    }

    #[test]
    fn coordinator_patch_updates_memory_at_0ms_normalizes_hotkeys_and_rejects_invalid_hex() {
        let temp = TempStoreDir::new("coord_patch");
        let store = temp.config_store();
        let (initial, _) = store.load_or_recover().expect("seed initial config");
        let initial_statuses = analyze_hotkeys_config(&initial.hotkeys);
        let saver = DebouncedConfigSaver::new(store, Duration::from_millis(300));
        let coord = ConfigCoordinator::new(Arc::new(initial), initial_statuses, saver);

        let kernel_updates = AtomicUsize::new(0);
        let hotkey_rebinds = AtomicUsize::new(0);
        let autostart_syncs = AtomicUsize::new(0);

        let res1 = coord
            .patch_with_hooks(
                &json!({ "opacity": { "defaultOpacityPercent": 1 } }),
                |cfg| {
                    assert_eq!(cfg.opacity.default_opacity_percent, 3);
                    kernel_updates.fetch_add(1, Ordering::SeqCst);
                    Ok(())
                },
                |hk| {
                    hotkey_rebinds.fetch_add(1, Ordering::SeqCst);
                    analyze_hotkeys_config(hk)
                },
                |_, _| {
                    autostart_syncs.fetch_add(1, Ordering::SeqCst);
                    Vec::new()
                },
            )
            .expect("opacity patch should succeed");

        assert_eq!(res1.config.opacity.default_opacity_percent, 3);
        assert_eq!(coord.current_config().opacity.default_opacity_percent, 3);
        assert_eq!(kernel_updates.load(Ordering::SeqCst), 1);
        assert_eq!(hotkey_rebinds.load(Ordering::SeqCst), 0);
        assert_eq!(autostart_syncs.load(Ordering::SeqCst), 0);

        let res2 = coord
            .patch_with_hooks(
                &json!({
                    "general": { "launchAtStartup": true },
                    "hotkeys": {
                        "toggleTopmost": " shift + alt + k ",
                        "toggleDark": "   "
                    }
                }),
                |_| {
                    kernel_updates.fetch_add(1, Ordering::SeqCst);
                    Ok(())
                },
                |hk| {
                    hotkey_rebinds.fetch_add(1, Ordering::SeqCst);
                    analyze_hotkeys_config(hk)
                },
                |launch, _admin| {
                    assert!(launch);
                    autostart_syncs.fetch_add(1, Ordering::SeqCst);
                    Vec::new()
                },
            )
            .expect("hotkey & autostart patch should succeed");

        assert_eq!(res2.config.hotkeys.toggle_topmost, "Alt+Shift+K");
        assert_eq!(res2.config.hotkeys.toggle_dark, "");
        assert_eq!(
            res2.hotkey_statuses.get(&HotkeyAction::ToggleDark),
            Some(&HotkeyBindState::Disabled)
        );
        assert_eq!(hotkey_rebinds.load(Ordering::SeqCst), 1);
        assert_eq!(autostart_syncs.load(Ordering::SeqCst), 1);

        let err = coord
            .patch_with_hooks(
                &json!({ "topmost": { "borderColor": "bad-hex" } }),
                |_| Ok(()),
                analyze_hotkeys_config,
                |_, _| Vec::new(),
            )
            .expect_err("invalid borderColor must fail");
        assert_eq!(err.code, "VALIDATION_ERROR");
        assert!(!err.trace_id.is_empty());
        assert_eq!(coord.current_config().topmost.border_color, "#3B82F6");

        coord.saver().shutdown_and_flush().expect("shutdown saver");
    }

    #[test]
    fn coordinator_profile_upsert_exe_normalization_regex_validation_and_import_reset() {
        let temp = TempStoreDir::new("coord_profiles");
        let store = temp.config_store();
        let (initial, _) = store.load_or_recover().expect("seed initial config");
        let initial_statuses = analyze_hotkeys_config(&initial.hotkeys);
        let saver = DebouncedConfigSaver::new(store.clone(), Duration::from_millis(300));
        let coord = ConfigCoordinator::new(Arc::new(initial), initial_statuses, saver);

        let empty_exe_err = coord
            .save_profile_with_hook(
                SavedAppProfile {
                    id: "p1".to_string(),
                    exe_name: "   ".to_string(),
                    ..SavedAppProfile::default()
                },
                |_| Ok(()),
            )
            .expect_err("empty exeName must fail");
        assert_eq!(empty_exe_err.code, "VALIDATION_ERROR");

        let bad_regex_err = coord
            .save_profile_with_hook(
                SavedAppProfile {
                    id: "p1".to_string(),
                    enabled: false,
                    exe_name: "notepad.exe".to_string(),
                    title_regex: Some("[unclosed".to_string()),
                    topmost: Some(true),
                    ..SavedAppProfile::default()
                },
                |_| Ok(()),
            )
            .expect_err("invalid regex must fail");
        assert_eq!(bad_regex_err.code, "VALIDATION_ERROR");

        let empty_rule_err = coord
            .save_profile_with_hook(
                SavedAppProfile {
                    id: "p-empty".to_string(),
                    exe_name: "notepad.exe".to_string(),
                    ..SavedAppProfile::default()
                },
                |_| Ok(()),
            )
            .expect_err("profile without any active rule must fail");
        assert_eq!(empty_rule_err.code, "VALIDATION_ERROR");

        let disabled_toggles_err = coord
            .save_profile_with_hook(
                SavedAppProfile {
                    id: "p-disabled-toggles".to_string(),
                    exe_name: "notepad.exe".to_string(),
                    acrylic_mode: Some(false),
                    spotlight_enabled: Some(false),
                    ..SavedAppProfile::default()
                },
                |_| Ok(()),
            )
            .expect_err("profile with only false acrylic/spotlight flags must fail");
        assert_eq!(disabled_toggles_err.code, "VALIDATION_ERROR");

        let after_insert = coord
            .save_profile_with_hook(
                SavedAppProfile {
                    id: "prof-np".to_string(),
                    enabled: true,
                    exe_name: r"C:\Windows\System32\Notepad".to_string(),
                    class_pattern: Some("  Notepad  ".to_string()),
                    title_regex: Some("^.*记事本$".to_string()),
                    topmost: Some(true),
                    opacity_percent: Some(3),
                    ..SavedAppProfile::default()
                },
                |_| Ok(()),
            )
            .expect("valid profile save");

        assert_eq!(after_insert.app_rules.saved_profiles.len(), 1);
        assert_eq!(
            after_insert.app_rules.saved_profiles[0].exe_name,
            "notepad.exe"
        );
        assert_eq!(
            after_insert.app_rules.saved_profiles[0]
                .class_pattern
                .as_deref(),
            Some("Notepad")
        );
        assert_eq!(
            after_insert.app_rules.saved_profiles[0].opacity_percent,
            Some(3)
        );
        assert_eq!(coord.saver().save_count(), 1);

        let after_upsert = coord
            .save_profile_with_hook(
                SavedAppProfile {
                    id: "prof-np".to_string(),
                    enabled: true,
                    exe_name: "NOTEPAD.EXE".to_string(),
                    opacity_percent: Some(85),
                    ..SavedAppProfile::default()
                },
                |_| Ok(()),
            )
            .expect("upsert profile");
        assert_eq!(after_upsert.app_rules.saved_profiles.len(), 1);
        assert_eq!(
            after_upsert.app_rules.saved_profiles[0].opacity_percent,
            Some(85)
        );

        let exported = coord.export_json().expect("export json");
        let reset_res = coord
            .reset_with_hooks(|_| Ok(()), analyze_hotkeys_config, |_, _| Vec::new())
            .expect("reset config");
        assert!(reset_res.config.app_rules.saved_profiles.is_empty());

        let bad_import = coord
            .import_with_hooks("{corrupt", |_| Ok(()), analyze_hotkeys_config, |_, _| Vec::new())
            .expect_err("corrupt json must fail");
        assert_eq!(bad_import.code, "JSON_ERROR");

        let imported = coord
            .import_with_hooks(&exported, |_| Ok(()), analyze_hotkeys_config, |_, _| Vec::new())
            .expect("import exported json");
        assert_eq!(imported.config.app_rules.saved_profiles.len(), 1);

        let after_delete = coord
            .delete_profile_with_hook("prof-np", |_| Ok(()))
            .expect("delete profile");
        assert!(after_delete.app_rules.saved_profiles.is_empty());

        let (disk_final, _) = store.load_or_recover().expect("disk reload");
        assert!(disk_final.app_rules.saved_profiles.is_empty());

        coord.saver().shutdown_and_flush().expect("shutdown saver");
    }

    #[test]
    fn failed_import_and_failed_kernel_preserve_pending_debounced_edits_and_state() {
        let temp = TempStoreDir::new("preserve_pending_on_failed_import");
        let store = temp.config_store();
        let (initial, _) = store.load_or_recover().expect("seed initial config");
        let initial_statuses = analyze_hotkeys_config(&initial.hotkeys);
        let saver = DebouncedConfigSaver::new(store.clone(), Duration::from_secs(30));
        let coord = ConfigCoordinator::new(Arc::new(initial), initial_statuses, saver);

        // Schedule a pending debounced patch (30s debounce window so it remains pending in memory).
        let patched = coord
            .patch_with_hooks(
                &json!({ "opacity": { "defaultOpacityPercent": 42 } }),
                |_| Ok(()),
                analyze_hotkeys_config,
                |_, _| Vec::new(),
            )
            .expect("initial patch succeeds");
        assert_eq!(patched.config.opacity.default_opacity_percent, 42);
        assert_eq!(coord.saver().save_count(), 0);

        // Malformed JSON import must fail AND preserve the pending 42% debounced edit.
        let malformed_err = coord
            .import_with_hooks(
                "{ invalid json",
                |_| Ok(()),
                analyze_hotkeys_config,
                |_, _| Vec::new(),
            )
            .expect_err("malformed import must fail");
        assert_eq!(malformed_err.code, "JSON_ERROR");
        assert_eq!(coord.current_config().opacity.default_opacity_percent, 42);

        // Semantically invalid JSON import must also fail AND preserve the pending 42% debounced edit.
        let semantic_err = coord
            .import_with_hooks(
                r##"{"topmost":{"borderColor":"not-hex"}}"##,
                |_| Ok(()),
                analyze_hotkeys_config,
                |_, _| Vec::new(),
            )
            .expect_err("invalid hex import must fail");
        assert_eq!(semantic_err.code, "VALIDATION_ERROR");

        // Kernel dispatch failure on patch/reset/import/profile must NOT mutate memory or disk.
        let kernel_err = || Err(IpcError::new("IPC_ERROR", "kernel channel closed"));
        assert!(coord
            .patch_with_hooks(
                &json!({ "opacity": { "defaultOpacityPercent": 90 } }),
                |_| kernel_err(),
                analyze_hotkeys_config,
                |_, _| Vec::new(),
            )
            .is_err());
        assert_eq!(coord.current_config().opacity.default_opacity_percent, 42);

        assert!(coord
            .reset_with_hooks(|_| kernel_err(), analyze_hotkeys_config, |_, _| Vec::new())
            .is_err());
        assert_eq!(coord.current_config().opacity.default_opacity_percent, 42);

        assert!(coord
            .import_with_hooks(
                r#"{"opacity":{"defaultOpacityPercent":88}}"#,
                |_| kernel_err(),
                analyze_hotkeys_config,
                |_, _| Vec::new(),
            )
            .is_err());
        assert_eq!(coord.current_config().opacity.default_opacity_percent, 42);

        assert!(coord
            .save_profile_with_hook(
                SavedAppProfile {
                    id: "prof-fail".to_string(),
                    exe_name: "notepad.exe".to_string(),
                    topmost: Some(true),
                    ..SavedAppProfile::default()
                },
                |_| kernel_err(),
            )
            .is_err());
        assert!(coord.current_config().app_rules.saved_profiles.is_empty());

        assert!(coord
            .delete_profile_with_hook("nonexistent", |_| kernel_err())
            .is_err());

        // Flushing now must write the preserved 42% pending edit to disk.
        coord
            .saver()
            .flush_now()
            .expect("flush pending patch after failed imports");
        let (on_disk, _) = store.load_or_recover().expect("reload flushed config");
        assert_eq!(on_disk.opacity.default_opacity_percent, 42);

        coord.saver().shutdown_and_flush().expect("shutdown saver");
    }

    #[test]
    fn concurrent_patch_and_reset_keep_memory_kernel_and_disk_consistent() {
        let temp = TempStoreDir::new("concurrent_coord");
        let store = temp.config_store();
        let (initial, _) = store.load_or_recover().expect("seed initial config");
        let initial_arc = Arc::new(initial);
        let initial_statuses = analyze_hotkeys_config(&initial_arc.hotkeys);
        let saver = DebouncedConfigSaver::new(store.clone(), Duration::from_millis(80));
        let coord = Arc::new(ConfigCoordinator::new(
            Arc::clone(&initial_arc),
            initial_statuses,
            saver,
        ));
        let latest_kernel_cfg = Arc::new(Mutex::new(Arc::clone(&initial_arc)));

        let mut handles = Vec::new();
        for worker_idx in 0..6_u8 {
            let coord_clone = Arc::clone(&coord);
            let kernel_slot = Arc::clone(&latest_kernel_cfg);
            handles.push(thread::spawn(move || {
                for step in 0..15_u8 {
                    if (worker_idx + step) % 4 == 0 {
                        let slot_inner = Arc::clone(&kernel_slot);
                        coord_clone
                            .reset_with_hooks(
                                move |cfg| {
                                    if worker_idx % 2 == 0 {
                                        thread::yield_now();
                                    }
                                    *slot_inner.lock().expect("kernel lock") = cfg;
                                    Ok(())
                                },
                                analyze_hotkeys_config,
                                |_, _| Vec::new(),
                            )
                            .expect("concurrent reset");
                    } else {
                        let opacity = 20 + ((worker_idx * 11 + step * 3) % 75);
                        let width = 1 + ((worker_idx + step) % 8);
                        let slot_inner = Arc::clone(&kernel_slot);
                        coord_clone
                            .patch_with_hooks(
                                &json!({
                                    "opacity": { "defaultOpacityPercent": opacity },
                                    "topmost": { "borderWidth": width }
                                }),
                                move |cfg| {
                                    if step % 2 == 0 {
                                        thread::yield_now();
                                    }
                                    *slot_inner.lock().expect("kernel lock") = cfg;
                                    Ok(())
                                },
                                analyze_hotkeys_config,
                                |_, _| Vec::new(),
                            )
                            .expect("concurrent patch");
                    }
                }
            }));
        }

        for handle in handles {
            handle.join().expect("worker join");
        }

        coord.saver().flush_now().expect("final flush");
        let mem_cfg = (*coord.current_config()).clone();
        let kernel_cfg = (**latest_kernel_cfg.lock().expect("kernel lock")).clone();
        let (disk_cfg, _) = store.load_or_recover().expect("reload disk config");

        assert_eq!(
            mem_cfg, kernel_cfg,
            "in-memory config diverged from latest kernel snapshot"
        );
        assert_eq!(
            mem_cfg, disk_cfg,
            "in-memory config diverged from flushed disk config.json"
        );

        coord.saver().shutdown_and_flush().expect("shutdown saver");
    }

    #[test]
    fn unprivileged_admin_autostart_emits_clear_downgrade_warning() {
        let warnings = evaluate_autostart_warnings(true, true, false, None);
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("降级为普通模式"));

        let temp = TempStoreDir::new("admin_autostart_warn");
        let store = temp.config_store();
        let (initial, _) = store.load_or_recover().expect("seed initial config");
        let initial_statuses = analyze_hotkeys_config(&initial.hotkeys);
        let saver = DebouncedConfigSaver::new(store, Duration::from_millis(300));
        let coord = ConfigCoordinator::new(Arc::new(initial), initial_statuses, saver);

        let res = coord
            .patch_with_hooks(
                &json!({ "general": { "launchAtStartup": true, "runAsAdmin": true } }),
                |_| Ok(()),
                analyze_hotkeys_config,
                |launch, admin| evaluate_autostart_warnings(launch, admin, false, None),
            )
            .expect("patch should succeed with warnings");
        assert_eq!(res.warnings.len(), 1);
        assert!(res.warnings[0].contains("立即提权重启"));

        let elevated_warnings = evaluate_autostart_warnings(true, true, true, None);
        assert!(elevated_warnings.is_empty());

        coord.saver().shutdown_and_flush().expect("shutdown saver");
    }

    #[test]
    fn coordinator_profile_clears_shader_effects_when_acrylic_enabled_and_accepts_filters() {
        let temp = TempStoreDir::new("coord_profile_filters");
        let store = temp.config_store();
        let (initial, _) = store.load_or_recover().expect("seed initial config");
        let initial_statuses = analyze_hotkeys_config(&initial.hotkeys);
        let saver = DebouncedConfigSaver::new(store, Duration::from_millis(300));
        let coord = ConfigCoordinator::new(Arc::new(initial), initial_statuses, saver);

        let acrylic_saved = coord
            .save_profile_with_hook(
                SavedAppProfile {
                    id: "prof-acrylic".to_string(),
                    exe_name: "notepad.exe".to_string(),
                    shader_effects: lumapane_core::WindowShaderEffects {
                        smart_dark: true,
                        paper_tint: true,
                        ..lumapane_core::WindowShaderEffects::default()
                    },
                    acrylic_mode: Some(true),
                    ..SavedAppProfile::default()
                },
                |_| Ok(()),
            )
            .expect("acrylic profile should clear shader effects and succeed");
        assert_eq!(acrylic_saved.app_rules.saved_profiles.len(), 1);
        assert_eq!(
            acrylic_saved.app_rules.saved_profiles[0].acrylic_mode,
            Some(true)
        );
        assert!(!acrylic_saved.app_rules.saved_profiles[0]
            .shader_effects
            .is_any_active());

        let shader_spotlight_saved = coord
            .save_profile_with_hook(
                SavedAppProfile {
                    id: "prof-shader-spot".to_string(),
                    exe_name: "code.exe".to_string(),
                    shader_effects: lumapane_core::WindowShaderEffects {
                        smart_dark: true,
                        monochrome: false,
                        paper_tint: true,
                        dimmer: true,
                    },
                    spotlight_enabled: Some(true),
                    ..SavedAppProfile::default()
                },
                |_| Ok(()),
            )
            .expect("shader + spotlight profile should succeed");
        assert_eq!(shader_spotlight_saved.app_rules.saved_profiles.len(), 2);
        assert!(shader_spotlight_saved.app_rules.saved_profiles[1]
            .shader_effects
            .is_any_active());
        assert_eq!(
            shader_spotlight_saved.app_rules.saved_profiles[1].spotlight_enabled,
            Some(true)
        );

        coord.saver().shutdown_and_flush().expect("shutdown saver");
    }

    #[test]
    fn canonicalize_hotkeys_lenient_normalizes_wheel_modifier_only_and_preserves_invalid_standard() {
        let mut cfg = HotkeysConfig {
            wheel_opacity_coarse: "shift + alt".to_string(),
            toggle_topmost: "Ctrl+Alt".to_string(),
            ..HotkeysConfig::default()
        };

        let changed = canonicalize_hotkeys_lenient(&mut cfg);
        assert!(changed);
        assert_eq!(cfg.wheel_opacity_coarse, "Alt+Shift");
        assert_eq!(cfg.toggle_topmost, "Ctrl+Alt");
    }
}
