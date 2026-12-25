
use lumapane_core::{
    HwndId, RectI32,
    WindowShaderEffects,
    OPACITY_MAX_PERCENT, OPACITY_MIN_PERCENT,
};
use serde::{Deserialize, Serialize};


use super::OriginalWindowStyle;

/// Minimum layered alpha (`8`, corresponding to `3%` opacity) so windows never become 0-alpha ghosts.
pub(super) const MIN_EFFECTIVE_ALPHA: u8 = 8;
pub(super) const FULL_OPAQUE_ALPHA: u8 = 255;
pub(super) const PIP_CORNER_VISIBLE_PX: i32 = 2;
pub(super) const UIPI_ACCESS_DENIED_HINT: &str =
    "目标窗口具有更高管理员权限（受 Windows UIPI 保护），请在设置中开启管理员模式后重试";


/// Live state tracked for an external window currently modified or decorated by LumaPane.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManagedWindowEntry {
    pub hwnd: HwndId,
    pub pid: u32,
    pub exe_name: String,
    pub original: OriginalWindowStyle,
    pub topmost_enabled: bool,
    pub topmost_paused_by_maximize: bool,
    pub opacity_enabled: bool,
    pub target_alpha: u8,
    pub current_alpha: u8,
    pub hover_restored: bool,
    pub click_through: bool,
    pub pip_hidden_active: bool,
    pub saved_rect: Option<RectI32>,
    pub taskbar_removed: bool,
    pub shader_effects: WindowShaderEffects,
    pub acrylic_mode: bool,
    pub acrylic_host_alpha_applied: bool,
    pub spotlight_enabled: bool,
    pub manual_anchor: bool,
}

impl ManagedWindowEntry {
    /// Returns `true` when no LumaPane window mutation or overlay feature remains active.
    #[must_use]
    pub fn is_at_baseline(&self) -> bool {
        !self.topmost_enabled
            && !self.topmost_paused_by_maximize
            && !self.opacity_enabled
            && !self.hover_restored
            && !self.click_through
            && !self.pip_hidden_active
            && self.saved_rect.is_none()
            && !self.taskbar_removed
            && !self.shader_effects.is_any_active()
            && !self.acrylic_mode
            && !self.acrylic_host_alpha_applied
            && !self.spotlight_enabled
            && !self.manual_anchor
    }

    /// Returns `true` when Always-on-Top is enabled and not currently paused due to maximization.
    #[must_use]
    pub fn is_effectively_topmost(&self) -> bool {
        self.topmost_enabled && !self.topmost_paused_by_maximize
    }
}

/// Converts an opacity percentage (`3%..=100%`) to a clamped Win32 byte alpha (`8..=255`).
#[must_use]
pub fn percent_to_alpha(percent: u8) -> u8 {
    let clamped = percent.clamp(OPACITY_MIN_PERCENT, OPACITY_MAX_PERCENT);
    ((u16::from(clamped) * 255 + 50) / 100)
        .clamp(u16::from(MIN_EFFECTIVE_ALPHA), u16::from(FULL_OPAQUE_ALPHA)) as u8
}

/// Converts a Win32 byte alpha (`0..=255`) to a rounded opacity percentage (`3%..=100%`).
#[must_use]
pub fn alpha_to_percent(alpha: u8) -> u8 {
    ((u16::from(alpha) * 100 + 127) / 255)
        .clamp(u16::from(OPACITY_MIN_PERCENT), u16::from(OPACITY_MAX_PERCENT)) as u8
}

