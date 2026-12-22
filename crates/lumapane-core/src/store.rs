//! Data path resolution, atomic JSON persistence, and corrupt-config recovery store.

use std::env;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;

use crate::config::AppConfig;
use crate::error::CoreResult;

const CONFIG_FILE_NAME: &str = "config.json";
const LEDGER_FILE_NAME: &str = "recovery_ledger.json";
const PORTABLE_FLAG_NAME: &str = "portable.flag";
const APP_DIR_NAME: &str = "LumaPane";

static ATOMIC_TMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// Resolved data, log, config, and recovery-ledger paths for the current runtime mode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataPaths {
    pub data_dir: PathBuf,
    pub log_dir: PathBuf,
    pub config_file: PathBuf,
    pub ledger_file: PathBuf,
    pub is_portable: bool,
}

impl DataPaths {
    /// Resolves data and log paths by reading `LUMAPANE_DATA_DIR`, `APPDATA`, `LOCALAPPDATA`,
    /// `APP_ENV`, and `LOG_DIR` from the process environment.
    #[must_use]
    pub fn resolve_from_env(exe_dir: &Path) -> Self {
        let data_dir_override = env_non_empty_path("LUMAPANE_DATA_DIR");
        let appdata_env = env_non_empty_path("APPDATA");
        let localappdata_env = env_non_empty_path("LOCALAPPDATA");

        let is_dev = match env::var("APP_ENV") {
            Ok(val) if !val.trim().is_empty() => {
                matches!(val.trim().to_ascii_lowercase().as_str(), "development" | "dev")
            }
            _ => cfg!(debug_assertions),
        };

        let repo_or_cwd_log_dir = env_non_empty_path("LOG_DIR")
            .map(|p| match env::current_dir() {
                Ok(cwd) => cwd.join(p),
                Err(_) => p,
            })
            .or_else(|| env::current_dir().ok().map(|cwd| cwd.join("logs")));

        resolve_data_paths(
            exe_dir,
            data_dir_override.as_deref(),
            appdata_env.as_deref(),
            localappdata_env.as_deref(),
            is_dev,
            repo_or_cwd_log_dir.as_deref(),
        )
    }
}

/// Pure, deterministic resolver for LumaPane data and log paths.
///
/// Precedence:
/// 1. Explicit `data_dir_override` (e.g. `LUMAPANE_DATA_DIR`) when `Some` and non-empty.
/// 2. Portable mode when `exe_dir/portable.flag` exists.
/// 3. Standard installed/dev layout under `APPDATA/LumaPane` and dev or `LOCALAPPDATA` logs.
#[must_use]
pub fn resolve_data_paths(
    exe_dir: &Path,
    data_dir_override: Option<&Path>,
    appdata_env: Option<&Path>,
    localappdata_env: Option<&Path>,
    is_dev: bool,
    repo_or_cwd_log_dir: Option<&Path>,
) -> DataPaths {
    let (data_dir, log_dir, is_portable) = if let Some(dir) = non_empty_path(data_dir_override) {
        (dir.to_path_buf(), dir.join("logs"), false)
    } else if exe_dir.join(PORTABLE_FLAG_NAME).exists() {
        (exe_dir.to_path_buf(), exe_dir.join("logs"), true)
    } else {
        let data_dir = non_empty_path(appdata_env)
            .unwrap_or(exe_dir)
            .join(APP_DIR_NAME);
        let log_dir = if is_dev {
            non_empty_path(repo_or_cwd_log_dir)
                .unwrap_or(exe_dir)
                .to_path_buf()
        } else {
            non_empty_path(localappdata_env)
                .unwrap_or(exe_dir)
                .join(APP_DIR_NAME)
                .join("logs")
        };
        (data_dir, log_dir, false)
    };

    let config_file = data_dir.join(CONFIG_FILE_NAME);
    let ledger_file = data_dir.join(LEDGER_FILE_NAME);

    DataPaths {
        data_dir,
        log_dir,
        config_file,
        ledger_file,
        is_portable,
    }
}

/// Serializes `value` as 2-space pretty JSON with a trailing newline and writes it atomically
/// via a sibling temporary file + `File::sync_all()` + `fs::rename`.
pub fn atomic_write_json<T: Serialize>(target_path: &Path, value: &T) -> CoreResult<()> {
    let parent = target_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;

    let mut payload = serde_json::to_string_pretty(value)?;
    payload.push('\n');

    let file_name = target_path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("data.json");
    let seq = ATOMIC_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_path = parent.join(format!(".{file_name}.tmp.{}.{seq}", std::process::id()));

    let write_result = (|| -> CoreResult<()> {
        let mut file = File::create(&tmp_path)?;
        file.write_all(payload.as_bytes())?;
        file.flush()?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp_path, target_path)?;
        Ok(())
    })();

    if write_result.is_err() {
        let _ = fs::remove_file(&tmp_path);
    }

    write_result
}

/// Persistent store for `config.json` with atomic saves, import/export, and corrupt-file recovery.
#[derive(Debug, Clone)]
pub struct ConfigStore {
    config_path: PathBuf,
}

impl ConfigStore {
    /// Creates a store targeting the given `config.json` path.
    #[must_use]
    pub fn new(config_path: impl Into<PathBuf>) -> Self {
        Self {
            config_path: config_path.into(),
        }
    }

    /// Creates a store from resolved [`DataPaths`].
    #[must_use]
    pub fn from_data_paths(paths: &DataPaths) -> Self {
        Self::new(paths.config_file.clone())
    }

    /// Returns the managed configuration file path.
    #[must_use]
    pub fn config_path(&self) -> &Path {
        &self.config_path
    }

    /// Loads `config.json` if valid; creates defaults when missing; backs up corrupt or invalid
    /// files to `config.corrupt.<unix_epoch_ms>.json` and resets to defaults without losing data.
    pub fn load_or_recover(&self) -> CoreResult<(AppConfig, Option<PathBuf>)> {
        if !self.config_path.exists() {
            let default_cfg = AppConfig::default();
            self.save(&default_cfg)?;
            return Ok((default_cfg, None));
        }

        let raw = fs::read_to_string(&self.config_path)?;
        match parse_and_validate_config(&raw) {
            Ok(cfg) => Ok((cfg, None)),
            Err(_) => {
                let backup_path = next_corrupt_backup_path(&self.config_path);
                fs::rename(&self.config_path, &backup_path)?;
                let default_cfg = AppConfig::default();
                self.save(&default_cfg)?;
                Ok((default_cfg, Some(backup_path)))
            }
        }
    }

    /// Validates, clamps, and atomically writes `config` to disk.
    pub fn save(&self, config: &AppConfig) -> CoreResult<()> {
        let mut validated = config.clone();
        validated.validate_and_clamp()?;
        atomic_write_json(&self.config_path, &validated)
    }

    /// Exports `config` as formatted 2-space pretty JSON with a trailing newline.
    pub fn export_json(&self, config: &AppConfig) -> CoreResult<String> {
        let mut payload = serde_json::to_string_pretty(config)?;
        payload.push('\n');
        Ok(payload)
    }

    /// Parses, validates, clamps, and atomically saves an imported JSON configuration string.
    pub fn import_json_str(&self, raw_json: &str) -> CoreResult<AppConfig> {
        let cfg = parse_and_validate_config(raw_json)?;
        atomic_write_json(&self.config_path, &cfg)?;
        Ok(cfg)
    }
}

fn parse_and_validate_config(raw_json: &str) -> CoreResult<AppConfig> {
    let mut cfg: AppConfig = serde_json::from_str(raw_json)?;
    cfg.validate_and_clamp()?;
    Ok(cfg)
}

fn next_corrupt_backup_path(config_path: &Path) -> PathBuf {
    let parent = config_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let epoch_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();

    let primary = parent.join(format!("config.corrupt.{epoch_ms}.json"));
    if !primary.exists() {
        return primary;
    }

    for suffix in 1_u32..=1000 {
        let candidate = parent.join(format!("config.corrupt.{epoch_ms}.{suffix}.json"));
        if !candidate.exists() {
            return candidate;
        }
    }
    primary
}

fn non_empty_path(path: Option<&Path>) -> Option<&Path> {
    path.filter(|p| {
        !p.as_os_str().is_empty() && p.to_str().is_none_or(|s| !s.trim().is_empty())
    })
}

fn env_non_empty_path(key: &str) -> Option<PathBuf> {
    env::var_os(key).and_then(|val| {
        if val.is_empty() {
            return None;
        }
        if let Some(text) = val.to_str() {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                return None;
            }
            return Some(PathBuf::from(trimmed));
        }
        Some(PathBuf::from(val))
    })
}
