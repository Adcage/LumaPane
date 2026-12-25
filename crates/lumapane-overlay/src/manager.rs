//! Unified [`OverlayManager`] implementing [`lumapane_win32::OverlayController`] on the dedicated
//! STA Win32 kernel message-pump thread.
//!
//! Orchestrates all native overlay subsystems without cross-thread serialization lag:
//! 1. [`D2dContext`] + [`BorderOverlayManager`]
//! 2. [`HoverToolbarOverlay`]
//! 3. [`AnchorOverlayManager`]
//! 4. [`PipManager`]
//! 5. [`CropSelectorOverlay`]
//! 6. [`PipInteractController`]
//! 7. `Option<(D3d11Context, FilterOverlayManager)>` (lazy Layer 1A composite HLSL)
//! 8. [`AcrylicBackdropManager`] (Layer 1B dual-layer True Acrylic)
//! 9. [`SpotlightManager`] (Layer 2 Focus Spotlight)
//! 10. [`AutoMoveEngine`]

use std::cell::RefCell;
use std::collections::HashMap;

use lumapane_core::{
    AppConfig, BatchMacroAction, CompiledAppRules, CoreError, GpuAdapterInfo, HwndId, KernelStats,
    ManagedWindowProfileSnapshot, OverlayConfigMutation, WheelAdjustTarget, WheelPrecision,
    WindowAction, WindowFilterToggleKind, WindowShaderEffects, ACRYLIC_BLUR_RADIUS_MAX_PX,
    ACRYLIC_BLUR_RADIUS_MIN_PX, ACRYLIC_OPACITY_MAX_PERCENT, ACRYLIC_OPACITY_MIN_PERCENT,
    OPACITY_MAX_PERCENT, OPACITY_MIN_PERCENT, PAPER_WARMTH_MAX, PAPER_WARMTH_MIN,
    SPOTLIGHT_CIRCLE_RADIUS_MAX_PX, SPOTLIGHT_CIRCLE_RADIUS_MIN_PX,
    SPOTLIGHT_DIM_OPACITY_MAX_PERCENT, SPOTLIGHT_DIM_OPACITY_MIN_PERCENT,
};
use lumapane_win32::{
    alpha_to_percent, get_dpi_for_hwnd, get_monitor_bounds_for_hwnd, get_virtual_screen_bounds,
    get_window_process_info, id_from_hwnd, is_eligible_target_window_with_pid_policy,
    is_screenshot_capture_window, is_valid_window, is_window_fullscreen, is_window_minimized,
    is_window_visible, scale_dip_to_px, AutoMoveEngine, AutoMoveItemDescriptor, AutoMoveItemKey,
    HoverOpacityAnimator, OverlayController, PipOverlayAction, ToggleOrSet, WheelHoldKeySpec,
    Win32Result, WindowStateRegistry,
};
use tracing::{debug, warn};
use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

use crate::acrylic::AcrylicBackdropManager;
use crate::anchors::{AnchorCommand, AnchorOverlayManager};
use crate::border::BorderOverlayManager;
use crate::crop::CropSelectorOverlay;
use crate::d2d::D2dContext;
use crate::d3d_pipeline::{probe_primary_gpu_adapter_info, D3d11Context};
use crate::filter_overlay::FilterOverlayManager;
use crate::interact::PipInteractController;
use crate::pip::{PipCommand, PipManager};
use crate::spotlight::SpotlightManager;
use crate::toolbar::{HoverToolbarOverlay, OverlayFeatureFlags, ToolbarCommand};
use crate::wheel_adjust::WheelAdjustOverlay;

const MODULE_NAME: &str = "overlay::manager";
const PIP_AUTO_MOVE_MARGIN_DIP: f32 = 16.0;
const ANCHOR_AUTO_MOVE_MARGIN_DIP: f32 = 12.0;

/// Optional periodic callback hook invoked on 50ms UI ticks so automatic content-avoidance sliding
/// can inspect and reposition active PiP and desktop anchor windows smoothly.
pub type AutoMoveCallback =
    Box<dyn FnMut(u64, &AppConfig, &mut PipManager, &mut AnchorOverlayManager) + 'static>;

/// Unified single-threaded STA orchestrator implementing [`OverlayController`] across all Direct2D,
/// DWM Thumbnail, True Acrylic, Focus Spotlight, and Direct3D 11 / DirectComposition overlay subsystems.
pub struct OverlayManager {
    excluded_pid: Option<u32>,
    compiled_rules: CompiledAppRules,
    last_config: AppConfig,
    d2d: D2dContext,
    borders: BorderOverlayManager,
    toolbar: HoverToolbarOverlay,
    anchors: AnchorOverlayManager,
    pip: PipManager,
    crop: CropSelectorOverlay,
    interact: PipInteractController,
    d3d_filters: Option<(D3d11Context, FilterOverlayManager)>,
    d3d_init_attempted: bool,
    pending_paper_warmth_override: Option<u8>,
    acrylic: AcrylicBackdropManager,
    spotlight: SpotlightManager,
    wheel_adjust: WheelAdjustOverlay,
    pending_window_actions: Vec<(HwndId, WindowAction)>,
    pending_config_mutations: Vec<OverlayConfigMutation>,
    cached_gpu_info: RefCell<Option<GpuAdapterInfo>>,
    foreground_hwnd: Option<HwndId>,
    fullscreen_paused: bool,
    last_tick_ms: u64,
    auto_move: AutoMoveEngine,
    auto_move_callback: Option<AutoMoveCallback>,
}

impl OverlayManager {
    /// Initializes Direct2D/DirectWrite and all native non-activating overlay managers on the
    /// Win32 kernel STA thread.
    ///
    /// Direct3D 11 / DirectComposition and HLSL shader compilation are initialized lazily on first
    /// shader filter activation so cold-start idle resident memory stays minimal with zero GPU user-mode
    /// driver or `d3dcompiler_47.dll` allocations until needed.
    pub fn new(excluded_pid: Option<u32>, initial_config: &AppConfig) -> Win32Result<Self> {
        let compiled_rules = CompiledAppRules::compile(&initial_config.app_rules)
            .or_else(|_| CompiledAppRules::compile(&Default::default()))?;
        let d2d = D2dContext::new()?;

        debug!(
            module = MODULE_NAME,
            action = "init_overlay_manager",
            excluded_pid = ?excluded_pid,
            d3d_lazy = true,
            "Initialized unified STA OverlayManager with lazy D3D11 shader pipeline"
        );

        let mut toolbar = HoverToolbarOverlay::new();
        toolbar.set_rules_filter(excluded_pid, Some(compiled_rules.clone()));

        let mut crop = CropSelectorOverlay::new();
        crop.set_exclude_from_capture(!initial_config.general.allow_screen_capture);

        Ok(Self {
            excluded_pid,
            compiled_rules,
            last_config: initial_config.clone(),
            d2d,
            borders: BorderOverlayManager::new(),
            toolbar,
            anchors: AnchorOverlayManager::new(),
            pip: PipManager::new(),
            crop,
            interact: PipInteractController::new(),
            d3d_filters: None,
            d3d_init_attempted: false,
            pending_paper_warmth_override: None,
            acrylic: AcrylicBackdropManager::new(),
            spotlight: SpotlightManager::new(),
            wheel_adjust: WheelAdjustOverlay::new(),
            pending_window_actions: Vec::new(),
            pending_config_mutations: Vec::new(),
            cached_gpu_info: RefCell::new(None),
            foreground_hwnd: None,
            fullscreen_paused: false,
            last_tick_ms: 0,
            auto_move: AutoMoveEngine::new(),
            auto_move_callback: None,
        })
    }

    fn ensure_d3d_filters(&mut self) -> Option<(&D3d11Context, &mut FilterOverlayManager)> {
        if self.d3d_filters.is_none() && !self.d3d_init_attempted {
            self.d3d_init_attempted = true;
            match D3d11Context::new() {
                Ok(d3d_ctx) => {
                    *self.cached_gpu_info.borrow_mut() = Some(d3d_ctx.adapter_info().clone());
                    match FilterOverlayManager::new(&d3d_ctx) {
                        Ok(mut filter_mgr) => {
                            if let Some(pending_warmth) = self.pending_paper_warmth_override {
                                filter_mgr.set_paper_warmth_override(Some(pending_warmth));
                            }
                            debug!(
                                module = MODULE_NAME,
                                action = "lazy_init_d3d_filters_ok",
                                adapter = %d3d_ctx.adapter_info().name,
                                "Lazily initialized D3D11 context and composite HLSL filter shaders"
                            );
                            self.d3d_filters = Some((d3d_ctx, filter_mgr));
                        }
                        Err(err) => {
                            warn!(
                                module = MODULE_NAME,
                                action = "init_filter_overlay_manager_failed",
                                error = %err,
                                "Failed to compile D3D11 filter shaders; continuing without shader filters"
                            );
                        }
                    }
                }
                Err(err) => {
                    warn!(
                        module = MODULE_NAME,
                        action = "init_d3d11_context_failed",
                        error = %err,
                        "Failed to initialize D3D11 context; continuing without shader filters"
                    );
                }
            }
        }
        self.d3d_filters
            .as_mut()
            .map(|(ctx, mgr)| (&*ctx, mgr))
    }

    /// Registers a periodic hook executed during [`OverlayController::on_periodic_ui_tick`] to
    /// drive smooth content-avoidance sliding for PiP and floating anchor windows.
    pub fn set_auto_move_callback<F>(&mut self, callback: F)
    where
        F: FnMut(u64, &AppConfig, &mut PipManager, &mut AnchorOverlayManager) + 'static,
    {
        self.auto_move_callback = Some(Box::new(callback));
    }

    /// Removes any registered periodic auto-move callback.
    pub fn clear_auto_move_callback(&mut self) {
        self.auto_move_callback = None;
    }

    /// Borrows the embedded [`AutoMoveEngine`].
    #[must_use]
    pub fn auto_move(&self) -> &AutoMoveEngine {
        &self.auto_move
    }

    /// Mutably borrows the embedded [`AutoMoveEngine`].
    pub fn auto_move_mut(&mut self) -> &mut AutoMoveEngine {
        &mut self.auto_move
    }

    /// Borrows the shared [`D2dContext`].
    #[must_use]
    pub fn d2d(&self) -> &D2dContext {
        &self.d2d
    }

    /// Mutably borrows the shared [`D2dContext`].
    pub fn d2d_mut(&mut self) -> &mut D2dContext {
        &mut self.d2d
    }

    /// Borrows [`BorderOverlayManager`].
    #[must_use]
    pub fn borders(&self) -> &BorderOverlayManager {
        &self.borders
    }

    /// Mutably borrows [`BorderOverlayManager`].
    pub fn borders_mut(&mut self) -> &mut BorderOverlayManager {
        &mut self.borders
    }

    /// Borrows [`HoverToolbarOverlay`].
    #[must_use]
    pub fn toolbar(&self) -> &HoverToolbarOverlay {
        &self.toolbar
    }

    /// Mutably borrows [`HoverToolbarOverlay`].
    pub fn toolbar_mut(&mut self) -> &mut HoverToolbarOverlay {
        &mut self.toolbar
    }

    /// Borrows [`AnchorOverlayManager`].
    #[must_use]
    pub fn anchors(&self) -> &AnchorOverlayManager {
        &self.anchors
    }

    /// Mutably borrows [`AnchorOverlayManager`].
    pub fn anchors_mut(&mut self) -> &mut AnchorOverlayManager {
        &mut self.anchors
    }

    /// Borrows [`PipManager`].
    #[must_use]
    pub fn pip(&self) -> &PipManager {
        &self.pip
    }

    /// Mutably borrows [`PipManager`].
    pub fn pip_mut(&mut self) -> &mut PipManager {
        &mut self.pip
    }

    /// Borrows [`CropSelectorOverlay`].
    #[must_use]
    pub fn crop(&self) -> &CropSelectorOverlay {
        &self.crop
    }

    /// Mutably borrows [`CropSelectorOverlay`].
    pub fn crop_mut(&mut self) -> &mut CropSelectorOverlay {
        &mut self.crop
    }

    /// Borrows [`PipInteractController`].
    #[must_use]
    pub fn interact(&self) -> &PipInteractController {
        &self.interact
    }

    /// Mutably borrows [`PipInteractController`].
    pub fn interact_mut(&mut self) -> &mut PipInteractController {
        &mut self.interact
    }

    /// Borrows the initialized [`D3d11Context`], if available.
    #[must_use]
    pub fn d3d_context(&self) -> Option<&D3d11Context> {
        self.d3d_filters.as_ref().map(|(ctx, _)| ctx)
    }

    /// Borrows [`FilterOverlayManager`], if D3D11 initialization succeeded.
    #[must_use]
    pub fn filters(&self) -> Option<&FilterOverlayManager> {
        self.d3d_filters.as_ref().map(|(_, mgr)| mgr)
    }

    /// Mutably borrows [`FilterOverlayManager`], if D3D11 initialization succeeded.
    pub fn filters_mut(&mut self) -> Option<&mut FilterOverlayManager> {
        self.d3d_filters.as_mut().map(|(_, mgr)| mgr)
    }

    /// Borrows [`AcrylicBackdropManager`].
    #[must_use]
    pub fn acrylic(&self) -> &AcrylicBackdropManager {
        &self.acrylic
    }

    /// Mutably borrows [`AcrylicBackdropManager`].
    pub fn acrylic_mut(&mut self) -> &mut AcrylicBackdropManager {
        &mut self.acrylic
    }

    /// Borrows [`SpotlightManager`].
    #[must_use]
    pub fn spotlight(&self) -> &SpotlightManager {
        &self.spotlight
    }

    /// Mutably borrows [`SpotlightManager`].
    pub fn spotlight_mut(&mut self) -> &mut SpotlightManager {
        &mut self.spotlight
    }

    fn compute_overlay_flags_for(&self, hwnd: HwndId) -> OverlayFeatureFlags {
        compute_feature_flags_from_parts(
            &self.pip,
            &self.d3d_filters,
            &self.acrylic,
            &self.spotlight,
            &self.anchors,
            self.pending_paper_warmth_override,
            hwnd,
        )
    }

    fn active_shader_effects_for(
        &self,
        hwnd: HwndId,
        registry: &WindowStateRegistry,
    ) -> WindowShaderEffects {
        let from_filters = self
            .d3d_filters
            .as_ref()
            .map_or_else(WindowShaderEffects::default, |(_, f)| {
                f.active_effects_for(hwnd)
            });
        if from_filters.is_any_active() {
            from_filters
        } else {
            registry.shader_effects(hwnd)
        }
    }

    fn resolve_effective_foreground(&mut self, config: &AppConfig) -> (Option<HwndId>, bool) {
        let raw_fg = unsafe { GetForegroundWindow() };
        if !raw_fg.0.is_null() {
            let live_fg = id_from_hwnd(raw_fg);
            if config.general.allow_screen_capture && is_screenshot_capture_window(live_fg) {
                if let Some(cached) = self.foreground_hwnd {
                    if !is_valid_window(cached)
                        || !is_window_visible(cached)
                        || is_window_minimized(cached)
                    {
                        self.foreground_hwnd = None;
                    }
                }
                return (self.foreground_hwnd, self.fullscreen_paused);
            }
            let fullscreen = config.general.pause_in_fullscreen && is_window_fullscreen(live_fg);
            if is_eligible_target_window_with_pid_policy(live_fg, self.excluded_pid)
                && self.is_allowed_by_app_rules(live_fg)
            {
                self.foreground_hwnd = Some(live_fg);
                self.fullscreen_paused = fullscreen;
                return (Some(live_fg), fullscreen);
            }
        }

        if let Some(cached) = self.foreground_hwnd {
            if !is_valid_window(cached) || !is_window_visible(cached) || is_window_minimized(cached)
            {
                self.foreground_hwnd = None;
            }
        }
        (self.foreground_hwnd, self.fullscreen_paused)
    }

    fn is_allowed_by_app_rules(&self, hwnd: HwndId) -> bool {
        match get_window_process_info(hwnd) {
            Some(info) => self.compiled_rules.is_process_allowed(&info.exe_name),
            None => false,
        }
    }

    fn sync_all_active_filters(&mut self, config: &AppConfig, registry: &mut WindowStateRegistry) {
        if let Some((ref d3d_ctx, ref mut filters)) = self.d3d_filters {
            if filters.active_filter_count() > 0 {
                let _ = filters.tick(d3d_ctx, self.last_tick_ms, config, registry);
            }
        }
        let acrylic_hwnds = self.acrylic.active_target_hwnds();
        for hwnd in acrylic_hwnds {
            let _ = self.acrylic.sync_window(&mut self.d2d, hwnd, config, registry);
            self.acrylic.sync_z_order_behind_target(hwnd);
        }
    }

    fn sync_border_for_managed_window(
        &mut self,
        hwnd: HwndId,
        config: &AppConfig,
        registry: &WindowStateRegistry,
    ) {
        if registry.entry(hwnd).is_some_and(|e| e.topmost_enabled) {
            let should_show = config.topmost.border_enabled
                && registry
                    .entry(hwnd)
                    .is_some_and(|e| e.is_effectively_topmost() && !e.pip_hidden_active);
            let _ =
                self.borders
                    .sync_window_border(&mut self.d2d, hwnd, should_show, &config.topmost);
            if self.acrylic.is_active(hwnd) {
                self.acrylic.sync_z_order_behind_target(hwnd);
            }
        }
    }

    fn sync_all_managed_borders(&mut self, config: &AppConfig, registry: &WindowStateRegistry) {
        let topmost_hwnds: Vec<HwndId> = registry
            .entries()
            .filter(|e| e.topmost_enabled)
            .map(|e| e.hwnd)
            .collect();
        for hwnd in topmost_hwnds {
            self.sync_border_for_managed_window(hwnd, config, registry);
        }
    }
}

fn filter_overlay_hwnd_from(
    d3d_filters: &Option<(D3d11Context, FilterOverlayManager)>,
    hwnd: HwndId,
) -> Option<HwndId> {
    d3d_filters
        .as_ref()
        .and_then(|(_, filters)| filters.filter_overlay_hwnd_for(hwnd))
}

#[allow(clippy::too_many_arguments)]
fn compute_feature_flags_from_parts(
    pip: &PipManager,
    d3d_filters: &Option<(D3d11Context, FilterOverlayManager)>,
    acrylic: &AcrylicBackdropManager,
    spotlight: &SpotlightManager,
    anchors: &AnchorOverlayManager,
    pending_paper_warmth_override: Option<u8>,
    hwnd: HwndId,
) -> OverlayFeatureFlags {
    let pip_snap = pip.pip_session_snapshot(hwnd);
    let shader_effects = d3d_filters
        .as_ref()
        .map_or_else(WindowShaderEffects::default, |(_, filters)| {
            filters.active_effects_for(hwnd)
        });
    let paper_warmth_override = d3d_filters
        .as_ref()
        .and_then(|(_, filters)| filters.paper_warmth_override())
        .or(pending_paper_warmth_override);

    OverlayFeatureFlags {
        pip_active: pip_snap.is_some(),
        pip_interact: pip_snap.as_ref().is_some_and(|s| s.interact_enabled),
        shader_effects,
        acrylic_active: acrylic.is_active(hwnd),
        spotlight_active: spotlight.is_window_enabled(hwnd) || spotlight.is_desktop_active(),
        anchor_active: anchors.is_manually_anchored(hwnd)
            || anchors.anchor_hwnd_for(hwnd).is_some(),
        pip_hide_original_override: pip.hide_original_override(),
        paper_warmth_override,
        acrylic_opacity_override: acrylic.opacity_override(),
        acrylic_blur_radius_override: acrylic.blur_radius_override(),
        spotlight_scope_override: spotlight.scope_override(),
        spotlight_shape_override: spotlight.shape_override(),
        spotlight_radius_override: spotlight.radius_override(),
        spotlight_dim_opacity_override: spotlight.dim_opacity_override(),
    }
}

impl OverlayController for OverlayManager {
    fn on_config_updated(&mut self, config: &AppConfig, registry: &mut WindowStateRegistry) {
        self.last_config = config.clone();
        if let Ok(compiled) = CompiledAppRules::compile(&config.app_rules) {
            self.compiled_rules = compiled;
            self.toolbar
                .set_rules_filter(self.excluded_pid, Some(self.compiled_rules.clone()));
        }

        let active_topmost: Vec<HwndId> = registry
            .entries()
            .filter(|entry| entry.is_effectively_topmost() && !entry.pip_hidden_active)
            .map(|entry| entry.hwnd)
            .collect();
        let _ = self
            .borders
            .on_config_updated(&mut self.d2d, &active_topmost, &config.topmost);

        if !config.hover_toolbar.enabled {
            let _ = self.toolbar.hide_all();
        }

        if !config.pip.auto_move_avoid_content {
            self.auto_move.cancel_all_pip();
        }
        if !config.anchors.auto_move_avoid_content {
            self.auto_move.cancel_all_anchors();
        }

        let exclude_from_capture = !config.general.allow_screen_capture;
        self.pip.set_exclude_from_capture(exclude_from_capture);
        self.anchors.set_exclude_from_capture(exclude_from_capture);
        self.crop.set_exclude_from_capture(exclude_from_capture);
        self.interact.set_exclude_from_capture(exclude_from_capture);
        self.wheel_adjust.set_exclude_from_capture(exclude_from_capture);

        self.pending_paper_warmth_override = None;
        if let Some((ref d3d_ctx, ref mut filters)) = self.d3d_filters {
            filters.set_exclude_from_capture(exclude_from_capture);
            filters.set_paper_warmth_override(None);
            if filters.active_filter_count() > 0 {
                let _ = filters.tick(d3d_ctx, self.last_tick_ms, config, registry);
            }
        }

        let _ = self.acrylic.on_config_updated(&mut self.d2d, config, registry);
        for &hwnd in &active_topmost {
            if self.acrylic.is_active(hwnd) {
                self.acrylic.sync_z_order_behind_target(hwnd);
            }
        }

        let d3d_ref = &self.d3d_filters;
        let borders_ref = &self.borders;
        self.spotlight.on_config_updated(
            &mut self.d2d,
            self.last_tick_ms,
            config,
            registry,
            |h| filter_overlay_hwnd_from(d3d_ref, h),
            |h| borders_ref.border_hwnd_for(h),
        );

        if config.anchors.auto_enabled
            || self.anchors.active_anchor_count() > 0
            || registry.entries().any(|e| e.manual_anchor)
        {
            let _ = self.anchors.refresh_layout(
                &mut self.d2d,
                None,
                self.excluded_pid,
                config,
                &self.compiled_rules,
            );
        }
    }

    fn sync_topmost_border(&mut self, hwnd: HwndId, visible: bool, config: &AppConfig) {
        let _ = self
            .borders
            .sync_window_border(&mut self.d2d, hwnd, visible, &config.topmost);

        if self.acrylic.is_active(hwnd) {
            self.acrylic.sync_z_order_behind_target(hwnd);
        }

        if let Some((ref d3d_ctx, ref mut filters)) = self.d3d_filters {
            if filters.active_effects_for(hwnd).is_any_active() {
                filters.sync_window_z_band_only(d3d_ctx, hwnd, visible);
            }
        }
    }

    fn on_foreground_changed(
        &mut self,
        fg_hwnd: Option<HwndId>,
        fullscreen_active: bool,
        config: &AppConfig,
        registry: &mut WindowStateRegistry,
    ) {
        self.foreground_hwnd = fg_hwnd;
        self.fullscreen_paused = fullscreen_active;

        if fullscreen_active {
            let _ = self.toolbar.hide_all();
        }

        if let Some(fg) = fg_hwnd {
            if let Some((ref d3d_ctx, ref mut filters)) = self.d3d_filters {
                if filters.active_effects_for(fg).is_any_active() {
                    let _ = filters.sync_window(d3d_ctx, fg, config, registry);
                }
            }
            if self.acrylic.is_active(fg) {
                let _ = self.acrylic.sync_window(&mut self.d2d, fg, config, registry);
                self.acrylic.sync_z_order_behind_target(fg);
            }
        }

        let d3d_ref = &self.d3d_filters;
        let borders_ref = &self.borders;
        self.spotlight.on_foreground_changed(
            &mut self.d2d,
            fg_hwnd,
            fullscreen_active,
            self.last_tick_ms,
            config,
            registry,
            |h| filter_overlay_hwnd_from(d3d_ref, h),
            |h| borders_ref.border_hwnd_for(h),
        );

        if config.anchors.auto_enabled
            || self.anchors.active_anchor_count() > 0
            || registry.entries().any(|e| e.manual_anchor)
        {
            let _ = self.anchors.refresh_layout(
                &mut self.d2d,
                None,
                self.excluded_pid,
                config,
                &self.compiled_rules,
            );
        }
    }

    fn on_window_location_changed(
        &mut self,
        hwnd: HwndId,
        config: &AppConfig,
        registry: &mut WindowStateRegistry,
    ) {
        self.sync_border_for_managed_window(hwnd, config, registry);

        let flags = self.compute_overlay_flags_for(hwnd);
        let _ = self.toolbar.on_target_location_changed_with_flags(
            &mut self.d2d,
            hwnd,
            config,
            registry,
            flags,
        );

        if self.acrylic.is_active(hwnd) {
            let _ = self.acrylic.sync_window(&mut self.d2d, hwnd, config, registry);
            self.acrylic.sync_z_order_behind_target(hwnd);
        }

        if let Some((ref d3d_ctx, ref mut filters)) = self.d3d_filters {
            if filters.active_effects_for(hwnd).is_any_active() {
                let _ = filters.sync_window(d3d_ctx, hwnd, config, registry);
            }
        }

        let d3d_ref = &self.d3d_filters;
        let borders_ref = &self.borders;
        self.spotlight.on_window_location_or_visibility_changed(
            &mut self.d2d,
            hwnd,
            self.last_tick_ms,
            config,
            registry,
            |h| filter_overlay_hwnd_from(d3d_ref, h),
            |h| borders_ref.border_hwnd_for(h),
        );
    }

    fn on_window_visibility_or_minimize_changed(
        &mut self,
        hwnd: HwndId,
        config: &AppConfig,
        registry: &mut WindowStateRegistry,
    ) {
        self.sync_border_for_managed_window(hwnd, config, registry);

        if self.toolbar.active_target_hwnd() == Some(hwnd)
            && (!is_window_visible(hwnd) || is_window_minimized(hwnd))
        {
            let _ = self.toolbar.hide_all();
        }

        if self.acrylic.is_active(hwnd) {
            let _ = self.acrylic.sync_window(&mut self.d2d, hwnd, config, registry);
            self.acrylic.sync_z_order_behind_target(hwnd);
        }

        if let Some((ref d3d_ctx, ref mut filters)) = self.d3d_filters {
            if filters.active_effects_for(hwnd).is_any_active() {
                let _ = filters.sync_window(d3d_ctx, hwnd, config, registry);
            }
        }

        let d3d_ref = &self.d3d_filters;
        let borders_ref = &self.borders;
        self.spotlight.on_window_location_or_visibility_changed(
            &mut self.d2d,
            hwnd,
            self.last_tick_ms,
            config,
            registry,
            |h| filter_overlay_hwnd_from(d3d_ref, h),
            |h| borders_ref.border_hwnd_for(h),
        );

        if config.anchors.auto_enabled
            || self.anchors.active_anchor_count() > 0
            || self.anchors.is_manually_anchored(hwnd)
        {
            let _ = self.anchors.refresh_layout(
                &mut self.d2d,
                None,
                self.excluded_pid,
                config,
                &self.compiled_rules,
            );
        }
    }

    fn on_window_destroyed(
        &mut self,
        hwnd: HwndId,
        config: &AppConfig,
        registry: &mut WindowStateRegistry,
    ) {
        if self.foreground_hwnd == Some(hwnd) {
            self.foreground_hwnd = None;
        }

        self.borders.remove_window_border(hwnd);
        self.toolbar.on_target_destroyed(hwnd);
        self.crop.on_target_destroyed(hwnd);
        self.interact.on_target_destroyed(hwnd);
        self.pip.on_target_destroyed(hwnd, registry);
        self.anchors.on_window_destroyed(hwnd);
        self.auto_move.cancel_item(AutoMoveItemKey::Pip(hwnd));
        self.auto_move.cancel_item(AutoMoveItemKey::Anchor(hwnd));
        self.acrylic.remove_window(hwnd, registry);
        if let Some((_, ref mut filters)) = self.d3d_filters {
            filters.remove_window(hwnd, registry);
        }
        let d3d_ref = &self.d3d_filters;
        let borders_ref = &self.borders;
        self.spotlight.on_window_destroyed(
            &mut self.d2d,
            hwnd,
            self.last_tick_ms,
            config,
            registry,
            |h| filter_overlay_hwnd_from(d3d_ref, h),
            |h| borders_ref.border_hwnd_for(h),
        );
    }

    fn needs_periodic_ui_tick(&self, config: &AppConfig, registry: &WindowStateRegistry) -> bool {
        let anchors_need_tick = !self.anchors.is_globally_suspended()
            && (config.anchors.auto_enabled
                || self.anchors.active_anchor_count() > 0
                || registry.entries().any(|e| e.manual_anchor));
        let auto_move_needs_tick = self.auto_move.has_active_slides()
            || (config.pip.auto_move_avoid_content && self.pip.active_pip_count() > 0)
            || (config.anchors.auto_move_avoid_content
                && !self.anchors.is_globally_suspended()
                && self.anchors.active_anchor_count() > 0);

        self.toolbar.needs_periodic_tick(config)
            || self.pip.needs_periodic_tick()
            || self.crop.needs_periodic_tick()
            || anchors_need_tick
            || self
                .d3d_filters
                .as_ref()
                .is_some_and(|(_, filters)| filters.active_filter_count() > 0)
            || self.spotlight.needs_high_freq_tick(config)
            || self.wheel_adjust.is_active()
            || !self.pending_window_actions.is_empty()
            || auto_move_needs_tick
    }

    fn needs_high_freq_ui_tick(&self) -> bool {
        self.toolbar.needs_high_freq_tick()
            || self.spotlight.needs_high_freq_tick(&self.last_config)
            || self.wheel_adjust.is_active()
    }

    fn on_high_freq_cursor_tick(
        &mut self,
        now_ms: u64,
        cursor: (i32, i32),
        config: &AppConfig,
        registry: &mut WindowStateRegistry,
    ) {
        self.last_tick_ms = now_ms;
        self.last_config = config.clone();
        if self.wheel_adjust.is_active() {
            if let Ok(outcome) =
                self.wheel_adjust
                    .tick(&mut self.d2d, now_ms, cursor, config, registry)
            {
                self.pending_window_actions.extend(outcome.window_actions);
                self.pending_config_mutations
                    .extend(outcome.config_mutations);
            }
        }
        if self.spotlight.needs_high_freq_tick(config) {
            let d3d_ref = &self.d3d_filters;
            let borders_ref = &self.borders;
            self.spotlight.on_high_freq_cursor_tick(
                &mut self.d2d,
                now_ms,
                cursor,
                config,
                registry,
                |h| filter_overlay_hwnd_from(d3d_ref, h),
                |h| borders_ref.border_hwnd_for(h),
            );
        }
    }

    fn on_periodic_ui_tick(
        &mut self,
        now_ms: u64,
        config: &AppConfig,
        registry: &mut WindowStateRegistry,
    ) -> Vec<(HwndId, WindowAction)> {
        self.last_tick_ms = now_ms;
        self.last_config = config.clone();
        let mut queued_actions: Vec<(HwndId, WindowAction)> =
            std::mem::take(&mut self.pending_window_actions);

        let (fg_hwnd, fullscreen_paused) = self.resolve_effective_foreground(config);

        if self.toolbar.needs_periodic_tick(config) || self.toolbar.is_expanded() {
            let pip_ref = &self.pip;
            let filters_ref = &self.d3d_filters;
            let acrylic_ref = &self.acrylic;
            let spotlight_ref = &self.spotlight;
            let anchors_ref = &self.anchors;
            let pending_warmth = self.pending_paper_warmth_override;

            if let Ok(toolbar_cmds) = self.toolbar.tick(
                &mut self.d2d,
                now_ms,
                fg_hwnd,
                fullscreen_paused,
                config,
                registry,
                |cand_hwnd| {
                    compute_feature_flags_from_parts(
                        pip_ref,
                        filters_ref,
                        acrylic_ref,
                        spotlight_ref,
                        anchors_ref,
                        pending_warmth,
                        cand_hwnd,
                    )
                },
            ) {
                for cmd in toolbar_cmds {
                    match cmd {
                        ToolbarCommand::Window { hwnd, action } => {
                            if let WindowAction::AdjustOpacityPercent(delta) = action {
                                let cur = registry
                                    .entry(hwnd)
                                    .filter(|e| e.opacity_enabled)
                                    .map(|e| alpha_to_percent(e.target_alpha))
                                    .unwrap_or(OPACITY_MAX_PERCENT);
                                let next = (i16::from(cur) + delta).clamp(
                                    i16::from(OPACITY_MIN_PERCENT),
                                    i16::from(OPACITY_MAX_PERCENT),
                                ) as u8;
                                let mut pt = windows::Win32::Foundation::POINT::default();
                                if unsafe {
                                    windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut pt)
                                }
                                .is_ok()
                                {
                                    let _ = self.wheel_adjust.show_transient_opacity_feedback(
                                        &mut self.d2d,
                                        now_ms,
                                        hwnd,
                                        (pt.x, pt.y),
                                        next,
                                        config,
                                    );
                                }
                            }
                            queued_actions.push((hwnd, action));
                        }
                        ToolbarCommand::SetPipHideOriginal(hide) => {
                            let _ = self.pip.set_hide_original_override(hide, registry);
                            self.pending_config_mutations
                                .push(OverlayConfigMutation::SetPipHideOriginal(hide));
                            self.sync_all_managed_borders(config, registry);
                            self.sync_all_active_filters(config, registry);
                        }
                        ToolbarCommand::SetPaperWarmth(warmth) => {
                            let clamped = warmth.clamp(PAPER_WARMTH_MIN, PAPER_WARMTH_MAX);
                            self.pending_paper_warmth_override = Some(clamped);
                            self.pending_config_mutations
                                .push(OverlayConfigMutation::SetPaperWarmth(clamped));
                            if let Some((ref d3d_ctx, ref mut filters)) = self.d3d_filters {
                                filters.set_paper_warmth_override(Some(clamped));
                                let _ = filters.tick(d3d_ctx, now_ms, config, registry);
                            }
                        }
                        ToolbarCommand::SetAcrylicOpacity(opacity) => {
                            let clamped = opacity
                                .clamp(ACRYLIC_OPACITY_MIN_PERCENT, ACRYLIC_OPACITY_MAX_PERCENT);
                            let _ = self.acrylic.set_opacity_override(Some(clamped), registry);
                            self.pending_config_mutations
                                .push(OverlayConfigMutation::SetAcrylicOpacity(clamped));
                        }
                        ToolbarCommand::SetAcrylicBlurRadius(radius) => {
                            let clamped = radius
                                .clamp(ACRYLIC_BLUR_RADIUS_MIN_PX, ACRYLIC_BLUR_RADIUS_MAX_PX);
                            let _ = self
                                .acrylic
                                .set_blur_radius_override(Some(clamped), config, registry);
                            self.pending_config_mutations
                                .push(OverlayConfigMutation::SetAcrylicBlurRadius(clamped));
                        }
                        ToolbarCommand::SetSpotlightScope(scope) => {
                            let target_hwnd = self.toolbar.active_target_hwnd();
                            self.pending_config_mutations
                                .push(OverlayConfigMutation::SetSpotlightScope(scope));
                            let d3d_ref = &self.d3d_filters;
                            let borders_ref = &self.borders;
                            let cursor = HoverOpacityAnimator::get_cursor_screen_pos();
                            let _ = self.spotlight.switch_scope_from_toolbar(
                                &mut self.d2d,
                                scope,
                                target_hwnd,
                                now_ms,
                                cursor,
                                config,
                                registry,
                                |h| filter_overlay_hwnd_from(d3d_ref, h),
                                |h| borders_ref.border_hwnd_for(h),
                            );
                        }
                        ToolbarCommand::SetSpotlightShape(shape) => {
                            self.spotlight.set_shape_override(Some(shape));
                            self.pending_config_mutations
                                .push(OverlayConfigMutation::SetSpotlightShape(shape));
                            if let Some(cursor) = HoverOpacityAnimator::get_cursor_screen_pos() {
                                let d3d_ref = &self.d3d_filters;
                                let borders_ref = &self.borders;
                                self.spotlight.on_high_freq_cursor_tick(
                                    &mut self.d2d,
                                    now_ms,
                                    cursor,
                                    config,
                                    registry,
                                    |h| filter_overlay_hwnd_from(d3d_ref, h),
                                    |h| borders_ref.border_hwnd_for(h),
                                );
                            }
                        }
                        ToolbarCommand::SetSpotlightCircleRadius(radius) => {
                            let clamped = radius.clamp(
                                SPOTLIGHT_CIRCLE_RADIUS_MIN_PX,
                                SPOTLIGHT_CIRCLE_RADIUS_MAX_PX,
                            );
                            self.spotlight.set_radius_override(Some(clamped));
                            self.pending_config_mutations
                                .push(OverlayConfigMutation::SetSpotlightCircleRadius(clamped));
                            if let Some(cursor) = HoverOpacityAnimator::get_cursor_screen_pos() {
                                let d3d_ref = &self.d3d_filters;
                                let borders_ref = &self.borders;
                                self.spotlight.on_high_freq_cursor_tick(
                                    &mut self.d2d,
                                    now_ms,
                                    cursor,
                                    config,
                                    registry,
                                    |h| filter_overlay_hwnd_from(d3d_ref, h),
                                    |h| borders_ref.border_hwnd_for(h),
                                );
                            }
                        }
                        ToolbarCommand::SetSpotlightDimOpacity(dim) => {
                            let clamped = dim.clamp(
                                SPOTLIGHT_DIM_OPACITY_MIN_PERCENT,
                                SPOTLIGHT_DIM_OPACITY_MAX_PERCENT,
                            );
                            self.spotlight.set_dim_opacity_override(Some(clamped));
                            self.pending_config_mutations
                                .push(OverlayConfigMutation::SetSpotlightDimOpacity(clamped));
                            if let Some(cursor) = HoverOpacityAnimator::get_cursor_screen_pos() {
                                let d3d_ref = &self.d3d_filters;
                                let borders_ref = &self.borders;
                                self.spotlight.on_high_freq_cursor_tick(
                                    &mut self.d2d,
                                    now_ms,
                                    cursor,
                                    config,
                                    registry,
                                    |h| filter_overlay_hwnd_from(d3d_ref, h),
                                    |h| borders_ref.border_hwnd_for(h),
                                );
                            }
                        }
                    }
                }
            }
        }

        if self.crop.is_active() {
            let _ = self
                .crop
                .tick(&mut self.d2d, config, &mut self.pip, registry);
        }

        if self.pip.needs_periodic_tick() {
            if let Ok(pip_cmds) = self.pip.tick(&mut self.d2d, now_ms, config, registry) {
                for cmd in pip_cmds {
                    match cmd {
                        PipCommand::StartCrop(target_hwnd) => {
                            let initial_crop = self
                                .pip
                                .pip_session_snapshot(target_hwnd)
                                .and_then(|s| s.crop_rect);
                            self.crop
                                .set_exclude_from_capture(!config.general.allow_screen_capture);
                            let _ = self.crop.start_for_window(
                                &mut self.d2d,
                                target_hwnd,
                                initial_crop,
                                registry,
                            );
                        }
                    }
                }
            }

            let _ = self
                .interact
                .tick(&mut self.d2d, now_ms, config, &mut self.pip);
        }

        if !self.anchors.is_globally_suspended()
            && (config.anchors.auto_enabled
                || self.anchors.active_anchor_count() > 0
                || registry.entries().any(|e| e.manual_anchor))
        {
            if let Ok(anchor_cmds) = self.anchors.tick(
                &mut self.d2d,
                now_ms,
                None,
                self.excluded_pid,
                config,
                &self.compiled_rules,
            ) {
                for cmd in anchor_cmds {
                    match cmd {
                        AnchorCommand::RestorePip(target_hwnd) => {
                            let _ = self.pip.restore_minimized_pip(
                                &mut self.d2d,
                                target_hwnd,
                                &mut self.anchors,
                            );
                        }
                    }
                }
            }
        }

        if self.auto_move.has_active_slides()
            || (config.pip.auto_move_avoid_content && self.pip.active_pip_count() > 0)
            || (config.anchors.auto_move_avoid_content
                && !self.anchors.is_globally_suspended()
                && self.anchors.active_anchor_count() > 0)
        {
            let mut auto_move_items: Vec<AutoMoveItemDescriptor> = Vec::new();

            if config.pip.auto_move_avoid_content {
                for target_hwnd in self.pip.active_target_hwnds() {
                    if self.pip.is_user_interacting(target_hwnd) {
                        continue;
                    }
                    if let Some(snap) = self.pip.pip_session_snapshot(target_hwnd) {
                        if snap.minimized_to_anchor || snap.hover_zoomed {
                            continue;
                        }
                        let work_rect = get_monitor_bounds_for_hwnd(snap.pip_hwnd)
                            .map(|m| m.work_rect)
                            .unwrap_or_else(|_| get_virtual_screen_bounds());
                        let dpi = get_dpi_for_hwnd(snap.pip_hwnd);
                        let margin_px = scale_dip_to_px(PIP_AUTO_MOVE_MARGIN_DIP, dpi).max(8);
                        auto_move_items.push(AutoMoveItemDescriptor {
                            key: AutoMoveItemKey::Pip(target_hwnd),
                            current_rect: snap.base_rect,
                            work_rect,
                            margin_px,
                        });
                    }
                }
            }

            if config.anchors.auto_move_avoid_content && !self.anchors.is_globally_suspended() {
                for target_hwnd in self.anchors.active_target_hwnds() {
                    if self.anchors.is_user_interacting(target_hwnd) {
                        continue;
                    }
                    if let (Some(anchor_hwnd), Some(rect)) = (
                        self.anchors.anchor_hwnd_for(target_hwnd),
                        self.anchors.anchor_screen_rect(target_hwnd),
                    ) {
                        let work_rect = get_monitor_bounds_for_hwnd(anchor_hwnd)
                            .map(|m| m.work_rect)
                            .unwrap_or_else(|_| get_virtual_screen_bounds());
                        let dpi = get_dpi_for_hwnd(anchor_hwnd);
                        let margin_px = scale_dip_to_px(ANCHOR_AUTO_MOVE_MARGIN_DIP, dpi).max(8);
                        auto_move_items.push(AutoMoveItemDescriptor {
                            key: AutoMoveItemKey::Anchor(target_hwnd),
                            current_rect: rect,
                            work_rect,
                            margin_px,
                        });
                    }
                }
            }

            if auto_move_items.is_empty() {
                if self.auto_move.has_active_slides() {
                    self.auto_move.clear();
                }
            } else {
                let cursor_screen =
                    HoverOpacityAnimator::get_cursor_screen_pos().unwrap_or((i32::MIN, i32::MIN));
                let moves =
                    self.auto_move
                        .evaluate_and_step(now_ms, cursor_screen, &auto_move_items);
                for (key, x, y) in moves {
                    match key {
                        AutoMoveItemKey::Pip(hwnd) => {
                            let _ = self.pip.set_pip_window_position(hwnd, x, y);
                        }
                        AutoMoveItemKey::Anchor(hwnd) => {
                            let _ = self.anchors.set_anchor_position(hwnd, x, y);
                        }
                    }
                }
            }
        }

        if self.pip.active_pip_count() > 0
            || (!self.anchors.is_globally_suspended() && self.anchors.active_anchor_count() > 0)
        {
            if let Some(ref mut callback) = self.auto_move_callback {
                callback(now_ms, config, &mut self.pip, &mut self.anchors);
            }
        }

        if let Some((ref d3d_ctx, ref mut filters)) = self.d3d_filters {
            if filters.active_filter_count() > 0 {
                let _ = filters.tick(d3d_ctx, now_ms, config, registry);
            }
        }

        queued_actions
    }

    fn drain_config_mutations(&mut self) -> Vec<OverlayConfigMutation> {
        std::mem::take(&mut self.pending_config_mutations)
    }

    fn resolve_hotkey_target_override(
        &self,
        action: lumapane_core::ForegroundAction,
        cursor: (i32, i32),
    ) -> Option<HwndId> {
        match action {
            lumapane_core::ForegroundAction::TogglePip
            | lumapane_core::ForegroundAction::StartPipCrop => {
                self.pip.target_hwnd_at_point(cursor)
            }
            lumapane_core::ForegroundAction::TogglePipInteract => self
                .pip
                .target_hwnd_at_point(cursor)
                .or_else(|| self.pip.most_recent_active_target_hwnd()),
            _ => None,
        }
    }

    fn opacity_hover_suppressed_hwnd(&self) -> Option<HwndId> {
        if self.toolbar.active_subpanel_kind() == Some(crate::toolbar::ToolbarSubPanelKind::Opacity)
        {
            self.toolbar.active_target_hwnd()
        } else {
            None
        }
    }

    fn fill_managed_profile_snapshots(
        &self,
        snapshots: &mut HashMap<HwndId, ManagedWindowProfileSnapshot>,
    ) {
        if let Some((_, ref filters)) = self.d3d_filters {
            for (hwnd, effects) in filters.active_targets() {
                if effects.is_any_active() {
                    let entry = snapshots.entry(hwnd).or_default();
                    entry.shader_effects = effects;
                    entry.acrylic_mode = false;
                }
            }
        }

        for hwnd in self.acrylic.active_target_hwnds() {
            let entry = snapshots.entry(hwnd).or_default();
            entry.acrylic_mode = true;
            entry.shader_effects = WindowShaderEffects::default();
        }

        for hwnd in self.spotlight.active_window_hwnds() {
            let entry = snapshots.entry(hwnd).or_default();
            entry.spotlight_enabled = true;
        }

        for target_hwnd in self.pip.active_target_hwnds() {
            if let Some(snap) = self.pip.pip_session_snapshot(target_hwnd) {
                if snap.crop_rect.is_some() {
                    let entry = snapshots.entry(target_hwnd).or_default();
                    entry.pip_crop_norm = snap.crop_rect;
                }
            }
        }
    }

    fn handle_pip_action(
        &mut self,
        hwnd: HwndId,
        action: PipOverlayAction,
        config: &AppConfig,
        registry: &mut WindowStateRegistry,
    ) -> Win32Result<()> {
        match action {
            PipOverlayAction::Toggle { crop } => {
                if self.crop.active_target_hwnd() == Some(hwnd) {
                    let _ = self.crop.cancel_active(registry);
                }
                let now_active =
                    self.pip
                        .toggle_pip(&mut self.d2d, hwnd, crop, config, registry)?;
                self.anchors.set_pip_anchor_state(hwnd, now_active, false);
                if !now_active {
                    self.interact.on_target_destroyed(hwnd);
                    self.auto_move.cancel_item(AutoMoveItemKey::Pip(hwnd));
                }
                self.sync_border_for_managed_window(hwnd, config, registry);
                if self.acrylic.is_active(hwnd) {
                    let _ = self.acrylic.sync_window(&mut self.d2d, hwnd, config, registry);
                    self.acrylic.sync_z_order_behind_target(hwnd);
                }
                if let Some((ref d3d_ctx, ref mut filters)) = self.d3d_filters {
                    if filters.active_effects_for(hwnd).is_any_active() {
                        let _ = filters.sync_window(d3d_ctx, hwnd, config, registry);
                    }
                }
                Ok(())
            }
            PipOverlayAction::ToggleInteract => {
                if self.pip.has_pip(hwnd) {
                    let enabled = self.pip.toggle_interact(&mut self.d2d, hwnd)?;
                    if !enabled {
                        self.interact.on_target_destroyed(hwnd);
                    }
                }
                Ok(())
            }
            PipOverlayAction::StartCrop => {
                let initial_crop = self
                    .pip
                    .pip_session_snapshot(hwnd)
                    .and_then(|s| s.crop_rect);
                self.crop
                    .set_exclude_from_capture(!config.general.allow_screen_capture);
                self.crop
                    .start_for_window(&mut self.d2d, hwnd, initial_crop, registry)
            }
            PipOverlayAction::Exit => {
                if self.crop.active_target_hwnd() == Some(hwnd) {
                    let _ = self.crop.cancel_active(registry);
                }
                let _ = self.pip.exit_pip(hwnd, registry)?;
                self.anchors.set_pip_anchor_state(hwnd, false, false);
                self.interact.on_target_destroyed(hwnd);
                self.auto_move.cancel_item(AutoMoveItemKey::Pip(hwnd));
                self.sync_border_for_managed_window(hwnd, config, registry);
                if self.acrylic.is_active(hwnd) {
                    let _ = self.acrylic.sync_window(&mut self.d2d, hwnd, config, registry);
                    self.acrylic.sync_z_order_behind_target(hwnd);
                }
                if let Some((ref d3d_ctx, ref mut filters)) = self.d3d_filters {
                    if filters.active_effects_for(hwnd).is_any_active() {
                        let _ = filters.sync_window(d3d_ctx, hwnd, config, registry);
                    }
                }
                Ok(())
            }
        }
    }

    fn handle_wheel_adjust_trigger(
        &mut self,
        hwnd: Option<HwndId>,
        target: WheelAdjustTarget,
        precision: WheelPrecision,
        hold_keys: WheelHoldKeySpec,
        cursor: (i32, i32),
        config: &AppConfig,
        registry: &mut WindowStateRegistry,
    ) -> Win32Result<()> {
        self.wheel_adjust.trigger_session(
            &mut self.d2d,
            self.last_tick_ms,
            hwnd,
            target,
            precision,
            hold_keys,
            cursor,
            config,
            registry,
        )
    }

    fn handle_window_filter_action(
        &mut self,
        hwnd: HwndId,
        kind: WindowFilterToggleKind,
        mode: ToggleOrSet,
        config: &AppConfig,
        registry: &mut WindowStateRegistry,
    ) -> Win32Result<()> {
        match kind {
            WindowFilterToggleKind::Acrylic => {
                let current = self.acrylic.is_active(hwnd) || registry.is_acrylic_mode(hwnd);
                let next = mode.resolve(current);
                if !next && !self.acrylic.is_active(hwnd) && !registry.is_acrylic_mode(hwnd) {
                    return Ok(());
                }
                if next {
                    if let Some((ref d3d_ctx, ref mut filters)) = self.d3d_filters {
                        if filters.active_effects_for(hwnd).is_any_active() {
                            filters.set_shader_effects(
                                d3d_ctx,
                                hwnd,
                                WindowShaderEffects::default(),
                                config,
                                registry,
                            )?;
                        }
                    }
                }
                self.acrylic
                    .set_acrylic(&mut self.d2d, hwnd, next, config, registry)?;
                self.sync_border_for_managed_window(hwnd, config, registry);
                if self.spotlight.is_window_enabled(hwnd) {
                    let d3d_ref = &self.d3d_filters;
                    let borders_ref = &self.borders;
                    let _ = self.spotlight.set_window_spotlight(
                        &mut self.d2d,
                        hwnd,
                        ToggleOrSet::Set(true),
                        config,
                        registry,
                        self.last_tick_ms,
                        None,
                        |h| filter_overlay_hwnd_from(d3d_ref, h),
                        |h| borders_ref.border_hwnd_for(h),
                    );
                }
                Ok(())
            }
            WindowFilterToggleKind::SmartDark
            | WindowFilterToggleKind::Monochrome
            | WindowFilterToggleKind::PaperTint
            | WindowFilterToggleKind::Dimmer => {
                let mut effects = self.active_shader_effects_for(hwnd, registry);
                let next_flag = mode.resolve(effects.get(kind));
                effects.set(kind, next_flag);
                self.handle_set_shader_effects(hwnd, effects, config, registry)
            }
        }
    }

    fn handle_toggle_quick_filter_or_clear(
        &mut self,
        hwnd: HwndId,
        config: &AppConfig,
        registry: &mut WindowStateRegistry,
    ) -> Win32Result<()> {
        let active_shaders = self.active_shader_effects_for(hwnd, registry);
        let acrylic_active = self.acrylic.is_active(hwnd) || registry.is_acrylic_mode(hwnd);
        if active_shaders.is_any_active() || acrylic_active {
            if acrylic_active {
                self.acrylic
                    .set_acrylic(&mut self.d2d, hwnd, false, config, registry)?;
            }
            if active_shaders.is_any_active() {
                self.handle_set_shader_effects(
                    hwnd,
                    WindowShaderEffects::default(),
                    config,
                    registry,
                )?;
            }
            self.sync_border_for_managed_window(hwnd, config, registry);
            return Ok(());
        }

        let mut target_effects = config.filters.quick_shader_preset;
        if !target_effects.is_any_active() {
            target_effects.smart_dark = true;
        }
        self.handle_set_shader_effects(hwnd, target_effects, config, registry)
    }

    fn handle_set_shader_effects(
        &mut self,
        hwnd: HwndId,
        effects: WindowShaderEffects,
        config: &AppConfig,
        registry: &mut WindowStateRegistry,
    ) -> Win32Result<()> {
        if !effects.is_any_active() {
            if let Some((ref d3d_ctx, ref mut filters)) = self.d3d_filters {
                filters.set_shader_effects(
                    d3d_ctx,
                    hwnd,
                    WindowShaderEffects::default(),
                    config,
                    registry,
                )?;
            } else if registry.shader_effects(hwnd).is_any_active() {
                registry.set_shader_effects(hwnd, WindowShaderEffects::default())?;
            }
        } else {
            if self.acrylic.is_active(hwnd) || registry.is_acrylic_mode(hwnd) {
                self.acrylic
                    .set_acrylic(&mut self.d2d, hwnd, false, config, registry)?;
            }

            let Some((d3d_ctx, filters)) = self.ensure_d3d_filters() else {
                return Err(CoreError::Validation {
                    field: "filters.d3d11",
                    message: "当前系统未能初始化 Direct3D 11 渲染设备，无法启用着色器滤镜"
                        .to_string(),
                }
                .into());
            };

            filters.set_shader_effects(d3d_ctx, hwnd, effects, config, registry)?;
        }

        if self.spotlight.is_window_enabled(hwnd) {
            let d3d_ref = &self.d3d_filters;
            let borders_ref = &self.borders;
            let _ = self.spotlight.set_window_spotlight(
                &mut self.d2d,
                hwnd,
                ToggleOrSet::Set(true),
                config,
                registry,
                self.last_tick_ms,
                None,
                |h| filter_overlay_hwnd_from(d3d_ref, h),
                |h| borders_ref.border_hwnd_for(h),
            );
        }

        Ok(())
    }

    fn handle_spotlight_action(
        &mut self,
        hwnd: HwndId,
        mode: ToggleOrSet,
        config: &AppConfig,
        registry: &mut WindowStateRegistry,
    ) -> Win32Result<()> {
        let cursor = HoverOpacityAnimator::get_cursor_screen_pos();
        let d3d_ref = &self.d3d_filters;
        let borders_ref = &self.borders;
        self.spotlight.handle_spotlight_command(
            &mut self.d2d,
            Some(hwnd),
            mode,
            config,
            registry,
            self.last_tick_ms,
            cursor,
            |h| filter_overlay_hwnd_from(d3d_ref, h),
            |h| borders_ref.border_hwnd_for(h),
        )?;
        Ok(())
    }

    fn handle_foreground_toggle_spotlight(
        &mut self,
        fg_hwnd: Option<HwndId>,
        config: &AppConfig,
        registry: &mut WindowStateRegistry,
    ) -> Win32Result<()> {
        let cursor = HoverOpacityAnimator::get_cursor_screen_pos();
        let d3d_ref = &self.d3d_filters;
        let borders_ref = &self.borders;
        self.spotlight.handle_spotlight_command(
            &mut self.d2d,
            fg_hwnd,
            ToggleOrSet::Toggle,
            config,
            registry,
            self.last_tick_ms,
            cursor,
            |h| filter_overlay_hwnd_from(d3d_ref, h),
            |h| borders_ref.border_hwnd_for(h),
        )?;
        Ok(())
    }

    fn handle_anchor_toggle(
        &mut self,
        hwnd: HwndId,
        config: &AppConfig,
        registry: &mut WindowStateRegistry,
    ) -> Win32Result<()> {
        let enabled = self.anchors.toggle_manual_anchor(hwnd);
        registry.set_manual_anchor(hwnd, enabled)?;
        self.anchors.refresh_layout(
            &mut self.d2d,
            None,
            self.excluded_pid,
            config,
            &self.compiled_rules,
        )?;
        Ok(())
    }

    fn handle_batch_macro(
        &mut self,
        action: BatchMacroAction,
        config: &AppConfig,
        registry: &mut WindowStateRegistry,
    ) -> Win32Result<()> {
        self.last_config = config.clone();
        match action {
            BatchMacroAction::ShrinkAll => {
                self.pip.shrink_all_non_minimized(
                    &mut self.d2d,
                    None,
                    self.excluded_pid,
                    config,
                    &self.compiled_rules,
                    registry,
                )?;
                for target_hwnd in self.pip.active_target_hwnds() {
                    let is_min = self
                        .pip
                        .pip_session_snapshot(target_hwnd)
                        .is_some_and(|s| s.minimized_to_anchor);
                    self.anchors.set_pip_anchor_state(target_hwnd, true, is_min);
                }
                self.sync_all_managed_borders(config, registry);
                self.sync_all_active_filters(config, registry);
                if config.anchors.auto_enabled || self.anchors.active_anchor_count() > 0 {
                    let _ = self.anchors.refresh_layout(
                        &mut self.d2d,
                        None,
                        self.excluded_pid,
                        config,
                        &self.compiled_rules,
                    );
                }
            }
            BatchMacroAction::MinimizeAllPip => {
                self.auto_move.cancel_all_pip();
                self.pip.minimize_all_pip_to_anchors(&mut self.anchors)?;
                self.anchors.refresh_layout(
                    &mut self.d2d,
                    None,
                    self.excluded_pid,
                    config,
                    &self.compiled_rules,
                )?;
            }
            BatchMacroAction::ExitAllPip => {
                let _ = self.crop.cancel_active(registry);
                self.interact.shutdown_all();
                self.auto_move.cancel_all_pip();
                self.pip.exit_all_pip(registry, Some(&mut self.anchors))?;
                self.sync_all_managed_borders(config, registry);
                self.sync_all_active_filters(config, registry);
                if config.anchors.auto_enabled || self.anchors.active_anchor_count() > 0 {
                    let _ = self.anchors.refresh_layout(
                        &mut self.d2d,
                        None,
                        self.excluded_pid,
                        config,
                        &self.compiled_rules,
                    );
                }
            }
            BatchMacroAction::UntopAll => {
                self.borders.shutdown_all();
                for hwnd in self.acrylic.active_target_hwnds() {
                    self.acrylic.sync_z_order_behind_target(hwnd);
                }
            }
            BatchMacroAction::ToggleAnchors => {
                let resumed = self.anchors.toggle_global_anchors_macro();
                if resumed {
                    self.anchors.refresh_layout(
                        &mut self.d2d,
                        None,
                        self.excluded_pid,
                        config,
                        &self.compiled_rules,
                    )?;
                } else {
                    self.auto_move.cancel_all_anchors();
                }
            }
            BatchMacroAction::ToggleDesktopSpotlight => {
                let cursor = HoverOpacityAnimator::get_cursor_screen_pos();
                let d3d_ref = &self.d3d_filters;
                let borders_ref = &self.borders;
                self.spotlight.toggle_desktop_spotlight(
                    &mut self.d2d,
                    self.last_tick_ms,
                    cursor,
                    config,
                    registry,
                    |h| filter_overlay_hwnd_from(d3d_ref, h),
                    |h| borders_ref.border_hwnd_for(h),
                )?;
            }
            BatchMacroAction::TriggerSpotlightPulse => {
                let cursor = HoverOpacityAnimator::get_cursor_screen_pos();
                let d3d_ref = &self.d3d_filters;
                let borders_ref = &self.borders;
                self.spotlight.trigger_pulse(
                    &mut self.d2d,
                    self.last_tick_ms,
                    cursor,
                    config,
                    registry,
                    |h| filter_overlay_hwnd_from(d3d_ref, h),
                    |h| borders_ref.border_hwnd_for(h),
                )?;
            }
            BatchMacroAction::ToggleAutoDimInactive => {
                let d3d_ref = &self.d3d_filters;
                let borders_ref = &self.borders;
                self.spotlight.on_config_updated(
                    &mut self.d2d,
                    self.last_tick_ms,
                    config,
                    registry,
                    |h| filter_overlay_hwnd_from(d3d_ref, h),
                    |h| borders_ref.border_hwnd_for(h),
                );
            }
        }
        Ok(())
    }

    fn fill_overlay_stats(&self, stats: &mut KernelStats) {
        stats.pip_window_count = self.pip.active_pip_count();
        stats.anchor_count = self.anchors.active_anchor_count().max(stats.anchor_count);
        let shader_count = self
            .d3d_filters
            .as_ref()
            .map_or(0, |(_, filters)| filters.active_filter_count());
        stats.filter_overlay_count = shader_count + self.acrylic.active_count();
        stats.spotlight_active = self.spotlight.is_any_active();
        stats.spotlight_count = self.spotlight.active_surface_count();
    }

    fn query_gpu_adapter(&self) -> Option<GpuAdapterInfo> {
        if let Some((ctx, _)) = self.d3d_filters.as_ref() {
            return Some(ctx.adapter_info().clone());
        }
        if let Some(cached) = self.cached_gpu_info.borrow().clone() {
            return Some(cached);
        }
        let probed = probe_primary_gpu_adapter_info();
        if let Some(ref info) = probed {
            *self.cached_gpu_info.borrow_mut() = Some(info.clone());
        }
        probed
    }

    fn shutdown_all(&mut self, registry: &mut WindowStateRegistry) {
        self.auto_move.clear();
        self.wheel_adjust.shutdown_all();
        self.pending_window_actions.clear();
        self.toolbar.shutdown_all();
        self.crop.shutdown_all(registry);
        self.interact.shutdown_all();
        self.pip.shutdown_all(registry);
        self.anchors.shutdown_all();
        self.spotlight.shutdown_all(registry);
        self.acrylic.shutdown_all(registry);
        if let Some((_, ref mut filters)) = self.d3d_filters {
            filters.shutdown_all(registry);
        }
        self.d3d_filters = None;
        self.d3d_init_attempted = false;
        self.pending_paper_warmth_override = None;
        self.borders.shutdown_all();
    }
}
