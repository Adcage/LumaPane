//! Focus Spotlight shared mask renderer (`SpotlightMaskRenderer`), per-monitor surface pool
//! (`SpotlightSurfacePool`), and window/desktop adapters (`WindowSpotlightAdapter`,
//! `DesktopSpotlightAdapter`, exposed via [`SpotlightManager`]).
//!
//! Zero `WH_MOUSE_LL` hooks: smooth 60fps cursor tracking runs strictly on-demand via
//! `OverlayController::on_high_freq_cursor_tick` only when an active `Circle`/`ReadingRuler`
//! spotlight or laser pulse animation is running.


use lumapane_core::{
    AppConfig, HwndId, SpotlightScope, SpotlightShape, SPOTLIGHT_BAND_HEIGHT_MAX_PX,
    SPOTLIGHT_BAND_HEIGHT_MIN_PX, SPOTLIGHT_CIRCLE_RADIUS_MAX_PX, SPOTLIGHT_CIRCLE_RADIUS_MIN_PX,
    SPOTLIGHT_DIM_OPACITY_MAX_PERCENT, SPOTLIGHT_DIM_OPACITY_MIN_PERCENT, SPOTLIGHT_FEATHER_MAX_PX,
    SPOTLIGHT_FEATHER_MIN_PX,
};
use lumapane_win32::{
    get_dpi_for_hwnd, get_extended_frame_bounds, is_valid_window, is_window_cloaked, is_window_minimized,
    is_window_visible, query_window_corner_kind, ToggleOrSet, Win32Result,
    WindowStateRegistry,
};
use tracing::info;

use crate::d2d::D2dContext;


mod adapters;
mod pool;
mod renderer;
mod spec;

pub use adapters::{DesktopSpotlightAdapter, WindowSpotlightAdapter};
pub use pool::{SpotlightSurfacePool, SurfaceZOrder};
pub use renderer::{render_spotlight_surface_for_test, SpotlightMaskRenderer};
pub use spec::{
    enumerate_active_monitors, ActiveMonitor, SpotlightRenderCacheKey, SpotlightRenderSpec,
    SPOTLIGHT_PULSE_DURATION_MS,
};

use spec::MODULE_NAME;

/// Unified Layer 2 Focus Spotlight manager coordinating [`SpotlightMaskRenderer`],
/// [`SpotlightSurfacePool`], [`WindowSpotlightAdapter`], and [`DesktopSpotlightAdapter`].
#[derive(Default)]
pub struct SpotlightManager {
    pool: SpotlightSurfacePool,
    window_adapter: WindowSpotlightAdapter,
    desktop_adapter: DesktopSpotlightAdapter,
    last_config_scope: SpotlightScope,
    scope_override: Option<SpotlightScope>,
    shape_override: Option<SpotlightShape>,
    radius_override: Option<u32>,
    dim_opacity_override: Option<u8>,
}

impl SpotlightManager {
    /// Creates an empty [`SpotlightManager`] with zero Win32 allocations.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Toggles or sets spotlight respecting `effective_scope(config)` for `ToggleOrSet::Toggle`,
    /// or applies explicit per-window state for `ToggleOrSet::Set`.
    #[allow(clippy::too_many_arguments)]
    pub fn handle_spotlight_command(
        &mut self,
        d2d: &mut D2dContext,
        target_hwnd: Option<HwndId>,
        mode: ToggleOrSet,
        config: &AppConfig,
        registry: &mut WindowStateRegistry,
        now_ms: u64,
        cursor: Option<(i32, i32)>,
        filter_overlay_fn: impl Fn(HwndId) -> Option<HwndId>,
        border_hwnd_fn: impl Fn(HwndId) -> Option<HwndId>,
    ) -> Win32Result<bool> {
        if let Some(c) = cursor {
            self.desktop_adapter.last_cursor_screen = Some(c);
        }

        if let ToggleOrSet::Set(enabled) = mode {
            if let Some(hwnd) = target_hwnd {
                return self.set_window_spotlight(
                    d2d,
                    hwnd,
                    ToggleOrSet::Set(enabled),
                    config,
                    registry,
                    now_ms,
                    cursor,
                    filter_overlay_fn,
                    border_hwnd_fn,
                );
            }
            if !enabled {
                self.desktop_adapter.set_active(false);
                self.sync_all(
                    d2d,
                    now_ms,
                    config,
                    registry,
                    filter_overlay_fn,
                    border_hwnd_fn,
                )?;
            }
            return Ok(false);
        }

        let target_window_on = target_hwnd.is_some_and(|h| {
            self.window_adapter.is_window_enabled(h) || registry.is_spotlight_enabled(h)
        });
        let desktop_on = self.desktop_adapter.is_active();
        let eff_scope = self.effective_scope(config);

        if target_window_on
            || desktop_on
            || (eff_scope == SpotlightScope::Desktop && !self.window_adapter.is_empty())
        {
            self.desktop_adapter.set_active(false);
            if let Some(hwnd) = target_hwnd {
                if self.window_adapter.is_window_enabled(hwnd) || registry.is_spotlight_enabled(hwnd)
                {
                    let _ = self.window_adapter.set_window_enabled(
                        hwnd,
                        ToggleOrSet::Set(false),
                        registry,
                    );
                }
                self.pool.remove_window(hwnd);
            }
            if desktop_on || eff_scope == SpotlightScope::Desktop {
                self.window_adapter.shutdown_all(registry);
                self.pool.clear_windows();
            }
            self.sync_all(
                d2d,
                now_ms,
                config,
                registry,
                filter_overlay_fn,
                border_hwnd_fn,
            )?;
            info!(
                module = MODULE_NAME,
                action = "handle_spotlight_command",
                scope = ?eff_scope,
                active = false,
                "Disabled Focus Spotlight cleanly across adapters"
            );
            return Ok(false);
        }

        let active = match eff_scope {
            SpotlightScope::Desktop => {
                self.window_adapter.shutdown_all(registry);
                self.pool.clear_windows();
                self.desktop_adapter.set_active(true);
                true
            }
            SpotlightScope::Window => {
                self.desktop_adapter.set_active(false);
                if let Some(hwnd) = target_hwnd.filter(|&h| is_valid_window(h)) {
                    self.window_adapter
                        .set_window_enabled(hwnd, ToggleOrSet::Set(true), registry)?
                } else {
                    false
                }
            }
        };

        self.sync_all(
            d2d,
            now_ms,
            config,
            registry,
            filter_overlay_fn,
            border_hwnd_fn,
        )?;
        info!(
            module = MODULE_NAME,
            action = "handle_spotlight_command",
            scope = ?eff_scope,
            active,
            "Activated Focus Spotlight using effective scope"
        );
        Ok(active)
    }

    /// Switches live Spotlight scope from the Hover Toolbar sub-panel, keeping Window and Desktop
    /// scopes mutually exclusive so switching back to `Window` clears full-desktop dimming.
    #[allow(clippy::too_many_arguments)]
    pub fn switch_scope_from_toolbar(
        &mut self,
        d2d: &mut D2dContext,
        scope: SpotlightScope,
        target_hwnd: Option<HwndId>,
        now_ms: u64,
        cursor: Option<(i32, i32)>,
        config: &AppConfig,
        registry: &mut WindowStateRegistry,
        filter_overlay_fn: impl Fn(HwndId) -> Option<HwndId>,
        border_hwnd_fn: impl Fn(HwndId) -> Option<HwndId>,
    ) -> Win32Result<()> {
        if let Some(c) = cursor {
            self.desktop_adapter.last_cursor_screen = Some(c);
        }
        self.scope_override = Some(scope);

        match scope {
            SpotlightScope::Desktop => {
                self.window_adapter.shutdown_all(registry);
                self.pool.clear_windows();
                self.desktop_adapter.set_active(true);
            }
            SpotlightScope::Window => {
                let was_active =
                    self.desktop_adapter.is_active() || !self.window_adapter.is_empty();
                self.desktop_adapter.set_active(false);
                if was_active {
                    if let Some(hwnd) = target_hwnd.filter(|&h| is_valid_window(h)) {
                        let _ = self.window_adapter.set_window_enabled(
                            hwnd,
                            ToggleOrSet::Set(true),
                            registry,
                        );
                    }
                }
            }
        }

        self.sync_all(
            d2d,
            now_ms,
            config,
            registry,
            filter_overlay_fn,
            border_hwnd_fn,
        )?;
        Ok(())
    }

    /// Toggles or sets per-window spotlight for `target_hwnd`.
    #[allow(clippy::too_many_arguments)]
    pub fn set_window_spotlight(
        &mut self,
        d2d: &mut D2dContext,
        target_hwnd: HwndId,
        mode: ToggleOrSet,
        config: &AppConfig,
        registry: &mut WindowStateRegistry,
        now_ms: u64,
        cursor: Option<(i32, i32)>,
        filter_overlay_fn: impl Fn(HwndId) -> Option<HwndId>,
        border_hwnd_fn: impl Fn(HwndId) -> Option<HwndId>,
    ) -> Win32Result<bool> {
        if let Some(c) = cursor {
            self.desktop_adapter.last_cursor_screen = Some(c);
        }
        let enabled = self
            .window_adapter
            .set_window_enabled(target_hwnd, mode, registry)?;

        if !enabled {
            self.pool.remove_window(target_hwnd);
        }

        self.sync_all(
            d2d,
            now_ms,
            config,
            registry,
            filter_overlay_fn,
            border_hwnd_fn,
        )?;

        info!(
            module = MODULE_NAME,
            action = "set_window_spotlight",
            target_hwnd = target_hwnd.as_i64(),
            enabled,
            "Updated per-window Focus Spotlight state"
        );
        Ok(enabled)
    }

    /// Toggles global desktop spotlight (`BatchMacroAction::ToggleDesktopSpotlight`).
    #[allow(clippy::too_many_arguments)]
    pub fn toggle_desktop_spotlight(
        &mut self,
        d2d: &mut D2dContext,
        now_ms: u64,
        cursor: Option<(i32, i32)>,
        config: &AppConfig,
        registry: &WindowStateRegistry,
        filter_overlay_fn: impl Fn(HwndId) -> Option<HwndId>,
        border_hwnd_fn: impl Fn(HwndId) -> Option<HwndId>,
    ) -> Win32Result<bool> {
        if let Some(c) = cursor {
            self.desktop_adapter.last_cursor_screen = Some(c);
        }
        let active = self.desktop_adapter.toggle_active();
        self.sync_all(
            d2d,
            now_ms,
            config,
            registry,
            filter_overlay_fn,
            border_hwnd_fn,
        )?;
        info!(
            module = MODULE_NAME,
            action = "toggle_desktop_spotlight",
            active,
            "Toggled global desktop Focus Spotlight"
        );
        Ok(active)
    }

    /// Triggers a `750ms` cyan laser-ring pulse animation (`BatchMacroAction::TriggerSpotlightPulse`).
    #[allow(clippy::too_many_arguments)]
    pub fn trigger_pulse(
        &mut self,
        d2d: &mut D2dContext,
        now_ms: u64,
        cursor: Option<(i32, i32)>,
        config: &AppConfig,
        registry: &WindowStateRegistry,
        filter_overlay_fn: impl Fn(HwndId) -> Option<HwndId>,
        border_hwnd_fn: impl Fn(HwndId) -> Option<HwndId>,
    ) -> Win32Result<()> {
        if let Some(c) = cursor {
            self.desktop_adapter.last_cursor_screen = Some(c);
        }
        self.desktop_adapter.trigger_pulse(now_ms);
        self.sync_all(
            d2d,
            now_ms,
            config,
            registry,
            filter_overlay_fn,
            border_hwnd_fn,
        )
    }

    /// Returns `true` ONLY when an active `Circle` / `ReadingRuler` spotlight or a `pulse`
    /// animation is running (ensuring 0.00% high-freq CPU usage when idle or static cutout).
    #[must_use]
    pub fn needs_high_freq_tick(&self, config: &AppConfig) -> bool {
        if self.desktop_adapter.pulse_started_ms.is_some() {
            return true;
        }
        let shape = self.effective_shape(config);
        if !matches!(shape, SpotlightShape::Circle | SpotlightShape::ReadingRuler) {
            return false;
        }
        let desktop_live = self.desktop_adapter.active && !self.desktop_adapter.fullscreen_paused;
        let window_live = !self.window_adapter.is_empty();
        desktop_live || window_live
    }

    /// Updates cursor coordinates and smoothly redraws active spotlight surfaces at 60fps.
    #[allow(clippy::too_many_arguments)]
    pub fn on_high_freq_cursor_tick(
        &mut self,
        d2d: &mut D2dContext,
        now_ms: u64,
        cursor: (i32, i32),
        config: &AppConfig,
        registry: &WindowStateRegistry,
        filter_overlay_fn: impl Fn(HwndId) -> Option<HwndId>,
        border_hwnd_fn: impl Fn(HwndId) -> Option<HwndId>,
    ) {
        if cursor.0 != i32::MIN && cursor.1 != i32::MIN {
            self.desktop_adapter.last_cursor_screen = Some(cursor);
        }
        let _ = self.sync_all(
            d2d,
            now_ms,
            config,
            registry,
            filter_overlay_fn,
            border_hwnd_fn,
        );
    }

    /// Handles foreground window transitions and fullscreen auto-suspension for `AutoDimInactive`
    /// and desktop `WindowCutout`.
    #[allow(clippy::too_many_arguments)]
    pub fn on_foreground_changed(
        &mut self,
        d2d: &mut D2dContext,
        fg_hwnd: Option<HwndId>,
        fullscreen_active: bool,
        now_ms: u64,
        config: &AppConfig,
        registry: &WindowStateRegistry,
        filter_overlay_fn: impl Fn(HwndId) -> Option<HwndId>,
        border_hwnd_fn: impl Fn(HwndId) -> Option<HwndId>,
    ) {
        self.desktop_adapter
            .on_foreground_changed(fg_hwnd, fullscreen_active);
        let _ = self.sync_all(
            d2d,
            now_ms,
            config,
            registry,
            filter_overlay_fn,
            border_hwnd_fn,
        );
    }

    /// Handles movement/resizing of `hwnd` for window spotlight or cutout overlays.
    #[allow(clippy::too_many_arguments)]
    pub fn on_window_location_or_visibility_changed(
        &mut self,
        d2d: &mut D2dContext,
        hwnd: HwndId,
        now_ms: u64,
        config: &AppConfig,
        registry: &WindowStateRegistry,
        filter_overlay_fn: impl Fn(HwndId) -> Option<HwndId>,
        border_hwnd_fn: impl Fn(HwndId) -> Option<HwndId>,
    ) {
        let relevant = self.window_adapter.is_window_enabled(hwnd)
            || self.desktop_adapter.fg_hwnd == Some(hwnd);
        if relevant {
            let _ = self.sync_all(
                d2d,
                now_ms,
                config,
                registry,
                filter_overlay_fn,
                border_hwnd_fn,
            );
        }
    }

    /// Cleans up spotlight tracking when `hwnd` is destroyed.
    #[allow(clippy::too_many_arguments)]
    pub fn on_window_destroyed(
        &mut self,
        d2d: &mut D2dContext,
        hwnd: HwndId,
        now_ms: u64,
        config: &AppConfig,
        registry: &mut WindowStateRegistry,
        filter_overlay_fn: impl Fn(HwndId) -> Option<HwndId>,
        border_hwnd_fn: impl Fn(HwndId) -> Option<HwndId>,
    ) {
        self.window_adapter.remove_window(hwnd, registry);
        self.pool.remove_window(hwnd);
        if self.desktop_adapter.fg_hwnd == Some(hwnd) {
            self.desktop_adapter.fg_hwnd = None;
        }
        let _ = self.sync_all(
            d2d,
            now_ms,
            config,
            registry,
            filter_overlay_fn,
            border_hwnd_fn,
        );
    }

    /// Clears transient live toolbar overrides and re-synchronizes spotlight surfaces on config update.
    pub fn on_config_updated(
        &mut self,
        d2d: &mut D2dContext,
        now_ms: u64,
        config: &AppConfig,
        registry: &mut WindowStateRegistry,
        filter_overlay_fn: impl Fn(HwndId) -> Option<HwndId>,
        border_hwnd_fn: impl Fn(HwndId) -> Option<HwndId>,
    ) {
        self.scope_override = None;
        self.shape_override = None;
        self.radius_override = None;
        self.dim_opacity_override = None;

        let new_scope = config.spotlight.default_scope;
        if new_scope != self.last_config_scope {
            self.last_config_scope = new_scope;
            match new_scope {
                SpotlightScope::Window => {
                    if self.desktop_adapter.is_active() {
                        self.desktop_adapter.set_active(false);
                    }
                }
                SpotlightScope::Desktop => {
                    if !self.window_adapter.is_empty() {
                        self.window_adapter.shutdown_all(registry);
                        self.pool.clear_windows();
                        self.desktop_adapter.set_active(true);
                    }
                }
            }
        }

        let _ = self.sync_all(
            d2d,
            now_ms,
            config,
            registry,
            filter_overlay_fn,
            border_hwnd_fn,
        );
    }

    /// Sets live scope override before host config roundtrip finishes.
    pub fn set_scope_override(&mut self, scope: Option<SpotlightScope>) {
        self.scope_override = scope;
    }

    /// Sets live shape override before host config roundtrip finishes.
    pub fn set_shape_override(&mut self, shape: Option<SpotlightShape>) {
        self.shape_override = shape;
    }

    /// Sets live circle radius override (`60..=320` px) during slider dragging.
    pub fn set_radius_override(&mut self, radius_px: Option<u32>) {
        self.radius_override = radius_px.map(|r| {
            r.clamp(
                SPOTLIGHT_CIRCLE_RADIUS_MIN_PX,
                SPOTLIGHT_CIRCLE_RADIUS_MAX_PX,
            )
        });
    }

    /// Sets live dim opacity override (`20..=88%`) during slider dragging.
    pub fn set_dim_opacity_override(&mut self, dim_percent: Option<u8>) {
        self.dim_opacity_override = dim_percent.map(|d| {
            d.clamp(
                SPOTLIGHT_DIM_OPACITY_MIN_PERCENT,
                SPOTLIGHT_DIM_OPACITY_MAX_PERCENT,
            )
        });
    }

    /// Returns active scope override, if set.
    #[must_use]
    pub fn scope_override(&self) -> Option<SpotlightScope> {
        self.scope_override
    }

    /// Returns active shape override, if set.
    #[must_use]
    pub fn shape_override(&self) -> Option<SpotlightShape> {
        self.shape_override
    }

    /// Returns active circle radius override, if set.
    #[must_use]
    pub fn radius_override(&self) -> Option<u32> {
        self.radius_override
    }

    /// Returns active dim opacity override, if set.
    #[must_use]
    pub fn dim_opacity_override(&self) -> Option<u8> {
        self.dim_opacity_override
    }

    /// Returns `true` when `target_hwnd` has per-window spotlight enabled.
    #[must_use]
    pub fn is_window_enabled(&self, target_hwnd: HwndId) -> bool {
        self.window_adapter.is_window_enabled(target_hwnd)
    }

    /// Returns all currently spotlight-bound window handles.
    #[must_use]
    pub fn active_window_hwnds(&self) -> Vec<HwndId> {
        self.window_adapter.active_windows()
    }

    /// Returns `true` when global desktop spotlight is toggled on.
    #[must_use]
    pub fn is_desktop_active(&self) -> bool {
        self.desktop_adapter.is_active()
    }

    /// Returns `true` when any spotlight surface (window, desktop, auto-dim, or pulse) is active.
    #[must_use]
    pub fn is_any_active(&self) -> bool {
        self.desktop_adapter.is_active()
            || !self.window_adapter.is_empty()
            || self.pool.active_visible_count() > 0
    }

    /// Returns the number of visible `LumaPane.Spotlight` windows currently on screen.
    #[must_use]
    pub fn active_surface_count(&self) -> usize {
        self.pool.active_visible_count()
    }

    /// Borrows the underlying [`SpotlightSurfacePool`].
    #[must_use]
    pub fn pool(&self) -> &SpotlightSurfacePool {
        &self.pool
    }

    /// Tears down all spotlight surfaces and resets registry flags.
    pub fn shutdown_all(&mut self, registry: &mut WindowStateRegistry) {
        self.window_adapter.shutdown_all(registry);
        self.desktop_adapter.active = false;
        self.desktop_adapter.pulse_started_ms = None;
        self.pool.shutdown_all();
        self.scope_override = None;
        self.shape_override = None;
        self.radius_override = None;
        self.dim_opacity_override = None;
    }

    /// Returns effective [`SpotlightScope`] (live toolbar override first, otherwise config default).
    #[must_use]
    pub fn effective_scope(&self, config: &AppConfig) -> SpotlightScope {
        self.scope_override
            .unwrap_or(config.spotlight.default_scope)
    }

    #[must_use]
    fn effective_shape(&self, config: &AppConfig) -> SpotlightShape {
        self.shape_override
            .unwrap_or(config.spotlight.default_shape)
    }

    #[must_use]
    fn effective_circle_radius_px(&self, config: &AppConfig) -> f32 {
        self.radius_override
            .unwrap_or(config.spotlight.circle_radius_px)
            .clamp(
                SPOTLIGHT_CIRCLE_RADIUS_MIN_PX,
                SPOTLIGHT_CIRCLE_RADIUS_MAX_PX,
            ) as f32
    }

    #[must_use]
    fn effective_dim_opacity(&self, config: &AppConfig) -> f32 {
        let pct = self
            .dim_opacity_override
            .unwrap_or(config.spotlight.dim_opacity_percent)
            .clamp(
                SPOTLIGHT_DIM_OPACITY_MIN_PERCENT,
                SPOTLIGHT_DIM_OPACITY_MAX_PERCENT,
            );
        f32::from(pct) / 100.0
    }

    fn sync_all(
        &mut self,
        d2d: &mut D2dContext,
        now_ms: u64,
        config: &AppConfig,
        registry: &WindowStateRegistry,
        filter_overlay_fn: impl Fn(HwndId) -> Option<HwndId>,
        border_hwnd_fn: impl Fn(HwndId) -> Option<HwndId>,
    ) -> Win32Result<()> {
        let pulse_progress = self.desktop_adapter.resolve_pulse_progress(now_ms);
        let eff_shape = self.effective_shape(config);
        let eff_radius = self.effective_circle_radius_px(config);
        let eff_dim = self.effective_dim_opacity(config);
        let feather = config
            .spotlight
            .feather_px
            .clamp(SPOTLIGHT_FEATHER_MIN_PX, SPOTLIGHT_FEATHER_MAX_PX) as f32;
        let band_h = config
            .spotlight
            .band_height_px
            .clamp(SPOTLIGHT_BAND_HEIGHT_MIN_PX, SPOTLIGHT_BAND_HEIGHT_MAX_PX)
            as f32;
        let laser_ring = config.spotlight.laser_ring_enabled;
        let cursor_screen = self.desktop_adapter.last_cursor_screen;

        let mut monitor_cutout_owner: Option<HwndId> = None;
        let mut monitor_mode_shape: Option<SpotlightShape> = None;
        let mut monitor_dim = eff_dim;

        // 1. Per-window bindings (`WindowSpotlightAdapter`).
        let bound_list: Vec<HwndId> = self.window_adapter.active_windows();
        for target_hwnd in bound_list {
            if !is_valid_window(target_hwnd) {
                self.pool.remove_window(target_hwnd);
                continue;
            }
            let pip_hidden = registry
                .entry(target_hwnd)
                .is_some_and(|e| e.pip_hidden_active);
            if pip_hidden
                || !is_window_visible(target_hwnd)
                || is_window_minimized(target_hwnd)
                || is_window_cloaked(target_hwnd)
            {
                self.pool.hide_window(target_hwnd);
                continue;
            }

            match eff_shape {
                SpotlightShape::Circle | SpotlightShape::ReadingRuler => {
                    let bounds = match get_extended_frame_bounds(target_hwnd) {
                        Ok(rc) if rc.width() > 0 && rc.height() > 0 => rc,
                        _ => {
                            self.pool.hide_window(target_hwnd);
                            continue;
                        }
                    };
                    let above_hwnd = filter_overlay_fn(target_hwnd).unwrap_or(target_hwnd);
                    let spec = SpotlightRenderSpec {
                        surface_rect: bounds,
                        shape: eff_shape,
                        dim_opacity: eff_dim,
                        cursor_screen,
                        circle_radius_px: eff_radius,
                        feather_px: feather,
                        band_height_px: band_h,
                        laser_ring_enabled: laser_ring,
                        pulse_progress,
                        cutout_rect_screen: None,
                        cutout_corner_radius_px: 0.0,
                    };
                    self.pool.sync_window_surface(
                        d2d,
                        target_hwnd,
                        &spec,
                        SurfaceZOrder::AboveTarget(above_hwnd),
                    )?;
                }
                SpotlightShape::WindowCutout | SpotlightShape::AutoDimInactive => {
                    self.pool.hide_window(target_hwnd);
                    monitor_cutout_owner = Some(target_hwnd);
                    monitor_mode_shape = Some(SpotlightShape::WindowCutout);
                }
            }
        }

        // 2. Desktop / AutoDimInactive / Transient Pulse (`DesktopSpotlightAdapter`).
        let auto_dim_active =
            config.spotlight.auto_dim_inactive_enabled && !self.desktop_adapter.fullscreen_paused;
        let desktop_active =
            self.desktop_adapter.active && !self.desktop_adapter.fullscreen_paused;

        if desktop_active {
            match eff_shape {
                SpotlightShape::Circle | SpotlightShape::ReadingRuler => {
                    monitor_mode_shape = Some(eff_shape);
                }
                SpotlightShape::WindowCutout | SpotlightShape::AutoDimInactive => {
                    monitor_mode_shape = Some(eff_shape);
                    if monitor_cutout_owner.is_none() {
                        monitor_cutout_owner = self.desktop_adapter.fg_hwnd;
                    }
                }
            }
        } else if auto_dim_active && monitor_mode_shape.is_none() {
            monitor_mode_shape = Some(SpotlightShape::AutoDimInactive);
            monitor_cutout_owner = self.desktop_adapter.fg_hwnd;
        } else if pulse_progress.is_some() && monitor_mode_shape.is_none() {
            monitor_mode_shape = Some(SpotlightShape::Circle);
            monitor_dim = 0.0;
        }

        let Some(active_monitor_shape) = monitor_mode_shape else {
            self.pool.clear_monitors();
            return Ok(());
        };

        let (cutout_rect_screen, cutout_corner_radius_px, z_order) = match active_monitor_shape {
            SpotlightShape::WindowCutout | SpotlightShape::AutoDimInactive => {
                let Some(owner) = monitor_cutout_owner.filter(|&h| {
                    is_valid_window(h)
                        && is_window_visible(h)
                        && !is_window_minimized(h)
                        && !is_window_cloaked(h)
                }) else {
                    self.pool.clear_monitors();
                    return Ok(());
                };
                let bounds = get_extended_frame_bounds(owner).ok();
                let Some(bounds) = bounds.filter(|rc| rc.width() > 0 && rc.height() > 0) else {
                    self.pool.clear_monitors();
                    return Ok(());
                };
                let dpi = get_dpi_for_hwnd(owner);
                let corner_r = query_window_corner_kind(owner, true).radius_px(dpi);
                let behind_hwnd = border_hwnd_fn(owner).unwrap_or(owner);
                (Some(bounds), corner_r, SurfaceZOrder::BehindTarget(behind_hwnd))
            }
            SpotlightShape::Circle | SpotlightShape::ReadingRuler => {
                (None, 0.0, SurfaceZOrder::Topmost)
            }
        };

        let monitors = enumerate_active_monitors();
        let active_ids: Vec<isize> = monitors.iter().map(|m| m.id).collect();
        self.pool.retain_monitors(&active_ids);

        for mon in monitors {
            let spec = SpotlightRenderSpec {
                surface_rect: mon.monitor_rect,
                shape: active_monitor_shape,
                dim_opacity: monitor_dim,
                cursor_screen,
                circle_radius_px: eff_radius,
                feather_px: feather,
                band_height_px: band_h,
                laser_ring_enabled: laser_ring,
                pulse_progress,
                cutout_rect_screen,
                cutout_corner_radius_px,
            };
            self.pool
                .sync_monitor_surface(d2d, mon.id, &spec, z_order)?;
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests;
