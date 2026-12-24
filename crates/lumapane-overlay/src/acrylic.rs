//! Dual-layer True Acrylic backdrop manager (`LumaPane.AcrylicBackdrop`).
//!
//! Coordinates host-window uniform translucency strictly through
//! [`lumapane_win32::WindowStateRegistry::set_acrylic_mode`] while positioning an owned,
//! click-through `LumaPane.AcrylicBackdrop` layered window immediately behind the target
//! window (`Target -> AcrylicBackdrop -> TopmostBorder`).

use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::size_of;
use std::ptr;

use lumapane_core::{
    AcrylicTone, AppConfig, HwndId, RectI32, ACRYLIC_OPACITY_MAX_PERCENT,
    ACRYLIC_OPACITY_MIN_PERCENT,
};
use lumapane_win32::{
    get_dpi_for_hwnd, get_extended_frame_bounds, hwnd_from_id, is_valid_window,
    is_window_cloaked, is_window_minimized, is_window_visible, is_windows_11_or_newer,
    query_window_corner_kind, Win32Error, Win32Result, WindowCornerKind, WindowStateRegistry,
};
use tracing::{debug, info, trace, warn};
use windows::Win32::Foundation::{BOOL, HWND};
use windows::Win32::Graphics::Direct2D::Common::{D2D1_COLOR_F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DCRenderTarget, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::Dwm::{
    DwmEnableBlurBehindWindow, DwmSetWindowAttribute, DWMSBT_TRANSIENTWINDOW,
    DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND, DWMWCP_ROUND,
    DWMWCP_ROUNDSMALL, DWM_BB_ENABLE, DWM_BLURBEHIND, DWM_SYSTEMBACKDROP_TYPE,
    DWM_WINDOW_CORNER_PREFERENCE,
};
use windows::Win32::Graphics::Gdi::HRGN;
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowLongPtrW, SetWindowPos, GWL_EXSTYLE, HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, WS_EX_TOPMOST,
};

use crate::d2d::{d2d_color_rgba, D2dContext, PixelSize};
use crate::layered_hwnd::{LayeredSurfaceWindow, LayeredWindowOptions};

const MODULE_NAME: &str = "overlay::acrylic";

const ACRYLIC_WINDOW_OPTIONS: LayeredWindowOptions = LayeredWindowOptions {
    class_suffix: "AcrylicBackdrop",
    click_through: true,
    topmost: true,
    exclude_from_capture: false,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct AcrylicRenderCacheKey {
    size: PixelSize,
    tone: AcrylicTone,
    corner_radius_bits: u32,
}

struct AcrylicEntry {
    window: LayeredSurfaceWindow,
    last_render_key: Option<AcrylicRenderCacheKey>,
    applied_corner_kind: Option<WindowCornerKind>,
    applied_dwm_backdrop: bool,
    redraw_count: u64,
}

/// Manages per-window `LumaPane.AcrylicBackdrop` DWM blur-behind surfaces positioned
/// immediately behind each acrylic-enabled target window.
#[derive(Default)]
pub struct AcrylicBackdropManager {
    entries: HashMap<HwndId, AcrylicEntry>,
    acrylic_opacity_override: Option<u8>,
}

impl AcrylicBackdropManager {
    /// Creates an empty [`AcrylicBackdropManager`] with no allocated Win32 surfaces.
    #[must_use]
    pub fn new() -> Self {
        Self {
            entries: HashMap::new(),
            acrylic_opacity_override: None,
        }
    }

    /// Enables or disables dual-layer True Acrylic on `target_hwnd`.
    ///
    /// Host window opacity is coordinated solely through [`WindowStateRegistry::set_acrylic_mode`]
    /// so `ARCH001` WAL recovery invariants remain intact.
    pub fn set_acrylic(
        &mut self,
        d2d: &mut D2dContext,
        target_hwnd: HwndId,
        enabled: bool,
        config: &AppConfig,
        registry: &mut WindowStateRegistry,
    ) -> Win32Result<bool> {
        if !is_valid_window(target_hwnd) {
            self.remove_window(target_hwnd, registry);
            return Err(Win32Error::InvalidWindow(target_hwnd));
        }

        if !enabled {
            let had_entry = self.entries.remove(&target_hwnd).is_some();
            let res = registry.set_acrylic_mode(
                target_hwnd,
                false,
                self.effective_opacity_percent(config),
            )?;
            if had_entry {
                info!(
                    module = MODULE_NAME,
                    action = "disable_acrylic_backdrop",
                    target_hwnd = target_hwnd.as_i64(),
                    "Disabled dual-layer True Acrylic backdrop"
                );
            }
            return Ok(res);
        }

        let eff_opacity = self.effective_opacity_percent(config);
        registry.set_acrylic_mode(target_hwnd, true, eff_opacity)?;

        if let Err(err) = self.sync_entry_surface(d2d, target_hwnd, config, registry) {
            self.entries.remove(&target_hwnd);
            let _ = registry.set_acrylic_mode(target_hwnd, false, eff_opacity);
            return Err(err);
        }

        info!(
            module = MODULE_NAME,
            action = "enable_acrylic_backdrop",
            target_hwnd = target_hwnd.as_i64(),
            tone = ?config.filters.acrylic_tone,
            opacity_percent = eff_opacity,
            "Enabled dual-layer True Acrylic backdrop"
        );
        Ok(true)
    }

    /// Synchronizes geometry, DWM backdrop attributes, tint surface, and behind-target Z-order
    /// for `target_hwnd` if Acrylic is currently active on it.
    pub fn sync_window(
        &mut self,
        d2d: &mut D2dContext,
        target_hwnd: HwndId,
        config: &AppConfig,
        registry: &WindowStateRegistry,
    ) -> Win32Result<()> {
        if !self.entries.contains_key(&target_hwnd) {
            return Ok(());
        }
        if !is_valid_window(target_hwnd) {
            self.entries.remove(&target_hwnd);
            return Ok(());
        }
        self.sync_entry_surface(d2d, target_hwnd, config, registry)
    }

    /// Ensures `LumaPane.AcrylicBackdrop` sits immediately behind `target_hwnd` in Win32 Z-order
    /// so `Target -> AcrylicBackdrop -> TopmostBorder` holds whenever both are visible.
    pub fn sync_z_order_behind_target(&self, target_hwnd: HwndId) {
        let Some(entry) = self.entries.get(&target_hwnd) else {
            return;
        };
        if !entry.window.is_visible() || !is_valid_window(target_hwnd) {
            return;
        }
        let backdrop_raw = hwnd_from_id(entry.window.hwnd_id());
        let target_raw = hwnd_from_id(target_hwnd);
        if align_topmost_band_with_target(backdrop_raw, target_raw).is_ok() {
            let _ = unsafe {
                SetWindowPos(
                    backdrop_raw,
                    target_raw,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                )
            };
        }
    }

    /// Clears any transient live opacity override and refreshes all active Acrylic backdrops
    /// after `AppConfig` updates.
    pub fn on_config_updated(
        &mut self,
        d2d: &mut D2dContext,
        config: &AppConfig,
        registry: &mut WindowStateRegistry,
    ) -> Win32Result<()> {
        self.acrylic_opacity_override = None;
        let targets: Vec<HwndId> = self.entries.keys().copied().collect();
        for target_hwnd in targets {
            if !is_valid_window(target_hwnd) || !registry.is_acrylic_mode(target_hwnd) {
                self.entries.remove(&target_hwnd);
                continue;
            }
            if let Err(err) = self.sync_entry_surface(d2d, target_hwnd, config, registry) {
                warn!(
                    module = MODULE_NAME,
                    action = "acrylic_on_config_updated",
                    target_hwnd = target_hwnd.as_i64(),
                    error = %err,
                    "Failed to refresh Acrylic backdrop on config update"
                );
            }
        }
        Ok(())
    }

    /// Sets a live Acrylic host opacity override (`35..=95%`) during toolbar slider dragging and
    /// immediately updates active Acrylic target windows through [`WindowStateRegistry`].
    pub fn set_opacity_override(
        &mut self,
        opacity_percent: Option<u8>,
        registry: &mut WindowStateRegistry,
    ) -> Win32Result<()> {
        let clamped = opacity_percent
            .map(|p| p.clamp(ACRYLIC_OPACITY_MIN_PERCENT, ACRYLIC_OPACITY_MAX_PERCENT));
        self.acrylic_opacity_override = clamped;

        if let Some(pct) = clamped {
            let targets: Vec<HwndId> = self.entries.keys().copied().collect();
            for target_hwnd in targets {
                if is_valid_window(target_hwnd) {
                    let _ = registry.update_acrylic_opacity_if_applied(target_hwnd, pct);
                }
            }
        }
        Ok(())
    }

    /// Returns the active live Acrylic opacity override, if set.
    #[must_use]
    pub fn opacity_override(&self) -> Option<u8> {
        self.acrylic_opacity_override
    }

    /// Returns `true` when `target_hwnd` currently has an active Acrylic backdrop entry.
    #[must_use]
    pub fn is_active(&self, target_hwnd: HwndId) -> bool {
        self.entries.contains_key(&target_hwnd)
    }

    /// Returns the number of active Acrylic backdrop windows.
    #[must_use]
    pub fn active_count(&self) -> usize {
        self.entries.len()
    }

    /// Returns all target `HWND`s currently backed by an active Acrylic backdrop.
    #[must_use]
    pub fn active_target_hwnds(&self) -> Vec<HwndId> {
        self.entries.keys().copied().collect()
    }

    /// Returns the owned `LumaPane.AcrylicBackdrop` [`HwndId`] for `target_hwnd`, if created.
    #[must_use]
    pub fn backdrop_hwnd_for(&self, target_hwnd: HwndId) -> Option<HwndId> {
        self.entries
            .get(&target_hwnd)
            .map(|entry| entry.window.hwnd_id())
    }

    /// Returns the cumulative number of Direct2D redraws performed for `target_hwnd`'s backdrop.
    #[must_use]
    pub fn redraw_count_for(&self, target_hwnd: HwndId) -> Option<u64> {
        self.entries
            .get(&target_hwnd)
            .map(|entry| entry.redraw_count)
    }

    /// Removes any Acrylic backdrop for `target_hwnd` and restores host state if still valid.
    pub fn remove_window(&mut self, target_hwnd: HwndId, registry: &mut WindowStateRegistry) {
        let removed = self.entries.remove(&target_hwnd);
        if is_valid_window(target_hwnd) && registry.is_acrylic_mode(target_hwnd) {
            let _ = registry.set_acrylic_mode(target_hwnd, false, ACRYLIC_OPACITY_MAX_PERCENT);
        }
        if let Some(entry) = removed {
            debug!(
                module = MODULE_NAME,
                action = "remove_acrylic_backdrop",
                target_hwnd = target_hwnd.as_i64(),
                backdrop_hwnd = entry.window.hwnd_id().as_i64(),
                "Removed and destroyed Acrylic backdrop window"
            );
        }
    }

    /// Destroys all active Acrylic backdrop windows and restores live target host opacity.
    pub fn shutdown_all(&mut self, registry: &mut WindowStateRegistry) {
        let targets: Vec<HwndId> = self.entries.keys().copied().collect();
        for target_hwnd in targets {
            self.remove_window(target_hwnd, registry);
        }
        self.acrylic_opacity_override = None;
    }

    fn effective_opacity_percent(&self, config: &AppConfig) -> u8 {
        self.acrylic_opacity_override
            .unwrap_or(config.filters.acrylic_opacity_percent)
            .clamp(ACRYLIC_OPACITY_MIN_PERCENT, ACRYLIC_OPACITY_MAX_PERCENT)
    }

    fn sync_entry_surface(
        &mut self,
        d2d: &mut D2dContext,
        target_hwnd: HwndId,
        config: &AppConfig,
        registry: &WindowStateRegistry,
    ) -> Win32Result<()> {
        let pip_hidden = registry
            .entry(target_hwnd)
            .is_some_and(|e| e.pip_hidden_active);
        if pip_hidden
            || !is_window_visible(target_hwnd)
            || is_window_minimized(target_hwnd)
            || is_window_cloaked(target_hwnd)
        {
            if let Some(entry) = self.entries.get_mut(&target_hwnd) {
                let _ = entry.window.hide();
            }
            return Ok(());
        }

        let bounds = match get_extended_frame_bounds(target_hwnd) {
            Ok(rect) => rect,
            Err(Win32Error::InvalidWindow(_)) => {
                self.entries.remove(&target_hwnd);
                return Ok(());
            }
            Err(err) => return Err(err),
        };
        if bounds.width() <= 0 || bounds.height() <= 0 {
            if let Some(entry) = self.entries.get_mut(&target_hwnd) {
                let _ = entry.window.hide();
            }
            return Ok(());
        }

        let size = PixelSize {
            width: bounds.width() as u32,
            height: bounds.height() as u32,
        }
        .validate()?;

        let dpi = get_dpi_for_hwnd(target_hwnd);
        let corner_kind = query_window_corner_kind(target_hwnd, true);
        let corner_radius_px = corner_kind.radius_px(dpi).max(0.0);
        let tone = config.filters.acrylic_tone;
        let cache_key = AcrylicRenderCacheKey {
            size,
            tone,
            corner_radius_bits: canonical_f32_bits(corner_radius_px),
        };

        let needs_create = match self.entries.get(&target_hwnd) {
            Some(existing) => !is_valid_window(existing.window.hwnd_id()),
            None => true,
        };
        if needs_create {
            let _ = self.entries.remove(&target_hwnd);
            let window = LayeredSurfaceWindow::create(ACRYLIC_WINDOW_OPTIONS)?;
            debug!(
                module = MODULE_NAME,
                action = "create_acrylic_backdrop",
                target_hwnd = target_hwnd.as_i64(),
                backdrop_hwnd = window.hwnd_id().as_i64(),
                "Created LumaPane.AcrylicBackdrop layered surface"
            );
            self.entries.insert(
                target_hwnd,
                AcrylicEntry {
                    window,
                    last_render_key: None,
                    applied_corner_kind: None,
                    applied_dwm_backdrop: false,
                    redraw_count: 0,
                },
            );
        }

        let target_raw = hwnd_from_id(target_hwnd);
        let insert_after = Some(target_raw);

        if let Some(entry) = self.entries.get_mut(&target_hwnd) {
            let backdrop_raw = hwnd_from_id(entry.window.hwnd_id());
            if !entry.applied_dwm_backdrop {
                apply_dwm_acrylic_blur(backdrop_raw);
                entry.applied_dwm_backdrop = true;
            }
            if entry.applied_corner_kind != Some(corner_kind) {
                apply_dwm_corner_preference(backdrop_raw, corner_kind);
                entry.applied_corner_kind = Some(corner_kind);
            }

            align_topmost_band_with_target(backdrop_raw, target_raw)?;

            if entry.last_render_key == Some(cache_key) && entry.window.size_px() == Some(size) {
                entry.window.move_without_redraw(
                    bounds.left,
                    bounds.top,
                    insert_after,
                    true,
                )?;
            } else {
                entry.window.render_and_commit(
                    d2d,
                    bounds.left,
                    bounds.top,
                    size,
                    255,
                    insert_after,
                    true,
                    |rt, _dw, canvas_size| {
                        draw_acrylic_tint_surface(rt, canvas_size, tone, corner_radius_px)
                    },
                )?;
                entry.last_render_key = Some(cache_key);
                entry.redraw_count = entry.redraw_count.saturating_add(1);
                trace!(
                    module = MODULE_NAME,
                    action = "render_acrylic_backdrop",
                    target_hwnd = target_hwnd.as_i64(),
                    backdrop_hwnd = entry.window.hwnd_id().as_i64(),
                    width = size.width,
                    height = size.height,
                    ?tone,
                    redraw_count = entry.redraw_count,
                    "Rendered and committed LumaPane.AcrylicBackdrop tint surface"
                );
            }
        }

        Ok(())
    }
}

fn align_topmost_band_with_target(backdrop_hwnd: HWND, target_hwnd: HWND) -> Win32Result<()> {
    let target_ex = unsafe { GetWindowLongPtrW(target_hwnd, GWL_EXSTYLE) } as u32;
    let target_topmost = (target_ex & WS_EX_TOPMOST.0) != 0;

    let backdrop_ex = unsafe { GetWindowLongPtrW(backdrop_hwnd, GWL_EXSTYLE) } as u32;
    let backdrop_topmost = (backdrop_ex & WS_EX_TOPMOST.0) != 0;

    if target_topmost != backdrop_topmost {
        let band = if target_topmost {
            HWND_TOPMOST
        } else {
            HWND_NOTOPMOST
        };
        unsafe {
            SetWindowPos(
                backdrop_hwnd,
                band,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            )
        }
        .map_err(|source| Win32Error::WinApi {
            context: "SetWindowPos(AcrylicBackdrop::align_topmost_band)",
            source,
        })?;
    }
    Ok(())
}

fn apply_dwm_acrylic_blur(overlay_hwnd: HWND) {
    if overlay_hwnd.0.is_null() {
        return;
    }

    let mut applied_win11 = false;
    if is_windows_11_or_newer() {
        let backdrop: DWM_SYSTEMBACKDROP_TYPE = DWMSBT_TRANSIENTWINDOW;
        if unsafe {
            DwmSetWindowAttribute(
                overlay_hwnd,
                DWMWA_SYSTEMBACKDROP_TYPE,
                ptr::from_ref(&backdrop).cast::<c_void>(),
                size_of::<DWM_SYSTEMBACKDROP_TYPE>() as u32,
            )
        }
        .is_ok()
        {
            applied_win11 = true;
        }
    }

    if !applied_win11 {
        let blur = DWM_BLURBEHIND {
            dwFlags: DWM_BB_ENABLE,
            fEnable: BOOL(1),
            hRgnBlur: HRGN::default(),
            fTransitionOnMaximized: BOOL(0),
        };
        let _ = unsafe { DwmEnableBlurBehindWindow(overlay_hwnd, &blur) };
    }
}

fn apply_dwm_corner_preference(overlay_hwnd: HWND, corner_kind: WindowCornerKind) {
    if overlay_hwnd.0.is_null() || !is_windows_11_or_newer() {
        return;
    }
    let pref: DWM_WINDOW_CORNER_PREFERENCE = match corner_kind {
        WindowCornerKind::RoundDefault => DWMWCP_ROUND,
        WindowCornerKind::RoundSmall => DWMWCP_ROUNDSMALL,
        WindowCornerKind::Square => DWMWCP_DONOTROUND,
    };
    let _ = unsafe {
        DwmSetWindowAttribute(
            overlay_hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            ptr::from_ref(&pref).cast::<c_void>(),
            size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
        )
    };
}

fn acrylic_tone_colors(tone: AcrylicTone) -> (D2D1_COLOR_F, D2D1_COLOR_F) {
    match tone {
        AcrylicTone::FrostedLight => (
            d2d_color_rgba(0xF8, 0xFA, 0xFC, 0.26),
            d2d_color_rgba(0xFF, 0xFF, 0xFF, 0.30),
        ),
        AcrylicTone::AuroraBlue => (
            d2d_color_rgba(0xD8, 0xEC, 0xFF, 0.28),
            d2d_color_rgba(0x93, 0xC5, 0xFD, 0.32),
        ),
        AcrylicTone::FrostedDark => (
            d2d_color_rgba(0x16, 0x1B, 0x24, 0.42),
            d2d_color_rgba(0x47, 0x55, 0x69, 0.34),
        ),
        AcrylicTone::WarmAmber => (
            d2d_color_rgba(0xFA, 0xEB, 0xD2, 0.30),
            d2d_color_rgba(0xF5, 0x9E, 0x0B, 0.28),
        ),
    }
}

fn draw_acrylic_tint_surface(
    rt: &ID2D1DCRenderTarget,
    canvas_size: PixelSize,
    tone: AcrylicTone,
    corner_radius_px: f32,
) -> Win32Result<()> {
    let (fill_color, border_color) = acrylic_tone_colors(tone);
    let fill_brush =
        unsafe { rt.CreateSolidColorBrush(&fill_color, None) }.map_err(|source| {
            Win32Error::WinApi {
                context: "ID2D1DCRenderTarget::CreateSolidColorBrush(AcrylicFill)",
                source,
            }
        })?;
    let border_brush =
        unsafe { rt.CreateSolidColorBrush(&border_color, None) }.map_err(|source| {
            Win32Error::WinApi {
                context: "ID2D1DCRenderTarget::CreateSolidColorBrush(AcrylicBorder)",
                source,
            }
        })?;

    let w = canvas_size.width as f32;
    let h = canvas_size.height as f32;
    let rect = D2D_RECT_F {
        left: 0.5,
        top: 0.5,
        right: (w - 0.5).max(0.5),
        bottom: (h - 0.5).max(0.5),
    };

    unsafe {
        rt.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        if corner_radius_px > 0.5 {
            let rr = D2D1_ROUNDED_RECT {
                rect,
                radiusX: corner_radius_px,
                radiusY: corner_radius_px,
            };
            rt.FillRoundedRectangle(&rr, &fill_brush);
            rt.DrawRoundedRectangle(&rr, &border_brush, 1.0, None);
        } else {
            rt.FillRectangle(&rect, &fill_brush);
            rt.DrawRectangle(&rect, &border_brush, 1.0, None);
        }
    }

    Ok(())
}

fn canonical_f32_bits(value: f32) -> u32 {
    if value == 0.0 {
        0.0_f32.to_bits()
    } else {
        value.to_bits()
    }
}

#[allow(dead_code)]
fn _rect_non_empty(rect: RectI32) -> bool {
    rect.width() > 0 && rect.height() > 0
}
