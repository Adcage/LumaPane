//! Non-activating top hover toolbar overlay (`LumaPane.HoverToolbar`) and interactive secondary
//! sub-panels (`LumaPane.HoverToolbarSubPanel`).
//!
//! Enforces zero foreground focus theft (`WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE |
//! WS_EX_TOPMOST` and `WM_MOUSEACTIVATE -> MA_NOACTIVATE`), three title-bar trigger modes
//! (`TopEdgeClick`, `CenterArrow`, and `MinimizeButton`), resize-border-tolerant top-edge probing,
//! click-through ghost-window rescue, four frosted palettes (`System`, `Dark`, `Light`, live Windows
//! `Accent`), customizable pull-down cue opacity & chevron color, Direct2D vector icons, and
//! interactive secondary controls for `Opacity`, `Pip`, `Filters`, and `Spotlight`.

use lumapane_core::{
    AppConfig, CompiledAppRules, HwndId, RectI32, ToolbarButtonId,
};
use lumapane_win32::{
    get_dpi_for_hwnd, get_extended_frame_bounds, is_window_maximized,
    scale_dip_to_px, Win32Error, Win32Result,
    WindowStateRegistry,
};
use tracing::debug;
use windows::Win32::Foundation::POINT;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, HWND_TOPMOST,
};

use crate::d2d::D2dContext;
use crate::layered_hwnd::{
    LayeredSurfaceWindow, OverlayCursorKind,
};


mod interaction;
mod layout;
mod probe;
mod render_capsule;
mod render_subpanel;
mod surface;
mod types;

pub(crate) use surface::render_tooltip_pill;
pub use probe::{compute_center_arrow_hotzone, compute_top_edge_hotzone, compute_trigger_hotzone};
pub use types::{
    FilterSubPanelItem, OverlayFeatureFlags, PipSubPanelItem, SpotlightSubPanelItem,
    ToolbarCommand, ToolbarSubPanelKind, ToolbarTargetState, TOOLBAR_GRACE_PERIOD_MS,
    TOOLTIP_HOVER_DELAY_MS, TOP_EDGE_OUTER_RESIZE_DIP,
};

use layout::{compute_capsule_layout, compute_clickable_cue_rect, compute_subpanel_layout};
use probe::{
    collect_candidate_targets, collect_visible_buttons, is_eligible_toolbar_target,
    query_work_rect_for_target,
};
use types::{
    resolve_toolbar_theme_live, uses_clickable_top_edge_cue, CapsuleLayout, CueRenderCacheKey,
    MainCapsuleCacheKey, SliderDragKind, SubPanelCacheKey, SubPanelControls,
    SubPanelDiscreteControl, SubPanelLayout, MODULE_NAME, SAFE_BRIDGE_MARGIN_DIP,
    TOP_EDGE_CAPSULE_GAP_DIP,
};

/// Non-activating top hover toolbar overlay and interactive secondary sub-panel controller.
#[derive(Default)]
pub struct HoverToolbarOverlay {
    toolbar_window: Option<LayeredSurfaceWindow>,
    subpanel_window: Option<LayeredSurfaceWindow>,
    trigger_indicator_window: Option<LayeredSurfaceWindow>,
    tooltip_window: Option<LayeredSurfaceWindow>,
    excluded_pid: Option<u32>,
    compiled_rules: Option<CompiledAppRules>,
    dwell_target: Option<HwndId>,
    dwell_started_ms: Option<u64>,
    indicator_screen_rect: Option<RectI32>,
    cue_target: Option<HwndId>,
    cue_anchor_offset_x: Option<i32>,
    cue_display_x: Option<f32>,
    cue_last_tick_ms: Option<u64>,
    cue_leave_started_ms: Option<u64>,
    cue_pressed: bool,
    cue_hovered: bool,
    last_cue_key: Option<CueRenderCacheKey>,
    active_target: Option<HwndId>,
    expanded: bool,
    expanded_anchor_offset_x: Option<i32>,
    expanded_trigger_rect: Option<RectI32>,
    leave_started_ms: Option<u64>,
    active_subpanel: Option<ToolbarSubPanelKind>,
    subpanel_grace_started_ms: Option<u64>,
    capsule_layout: Option<CapsuleLayout>,
    subpanel_layout: Option<SubPanelLayout>,
    last_capsule_key: Option<MainCapsuleCacheKey>,
    last_subpanel_key: Option<SubPanelCacheKey>,
    last_overlay_flags: OverlayFeatureFlags,
    pressed_toolbar_button: Option<ToolbarButtonId>,
    pressed_subpanel_control: Option<SubPanelDiscreteControl>,
    active_drag: Option<SliderDragKind>,
    last_drag_opacity_percent: Option<u8>,
    last_drag_u8: Option<u8>,
    last_drag_u32: Option<u32>,
    tooltip_hover_button: Option<ToolbarButtonId>,
    tooltip_hover_started_ms: Option<u64>,
    tooltip_visible_text: Option<String>,
    tooltip_screen_rect: Option<RectI32>,
    capsule_redraws: u64,
    subpanel_redraws: u64,
}

impl HoverToolbarOverlay {
    /// Creates a new collapsed hover toolbar overlay controller with no allocated Win32 surfaces.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Configures process exclusion and compiled app rules used when probing unfocused windows
    /// beneath the cursor so LumaPane's own Settings window and blacklisted apps are skipped.
    pub fn set_rules_filter(
        &mut self,
        excluded_pid: Option<u32>,
        compiled_rules: Option<CompiledAppRules>,
    ) {
        self.excluded_pid = excluded_pid;
        self.compiled_rules = compiled_rules;
    }

    /// Returns `true` when hover toolbar periodic polling should run.
    #[must_use]
    pub fn needs_periodic_tick(&self, config: &AppConfig) -> bool {
        config.hover_toolbar.enabled && config.hover_toolbar.buttons.iter().any(|b| b.visible)
    }

    /// Returns `true` when the clickable top-edge pull-down cue is visible and needs smooth ~60 FPS
    /// (`16ms`) pointer gliding along the window's top edge.
    #[must_use]
    pub fn needs_high_freq_tick(&self) -> bool {
        self.is_clickable_cue_visible()
    }

    /// Queries the current physical screen cursor position via `GetCursorPos` and advances toolbar state.
    #[allow(clippy::too_many_arguments)]
    pub fn tick(
        &mut self,
        d2d: &mut D2dContext,
        now_ms: u64,
        foreground_hwnd: Option<HwndId>,
        fullscreen_paused: bool,
        config: &AppConfig,
        registry: &WindowStateRegistry,
        extra_state_fn: impl FnMut(HwndId) -> OverlayFeatureFlags,
    ) -> Win32Result<Vec<ToolbarCommand>> {
        let mut pt = POINT::default();
        unsafe { GetCursorPos(&mut pt) }.map_err(|source| Win32Error::WinApi {
            context: "GetCursorPos",
            source,
        })?;
        let left_button_down =
            (unsafe { GetAsyncKeyState(i32::from(VK_LBUTTON.0)) } as u16 & 0x8000) != 0;

        self.tick_with_cursor_and_buttons(
            d2d,
            now_ms,
            (pt.x, pt.y),
            left_button_down,
            foreground_hwnd,
            fullscreen_paused,
            config,
            registry,
            extra_state_fn,
        )
    }

    /// Advances hover dwell, rendering, sub-panels, and input dispatch for an explicit screen cursor position.
    #[allow(clippy::too_many_arguments)]
    pub fn tick_with_cursor(
        &mut self,
        d2d: &mut D2dContext,
        now_ms: u64,
        cursor_screen: (i32, i32),
        foreground_hwnd: Option<HwndId>,
        fullscreen_paused: bool,
        config: &AppConfig,
        registry: &WindowStateRegistry,
        extra_state_fn: impl FnMut(HwndId) -> OverlayFeatureFlags,
    ) -> Win32Result<Vec<ToolbarCommand>> {
        self.tick_with_cursor_and_buttons(
            d2d,
            now_ms,
            cursor_screen,
            false,
            foreground_hwnd,
            fullscreen_paused,
            config,
            registry,
            extra_state_fn,
        )
    }

    /// Advances hover dwell, clickable pull-down cue, rendering, sub-panels, and input dispatch
    /// for an explicit screen cursor position and primary mouse-button state.
    #[allow(clippy::too_many_arguments)]
    pub fn tick_with_cursor_and_buttons(
        &mut self,
        d2d: &mut D2dContext,
        now_ms: u64,
        cursor_screen: (i32, i32),
        left_button_down: bool,
        foreground_hwnd: Option<HwndId>,
        fullscreen_paused: bool,
        config: &AppConfig,
        registry: &WindowStateRegistry,
        mut extra_state_fn: impl FnMut(HwndId) -> OverlayFeatureFlags,
    ) -> Win32Result<Vec<ToolbarCommand>> {
        let visible_buttons = collect_visible_buttons(config);
        if !config.hover_toolbar.enabled || fullscreen_paused || visible_buttons.is_empty() {
            self.hide_all()?;
            return Ok(Vec::new());
        }

        if !uses_clickable_top_edge_cue(config.hover_toolbar.trigger_mode)
            && self.cue_target.is_some()
        {
            self.clear_clickable_cue_state();
            let _ = self.hide_trigger_indicator_handle();
        }

        let candidates = collect_candidate_targets(
            cursor_screen,
            config.hover_toolbar.trigger_mode,
            self.active_target,
            self.cue_target,
            foreground_hwnd,
            self.excluded_pid,
            self.compiled_rules.as_ref(),
            registry,
        );
        if candidates.is_empty() {
            self.hide_all()?;
            return Ok(Vec::new());
        }

        // If already expanded on a valid candidate target, process input events and hysteresis first.
        if self.expanded {
            if let Some(target_hwnd) = self.active_target {
                if candidates.contains(&target_hwnd) && is_eligible_toolbar_target(target_hwnd) {
                    let overlay_flags = extra_state_fn(target_hwnd);
                    self.last_overlay_flags = overlay_flags;
                    let mut live_state = ToolbarTargetState::from_registry_and_overlays(
                        target_hwnd,
                        config,
                        registry,
                        overlay_flags,
                    );

                    let commands = self.drain_and_dispatch_inputs(target_hwnd, &mut live_state);

                    let trigger_zone = match compute_trigger_hotzone(
                        target_hwnd,
                        config.hover_toolbar.trigger_mode,
                    ) {
                        Ok(zone) => zone,
                        Err(Win32Error::InvalidWindow(_)) => {
                            self.hide_all()?;
                            return Ok(commands);
                        }
                        Err(err) => return Err(err),
                    };

                    let safe_trigger_zone =
                        if uses_clickable_top_edge_cue(config.hover_toolbar.trigger_mode) {
                            self.expanded_trigger_rect.unwrap_or(trigger_zone)
                        } else {
                            trigger_zone
                        };

                    let dpi = get_dpi_for_hwnd(target_hwnd);
                    let bridge_pad = scale_dip_to_px(SAFE_BRIDGE_MARGIN_DIP, dpi).max(1);
                    let in_safe = self.is_cursor_in_safe_envelope(
                        cursor_screen,
                        safe_trigger_zone,
                        bridge_pad,
                    );

                    if in_safe {
                        self.leave_started_ms = None;
                    } else {
                        let leave_start = *self.leave_started_ms.get_or_insert(now_ms);
                        if now_ms.saturating_sub(leave_start) >= TOOLBAR_GRACE_PERIOD_MS {
                            self.hide_all()?;
                            // Check if cursor immediately landed inside another candidate's trigger zone.
                            self.evaluate_collapsed_trigger(
                                d2d,
                                now_ms,
                                cursor_screen,
                                left_button_down,
                                &candidates,
                                &visible_buttons,
                                config,
                                registry,
                                &mut extra_state_fn,
                            )?;
                            return Ok(commands);
                        }
                    }

                    self.sync_expanded_surfaces(
                        d2d,
                        now_ms,
                        cursor_screen,
                        target_hwnd,
                        trigger_zone,
                        &visible_buttons,
                        &live_state,
                        config,
                    )?;
                    return Ok(commands);
                }
            }

            // Active target disappeared or left the candidate set.
            self.hide_all()?;
        }

        // Handle active clickable pull-down cue state (`TopEdgeClick` and `CenterArrow` modes).
        if uses_clickable_top_edge_cue(config.hover_toolbar.trigger_mode) {
            if let Some(cue_hwnd) = self.cue_target {
                if candidates.contains(&cue_hwnd) && is_eligible_toolbar_target(cue_hwnd) {
                    let mut cue_commands = Vec::new();
                    if self.advance_clickable_cue(
                        d2d,
                        now_ms,
                        cursor_screen,
                        left_button_down,
                        cue_hwnd,
                        &candidates,
                        &visible_buttons,
                        config,
                        registry,
                        &mut extra_state_fn,
                        &mut cue_commands,
                    )? {
                        return Ok(cue_commands);
                    }
                } else {
                    self.clear_clickable_cue_state();
                    let _ = self.hide_trigger_indicator_handle();
                }
            }
        }

        self.evaluate_collapsed_trigger(
            d2d,
            now_ms,
            cursor_screen,
            left_button_down,
            &candidates,
            &visible_buttons,
            config,
            registry,
            &mut extra_state_fn,
        )?;

        Ok(Vec::new())
    }

    /// Repositions open capsule and sub-panel surfaces on target window movement or hides if minimized/hidden.
    pub fn on_target_location_changed(
        &mut self,
        d2d: &mut D2dContext,
        hwnd: HwndId,
        config: &AppConfig,
        registry: &WindowStateRegistry,
    ) -> Win32Result<()> {
        self.on_target_location_changed_with_flags(
            d2d,
            hwnd,
            config,
            registry,
            self.last_overlay_flags,
        )
    }

    /// Repositions open capsule and sub-panel surfaces on target window movement using explicit [`OverlayFeatureFlags`].
    pub fn on_target_location_changed_with_flags(
        &mut self,
        d2d: &mut D2dContext,
        hwnd: HwndId,
        config: &AppConfig,
        registry: &WindowStateRegistry,
        extra_state: OverlayFeatureFlags,
    ) -> Win32Result<()> {
        if !self.expanded {
            if self.cue_target == Some(hwnd) {
                return self.hide_all();
            }
            return Ok(());
        }
        if self.active_target != Some(hwnd) {
            return Ok(());
        }

        self.last_overlay_flags = extra_state;
        let visible_buttons = collect_visible_buttons(config);
        if !config.hover_toolbar.enabled
            || visible_buttons.is_empty()
            || !is_eligible_toolbar_target(hwnd)
        {
            return self.hide_all();
        }

        let target_bounds = match get_extended_frame_bounds(hwnd) {
            Ok(bounds) => bounds,
            Err(Win32Error::InvalidWindow(_)) => return self.hide_all(),
            Err(err) => return Err(err),
        };
        let trigger_zone = match compute_trigger_hotzone(hwnd, config.hover_toolbar.trigger_mode) {
            Ok(zone) => zone,
            Err(Win32Error::InvalidWindow(_)) => return self.hide_all(),
            Err(err) => return Err(err),
        };

        let live_state = ToolbarTargetState::from_registry_and_overlays(
            hwnd,
            config,
            registry,
            self.last_overlay_flags,
        );

        let dpi = get_dpi_for_hwnd(hwnd);
        let work_rect = query_work_rect_for_target(hwnd);
        let top_edge_anchor = if uses_clickable_top_edge_cue(config.hover_toolbar.trigger_mode) {
            let offset_x = self
                .expanded_anchor_offset_x
                .unwrap_or(target_bounds.width() / 2);
            let anchor_cx = target_bounds.left.saturating_add(offset_x);
            let cue_rect = compute_clickable_cue_rect(
                target_bounds,
                trigger_zone,
                work_rect,
                anchor_cx,
                is_window_maximized(hwnd),
                dpi,
            );
            self.expanded_trigger_rect = Some(cue_rect);
            Some((
                cue_rect.left.saturating_add(cue_rect.width() / 2),
                cue_rect
                    .bottom
                    .saturating_add(scale_dip_to_px(TOP_EDGE_CAPSULE_GAP_DIP, dpi).max(2)),
            ))
        } else {
            None
        };
        let next_capsule = compute_capsule_layout(
            target_bounds,
            trigger_zone,
            work_rect,
            dpi,
            config.hover_toolbar.trigger_mode,
            top_edge_anchor,
            &visible_buttons,
        );

        let resolved_theme = resolve_toolbar_theme_live(config.hover_toolbar.theme);
        let has_capsule_surface_size = self
            .toolbar_window
            .as_ref()
            .and_then(LayeredSurfaceWindow::size_px)
            == Some(next_capsule.size);
        let same_capsule_bitmap = has_capsule_surface_size
            && self.last_capsule_key.as_ref().is_some_and(|prev| {
                prev.dpi == dpi
                    && prev.size == next_capsule.size
                    && prev.theme == resolved_theme
                    && prev.opacity_percent == live_state.opacity_percent
                    && prev.buttons.len() == visible_buttons.len()
                    && prev.buttons.iter().zip(visible_buttons.iter()).all(
                        |(&(prev_id, prev_active), &cur_id)| {
                            prev_id == cur_id && prev_active == live_state.is_button_active(cur_id)
                        },
                    )
            });

        if same_capsule_bitmap {
            if let Some(win) = self.toolbar_window.as_mut() {
                win.move_without_redraw(
                    next_capsule.screen_rect.left,
                    next_capsule.screen_rect.top,
                    Some(HWND_TOPMOST),
                    true,
                )?;
            }
            self.capsule_layout = Some(next_capsule.clone());
        } else {
            self.commit_capsule_surface(
                d2d,
                &next_capsule,
                config.hover_toolbar.theme,
                &live_state,
                None,
            )?;
        }

        if let Some(kind) = self.active_subpanel {
            if let Some(anchor_slot) = next_capsule.button_slot(kind.anchor_button()) {
                let next_sub = compute_subpanel_layout(
                    kind,
                    next_capsule.screen_rect,
                    anchor_slot.screen_rect,
                    work_rect,
                    dpi,
                );
                let has_sub_surface_size = self
                    .subpanel_window
                    .as_ref()
                    .and_then(LayeredSurfaceWindow::size_px)
                    == Some(next_sub.size);
                let same_sub_bitmap = has_sub_surface_size
                    && self.last_subpanel_key.as_ref().is_some_and(|prev| {
                        prev.dpi == dpi
                            && prev.size == next_sub.size
                            && prev.theme == resolved_theme
                            && prev.kind == kind
                            && prev.opacity_percent == live_state.opacity_percent
                            && prev.click_through == live_state.click_through
                            && prev.pip_interact == live_state.pip_interact
                            && prev.pip_hide_original == live_state.pip_hide_original
                            && prev.shader_effects == live_state.shader_effects
                            && prev.acrylic_active == live_state.acrylic_active
                            && prev.paper_warmth == live_state.paper_warmth
                            && prev.acrylic_opacity_percent == live_state.acrylic_opacity_percent
                            && prev.acrylic_blur_radius == live_state.acrylic_blur_radius
                            && prev.spotlight_scope == live_state.spotlight_scope
                            && prev.spotlight_shape == live_state.spotlight_shape
                            && prev.spotlight_circle_radius_px == live_state.spotlight_circle_radius_px
                            && prev.spotlight_dim_opacity_percent
                                == live_state.spotlight_dim_opacity_percent
                    });

                if same_sub_bitmap {
                    if let Some(sub_win) = self.subpanel_window.as_mut() {
                        sub_win.move_without_redraw(
                            next_sub.screen_rect.left,
                            next_sub.screen_rect.top,
                            Some(HWND_TOPMOST),
                            true,
                        )?;
                    }
                    self.subpanel_layout = Some(next_sub);
                } else {
                    self.commit_subpanel_surface(
                        d2d,
                        &next_sub,
                        config.hover_toolbar.theme,
                        &live_state,
                        None,
                    )?;
                }
            } else {
                self.hide_subpanel_only()?;
            }
        }

        Ok(())
    }

    /// Collapses and hides the toolbar when its tracked target window is destroyed.
    pub fn on_target_destroyed(&mut self, hwnd: HwndId) {
        if self.active_target == Some(hwnd)
            || self.dwell_target == Some(hwnd)
            || self.cue_target == Some(hwnd)
        {
            let _ = self.hide_all();
        }
    }

    fn clear_clickable_cue_state(&mut self) {
        self.cue_target = None;
        self.cue_anchor_offset_x = None;
        self.cue_display_x = None;
        self.cue_last_tick_ms = None;
        self.cue_leave_started_ms = None;
        self.cue_pressed = false;
        self.cue_hovered = false;
        self.indicator_screen_rect = None;
        self.last_cue_key = None;
        if let Some(cue_win) = self.trigger_indicator_window.as_ref() {
            let _ = cue_win.drain_input_events();
        }
    }

    /// Collapses active state and hides both main capsule and secondary sub-panel windows.
    pub fn hide_all(&mut self) -> Win32Result<()> {
        self.dwell_target = None;
        self.dwell_started_ms = None;
        self.clear_clickable_cue_state();
        self.active_target = None;
        self.expanded = false;
        self.expanded_anchor_offset_x = None;
        self.expanded_trigger_rect = None;
        self.leave_started_ms = None;
        self.active_subpanel = None;
        self.subpanel_grace_started_ms = None;
        self.capsule_layout = None;
        self.subpanel_layout = None;
        self.pressed_toolbar_button = None;
        self.pressed_subpanel_control = None;
        self.active_drag = None;
        self.last_drag_opacity_percent = None;
        self.last_drag_u8 = None;
        self.last_drag_u32 = None;
        self.last_overlay_flags = OverlayFeatureFlags::default();
        self.clear_tooltip_state();

        if let Some(win) = self.toolbar_window.as_ref() {
            let _ = win.drain_input_events();
        }
        if let Some(sub) = self.subpanel_window.as_ref() {
            sub.end_mouse_capture();
            let _ = sub.drain_input_events();
        }

        let cue_res = self.hide_trigger_indicator_handle();
        let tip_res = self.hide_tooltip_handle();
        let sub_res = self.hide_subpanel_window_handle();
        let main_res = self.hide_main_window_handle();
        cue_res?;
        tip_res?;
        sub_res?;
        main_res
    }

    /// Destroys owned Win32 layered windows and releases all cached state.
    pub fn shutdown_all(&mut self) {
        let _ = self.hide_all();
        self.last_capsule_key = None;
        self.last_subpanel_key = None;
        self.last_cue_key = None;
        self.toolbar_window = None;
        self.subpanel_window = None;
        self.trigger_indicator_window = None;
        self.tooltip_window = None;
        debug!(
            module = MODULE_NAME,
            action = "shutdown_hover_toolbar",
            "Destroyed hover toolbar and sub-panel layered windows"
        );
    }

    /// Returns the owned `LumaPane.HoverToolbar` window handle, if created.
    #[must_use]
    pub fn toolbar_hwnd(&self) -> Option<HwndId> {
        self.toolbar_window
            .as_ref()
            .map(LayeredSurfaceWindow::hwnd_id)
    }

    /// Returns the owned `LumaPane.HoverToolbarSubPanel` window handle, if created.
    #[must_use]
    pub fn subpanel_hwnd(&self) -> Option<HwndId> {
        self.subpanel_window
            .as_ref()
            .map(LayeredSurfaceWindow::hwnd_id)
    }

    /// Returns the owned `LumaPane.HoverToolbarCue` window handle, if created.
    #[must_use]
    pub fn cue_hwnd(&self) -> Option<HwndId> {
        self.trigger_indicator_window
            .as_ref()
            .map(LayeredSurfaceWindow::hwnd_id)
    }

    /// Returns `true` when the clickable `TopEdgeClick` pull-down cue block is currently visible.
    #[must_use]
    pub fn is_clickable_cue_visible(&self) -> bool {
        !self.expanded && self.cue_target.is_some() && self.indicator_screen_rect.is_some()
    }

    /// Returns the target window handle tracked by the active clickable pull-down cue, if any.
    #[must_use]
    pub fn cue_target_hwnd(&self) -> Option<HwndId> {
        if self.expanded {
            None
        } else {
            self.cue_target
        }
    }

    /// Returns the active Win32 cursor shape configured on the pull-down cue window, if created.
    #[must_use]
    pub fn cue_cursor_kind(&self) -> Option<OverlayCursorKind> {
        self.trigger_indicator_window
            .as_ref()
            .map(LayeredSurfaceWindow::cursor)
    }

    /// Returns the currently expanded target window handle, if expanded.
    #[must_use]
    pub fn active_target_hwnd(&self) -> Option<HwndId> {
        if self.expanded {
            self.active_target
        } else {
            None
        }
    }

    /// Returns `true` when the main toolbar capsule is currently expanded.
    #[must_use]
    pub fn is_expanded(&self) -> bool {
        self.expanded
    }

    /// Returns the currently open secondary sub-panel kind, if any.
    #[must_use]
    pub fn active_subpanel_kind(&self) -> Option<ToolbarSubPanelKind> {
        if self.expanded {
            self.active_subpanel
        } else {
            None
        }
    }

    /// Returns the current screen-space bounding rectangle of the main capsule when expanded.
    #[must_use]
    pub fn capsule_screen_rect(&self) -> Option<RectI32> {
        if !self.expanded {
            return None;
        }
        self.capsule_layout.as_ref().map(|l| l.screen_rect)
    }

    /// Returns the screen-space bounding rectangle of `button` when expanded and visible.
    #[must_use]
    pub fn button_screen_rect(&self, button: ToolbarButtonId) -> Option<RectI32> {
        if !self.expanded {
            return None;
        }
        self.capsule_layout
            .as_ref()?
            .button_slot(button)
            .map(|slot| slot.screen_rect)
    }

    /// Returns the screen-space bounding rectangle of the active secondary sub-panel, if open.
    #[must_use]
    pub fn subpanel_screen_rect(&self) -> Option<RectI32> {
        if !self.expanded || self.active_subpanel.is_none() {
            return None;
        }
        self.subpanel_layout.as_ref().map(|l| l.screen_rect)
    }

    /// Returns the screen-space slider track rectangle of the active sub-panel (`Opacity`, `Filters`, or `Spotlight` radius).
    #[must_use]
    pub fn subpanel_slider_track_screen_rect(&self) -> Option<RectI32> {
        if !self.expanded || self.active_subpanel.is_none() {
            return None;
        }
        let layout = self.subpanel_layout.as_ref()?;
        let track_client = layout.slider_track_client()?;
        Some(layout.to_screen(track_client))
    }

    /// Returns the screen-space dim opacity slider track rectangle when the `Spotlight` sub-panel is open.
    #[must_use]
    pub fn subpanel_spotlight_dim_track_screen_rect(&self) -> Option<RectI32> {
        if !self.expanded || self.active_subpanel != Some(ToolbarSubPanelKind::Spotlight) {
            return None;
        }
        let layout = self.subpanel_layout.as_ref()?;
        match &layout.controls {
            SubPanelControls::Spotlight {
                dim_track_client, ..
            } => Some(layout.to_screen(*dim_track_client)),
            _ => None,
        }
    }

    /// Returns the screen-space `"点击穿透"` checkbox row rectangle when the `Opacity` sub-panel is open.
    #[must_use]
    pub fn subpanel_opacity_checkbox_screen_rect(&self) -> Option<RectI32> {
        if !self.expanded || self.active_subpanel != Some(ToolbarSubPanelKind::Opacity) {
            return None;
        }
        let layout = self.subpanel_layout.as_ref()?;
        match &layout.controls {
            SubPanelControls::Opacity {
                checkbox_row_client,
                ..
            } => Some(layout.to_screen(*checkbox_row_client)),
            _ => None,
        }
    }

    /// Returns the screen-space clickable row rectangle for `item` when the `Pip` sub-panel is open.
    #[must_use]
    pub fn subpanel_pip_item_screen_rect(&self, item: PipSubPanelItem) -> Option<RectI32> {
        if !self.expanded || self.active_subpanel != Some(ToolbarSubPanelKind::Pip) {
            return None;
        }
        let layout = self.subpanel_layout.as_ref()?;
        match &layout.controls {
            SubPanelControls::Pip {
                crop_row_client,
                interact_row_client,
                hide_orig_row_client,
            } => {
                let client = match item {
                    PipSubPanelItem::StartCrop => *crop_row_client,
                    PipSubPanelItem::ToggleInteract => *interact_row_client,
                    PipSubPanelItem::ToggleHideOriginal => *hide_orig_row_client,
                };
                Some(layout.to_screen(client))
            }
            _ => None,
        }
    }

    /// Returns the screen-space clickable chip/row rectangle for `item` when the `Filters` sub-panel is open.
    #[must_use]
    pub fn subpanel_filter_item_screen_rect(&self, item: FilterSubPanelItem) -> Option<RectI32> {
        if !self.expanded || self.active_subpanel != Some(ToolbarSubPanelKind::Filters) {
            return None;
        }
        let layout = self.subpanel_layout.as_ref()?;
        match &layout.controls {
            SubPanelControls::Filters {
                smart_dark_chip,
                monochrome_chip,
                paper_tint_chip,
                dimmer_chip,
                acrylic_row,
                ..
            } => {
                let client = match item {
                    FilterSubPanelItem::SmartDark => *smart_dark_chip,
                    FilterSubPanelItem::Monochrome => *monochrome_chip,
                    FilterSubPanelItem::PaperTint => *paper_tint_chip,
                    FilterSubPanelItem::Dimmer => *dimmer_chip,
                    FilterSubPanelItem::Acrylic => *acrylic_row,
                };
                Some(layout.to_screen(client))
            }
            _ => None,
        }
    }

    /// Returns the screen-space clickable button rectangle for `item` when the `Spotlight` sub-panel is open.
    #[must_use]
    pub fn subpanel_spotlight_item_screen_rect(
        &self,
        item: SpotlightSubPanelItem,
    ) -> Option<RectI32> {
        if !self.expanded || self.active_subpanel != Some(ToolbarSubPanelKind::Spotlight) {
            return None;
        }
        let layout = self.subpanel_layout.as_ref()?;
        match &layout.controls {
            SubPanelControls::Spotlight {
                scope_window_chip,
                scope_desktop_chip,
                shape_circle_chip,
                shape_ruler_chip,
                shape_cutout_chip,
                ..
            } => {
                let client = match item {
                    SpotlightSubPanelItem::ScopeWindow => *scope_window_chip,
                    SpotlightSubPanelItem::ScopeDesktop => *scope_desktop_chip,
                    SpotlightSubPanelItem::ShapeCircle => *shape_circle_chip,
                    SpotlightSubPanelItem::ShapeReadingRuler => *shape_ruler_chip,
                    SpotlightSubPanelItem::ShapeWindowCutout => *shape_cutout_chip,
                };
                Some(layout.to_screen(client))
            }
            _ => None,
        }
    }

    /// Returns the cumulative number of Direct2D redraws performed on the main capsule surface.
    #[must_use]
    pub fn capsule_redraw_count(&self) -> u64 {
        self.capsule_redraws
    }

    /// Returns the cumulative number of Direct2D redraws performed on the secondary sub-panel surface.
    #[must_use]
    pub fn subpanel_redraw_count(&self) -> u64 {
        self.subpanel_redraws
    }

    /// Returns the screen-space bounding rectangle of the collapsed `CenterArrow` chevron cue
    /// while hovering the top edge before the full toolbar expands.
    #[must_use]
    pub fn collapsed_indicator_screen_rect(&self) -> Option<RectI32> {
        if self.expanded {
            None
        } else {
            self.indicator_screen_rect
        }
    }

    /// Returns the currently displayed native tooltip text for a hovered toolbar button, if visible.
    #[must_use]
    pub fn active_tooltip_text(&self) -> Option<&str> {
        self.tooltip_visible_text.as_deref()
    }

    /// Returns the screen-space bounding rectangle of the currently visible button tooltip, if any.
    #[must_use]
    pub fn tooltip_screen_rect(&self) -> Option<RectI32> {
        self.tooltip_screen_rect
    }


}

#[cfg(test)]
mod tests;
