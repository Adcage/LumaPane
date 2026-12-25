//! Cross-layer pure Rust domain protocol types shared across core, Win32, overlay, and Tauri IPC.

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::SyncSender;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{json, Value};

use crate::config::{
    AppConfig, NormalizedCropRect, SpotlightScope, SpotlightShape, WheelAdjustTarget,
    WheelPrecision, WindowFilterToggleKind, WindowShaderEffects,
};
use crate::error::CoreError;
use crate::hotkey::{HotkeyAction, HotkeyBindState};

static TRACE_COUNTER: AtomicU64 = AtomicU64::new(1);

/// Platform-neutral wrapper around a Win32 `HWND` value serialized over JSON as `i64`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct HwndId(pub isize);

impl HwndId {
    /// Wraps a raw `isize` handle value.
    #[must_use]
    pub const fn from_raw(raw: isize) -> Self {
        Self(raw)
    }

    /// Returns the underlying raw `isize` handle value.
    #[must_use]
    pub const fn raw(self) -> isize {
        self.0
    }

    /// Converts the handle value into a fixed-width `i64` for serialization and ledger storage.
    #[must_use]
    pub const fn as_i64(self) -> i64 {
        self.0 as i64
    }

    /// Reconstructs an [`HwndId`] from a serialized `i64` handle value.
    #[must_use]
    pub fn from_i64(v: i64) -> Self {
        Self(v as isize)
    }
}

impl fmt::Display for HwndId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl Serialize for HwndId {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_i64(self.as_i64())
    }
}

impl<'de> Deserialize<'de> for HwndId {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = i64::deserialize(deserializer)?;
        Ok(Self::from_i64(value))
    }
}

/// Action triggered against the currently active foreground window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ForegroundAction {
    ToggleTopmost,
    ToggleOpacityPreset,
    OpacityCoarseUp,
    OpacityCoarseDown,
    OpacityFineUp,
    OpacityFineDown,
    OpacityReset,
    SetOpacityAlpha(u8),
    ToggleClickThrough,
    TogglePip,
    TogglePipInteract,
    StartPipCrop,
    ToggleDark,
    TogglePaper,
    ToggleMonochrome,
    ToggleDimmer,
    ToggleAcrylic,
    ToggleSpotlight,
    ToggleDesktopSpotlight,
    TriggerSpotlightPulse,
    ToggleAnchor,
    ApplyRememberedState,
    TriggerWheelAdjust {
        target: WheelAdjustTarget,
        precision: WheelPrecision,
    },
}

/// Action triggered against a specific target window handle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WindowAction {
    ToggleTopmost,
    SetTopmost(bool),
    ToggleOpacityPreset,
    AdjustOpacityPercent(i16),
    ResetOpacity,
    SetOpacityAlpha(u8),
    ToggleClickThrough,
    SetClickThrough(bool),
    TogglePip,
    TogglePipInteract,
    StartPipCrop,
    ToggleDark,
    SetDark(bool),
    ToggleWindowFilter(WindowFilterToggleKind),
    SetWindowFilter(WindowFilterToggleKind, bool),
    SetWindowShaderEffects(WindowShaderEffects),
    ToggleSpotlight,
    SetSpotlight(bool),
    ToggleAnchor,
    ApplyRememberedState,
    Restore,
}

/// Configuration preference mutation originated from a native overlay control
/// (e.g. Hover Toolbar PiP, Filters, or Spotlight sub-panels) and propagated back to the host config store.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayConfigMutation {
    /// Updates `pip.hide_original_window`.
    SetPipHideOriginal(bool),
    /// Updates `spotlight.circle_radius_px` (`60..=320` px).
    SetSpotlightCircleRadius(u32),
    /// Updates `spotlight.band_height_px` (`50..=240` px).
    SetSpotlightBandHeight(u32),
    /// Updates `spotlight.dim_opacity_percent` (`20..=88`).
    SetSpotlightDimOpacity(u8),
    /// Updates `spotlight.default_scope`.
    SetSpotlightScope(SpotlightScope),
    /// Updates `spotlight.default_shape`.
    SetSpotlightShape(SpotlightShape),
    /// Updates `filters.paper_warmth` (`0..=100`).
    SetPaperWarmth(u8),
    /// Updates `filters.dimmer_level` (`5..=65`).
    SetDimmerLevel(u8),
    /// Updates `filters.acrylic_opacity_percent` (`35..=95`).
    SetAcrylicOpacity(u8),
    /// Updates `filters.acrylic_blur_radius` (`0..=48` px).
    SetAcrylicBlurRadius(u8),
}

/// Desktop-wide batch macro operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BatchMacroAction {
    ShrinkAll,
    MinimizeAllPip,
    ExitAllPip,
    UntopAll,
    ToggleAnchors,
    ToggleDesktopSpotlight,
    TriggerSpotlightPulse,
    ToggleAutoDimInactive,
}

/// Live runtime counters reported by the Win32 resident kernel thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct KernelStats {
    pub managed_window_count: usize,
    pub topmost_window_count: usize,
    pub opaque_modified_count: usize,
    pub click_through_count: usize,
    pub pip_window_count: usize,
    pub anchor_count: usize,
    pub filter_overlay_count: usize,
    #[serde(default)]
    pub spotlight_active: bool,
    #[serde(default)]
    pub spotlight_count: usize,
}

/// Hardware graphics adapter diagnostics for D3D11 / WGC filter overlays.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct GpuAdapterInfo {
    pub name: String,
    pub vendor_id: u32,
    pub device_id: u32,
    pub dedicated_video_memory_mb: u64,
    pub wgc_supported: bool,
    pub d3d11_supported: bool,
}

/// Live managed enhancement state snapshot for a running window, enabling one-click rule capture.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ManagedWindowProfileSnapshot {
    pub topmost: bool,
    pub opacity_percent: Option<u8>,
    pub click_through: bool,
    pub shader_effects: WindowShaderEffects,
    pub acrylic_mode: bool,
    pub spotlight_enabled: bool,
    pub pip_crop_norm: Option<NormalizedCropRect>,
}

/// Descriptor for a running top-level desktop window shown in the Settings app picker.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct RunningAppInfo {
    pub hwnd: HwndId,
    pub pid: u32,
    pub exe_name: String,
    pub class_name: String,
    pub title: String,
    pub icon_data_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_profile_snapshot: Option<ManagedWindowProfileSnapshot>,
}

/// Aggregated runtime status returned to the Settings UI by `get_runtime_status`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct RuntimeStatus {
    pub is_elevated: bool,
    pub is_portable: bool,
    pub managed_window_count: usize,
    pub topmost_window_count: usize,
    pub pip_window_count: usize,
    pub anchor_count: usize,
    pub filter_overlay_count: usize,
    pub hotkey_statuses: BTreeMap<HotkeyAction, HotkeyBindState>,
    pub gpu: Option<GpuAdapterInfo>,
}

/// Combined response payload returned after patching or importing configuration.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PatchConfigResult {
    pub config: AppConfig,
    pub hotkey_statuses: BTreeMap<HotkeyAction, HotkeyBindState>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

/// Likely external application or Windows feature occupying a conflicting global hotkey.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct HotkeyConflictCandidate {
    /// Human-readable application/feature name (Chinese).
    pub display_name: String,
    /// Human-readable application/feature name (English).
    pub display_name_en: String,
    /// Matched running executable name (e.g. `WeChat.exe`), or `None` for OS built-in shortcuts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exe_name: Option<String>,
    /// Short Chinese guidance on where to inspect or change the shortcut.
    pub guidance: String,
    /// Short English guidance on where to inspect or change the shortcut.
    pub guidance_en: String,
    /// `true` when this candidate is a Windows OS built-in reserved shortcut.
    pub is_system_reserved: bool,
}

/// Real-time OS availability probe result returned by `probe_hotkey_availability`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct HotkeyProbeResult {
    /// Canonical normalized shortcut string (empty when blank or invalid).
    pub canonical: String,
    /// `true` when the shortcut can be registered with Windows (or is currently held only by LumaPane itself).
    pub available: bool,
    /// Human-readable reason when `available` is `false`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Verified OS-free fallback suggestion when `available` is `false` (e.g. `Ctrl+Alt+Z`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggested_alternative: Option<String>,
    /// Live-matched running applications or OS built-in features likely holding this shortcut.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub likely_owners: Vec<HotkeyConflictCandidate>,
}

/// Result of user-initiated interactive hotkey owner detection (`capture_hotkey_conflict_owner`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct HotkeyOwnerCaptureResult {
    /// `true` when an external window popped up or took foreground focus during the capture window.
    pub detected: bool,
    /// Matched process executable name (e.g. `WeChat.exe`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exe_name: Option<String>,
    /// Captured window title (if non-empty).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_title: Option<String>,
    /// Captured Win32 window class name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub class_name: Option<String>,
    /// Captured process ID.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    /// Optional base64 PNG data URL of the captured window/app icon.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon_data_url: Option<String>,
    /// Activation signal observed (`"foreground"` or `"popup"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signal: Option<String>,
    /// Human-readable diagnostic note when `detected` is `false`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// Unified structured IPC error envelope returned from Rust commands to the Settings UI.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IpcError {
    pub code: String,
    pub message: String,
    pub trace_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<Value>,
}

impl IpcError {
    /// Creates a new IPC error envelope with an automatically generated trace ID.
    #[must_use]
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            trace_id: generate_trace_id(),
            details: None,
        }
    }

    /// Replaces the trace ID with a caller-provided correlation identifier.
    #[must_use]
    pub fn with_trace_id(mut self, trace_id: impl Into<String>) -> Self {
        self.trace_id = trace_id.into();
        self
    }

    /// Attaches structured diagnostic metadata to the error envelope.
    #[must_use]
    pub fn with_details(mut self, details: Value) -> Self {
        self.details = Some(details);
        self
    }
}

impl fmt::Display for IpcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{}] {} (traceId={})", self.code, self.message, self.trace_id)
    }
}

impl std::error::Error for IpcError {}

impl From<CoreError> for IpcError {
    fn from(err: CoreError) -> Self {
        match err {
            CoreError::Validation { field, message } => {
                Self::new("VALIDATION_ERROR", message).with_details(json!({ "field": field }))
            }
            CoreError::Io(io_err) => {
                Self::new("IO_ERROR", format!("配置文件读写失败：{io_err}"))
            }
            CoreError::Json(json_err) => {
                Self::new("JSON_ERROR", format!("JSON 配置解析或序列化失败：{json_err}"))
            }
        }
    }
}

/// Commands dispatched from the Tauri host thread to the dedicated Win32 kernel message loop.
#[derive(Debug, Clone)]
pub enum KernelCommand {
    /// Replaces the thread-local immutable configuration snapshot and refreshes overlays.
    UpdateConfig(Arc<AppConfig>),
    /// Executes an action on the currently focused eligible foreground window.
    ActOnForeground(ForegroundAction),
    /// Executes an action on an explicitly identified target window.
    ActOnWindow {
        hwnd: HwndId,
        action: WindowAction,
    },
    /// Runs one of the five desktop-wide batch macros.
    RunBatchMacro(BatchMacroAction),
    /// Convenience command to clear topmost state on all managed windows.
    UntopAllWindows,
    /// Restores every managed external window to its recorded baseline state.
    RestoreAllWindows(Option<SyncSender<usize>>),
    /// Queries live managed window and overlay counts from the kernel thread.
    QueryRuntimeStats(SyncSender<KernelStats>),
    /// Queries active per-HWND managed state snapshots (including filters & PiP crop rects).
    QueryManagedProfiles(SyncSender<HashMap<HwndId, ManagedWindowProfileSnapshot>>),
    /// Suspends or resumes modifier-only wheel-adjust Raw Input detection (e.g. while recording hotkeys).
    SetModifierWheelSuspended(bool),
    /// Gracefully restores all windows, tears down hooks/overlays, and exits the message loop.
    Shutdown(SyncSender<()>),
}

fn generate_trace_id() -> String {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let seq = TRACE_COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("lp-{millis:x}-{seq:04x}")
}
