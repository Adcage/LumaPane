//! Zero-hook hotkey + mouse wheel continuous parameter adjuster (`LumaPane.WheelAdjust`).
//!
//! Strictly obeys `ARCH001` (zero `WH_MOUSE_LL` / `WH_KEYBOARD_LL`):
//! - Activated by any user-configured `HotkeyAction::Wheel*` global shortcut;
//! - Places a non-activating (`WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE`) capture pad
//!   centered under the cursor with a minimum `1/255` alpha floor so `WM_MOUSEWHEEL` is cleanly
//!   consumed and never leaks to underlying documents/browsers — even when the visual value bubble
//!   is disabled (`wheel_adjust.show_bubble == false`);
//! - Supports both `Hold` mode (read-only `GetAsyncKeyState` release check on 16ms ticks while
//!   active, 0% CPU when idle) and `Toggle` mode (press again, click, press `Esc`, or idle timeout);
//! - Also renders optional transient feedback pills when scrolling directly over the top-edge
//!   pull-down cue.

use lumapane_core::{
    AppConfig, HwndId, OverlayConfigMutation, RectI32, SpotlightShape, ToolbarTheme,
    WheelAdjustTarget, WheelPrecision, WheelTriggerMode, WindowAction, WindowFilterToggleKind,
    ACRYLIC_OPACITY_MAX_PERCENT, ACRYLIC_OPACITY_MIN_PERCENT, DIMMER_LEVEL_MAX, DIMMER_LEVEL_MIN,
    OPACITY_MAX_PERCENT, OPACITY_MIN_PERCENT, PAPER_WARMTH_MAX, PAPER_WARMTH_MIN,
    SPOTLIGHT_BAND_HEIGHT_MAX_PX, SPOTLIGHT_BAND_HEIGHT_MIN_PX, SPOTLIGHT_CIRCLE_RADIUS_MAX_PX,
    SPOTLIGHT_CIRCLE_RADIUS_MIN_PX, SPOTLIGHT_DIM_OPACITY_MAX_PERCENT,
    SPOTLIGHT_DIM_OPACITY_MIN_PERCENT,
};
use lumapane_win32::{
    alpha_to_percent, get_dpi_for_hwnd, get_monitor_bounds_for_hwnd, get_virtual_screen_bounds,
    is_valid_window, query_system_appearance_cached, scale_dip_to_px, scale_dip_to_px_f32,
    WheelHoldKeySpec, Win32Result, WindowStateRegistry, BASE_DPI,
};
use tracing::debug;
use windows::core::PCWSTR;
use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D_SIZE_F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DCRenderTarget, D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
    DWRITE_TEXT_ALIGNMENT_TRAILING,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_ESCAPE};
use windows::Win32::UI::WindowsAndMessaging::HWND_TOPMOST;

use crate::d2d::{d2d_color_rgba, D2dContext, PixelSize};
use crate::layered_hwnd::{
    LayeredInputEvent, LayeredSurfaceWindow, LayeredWindowOptions, OverlayMouseButton,
};

const MODULE_NAME: &str = "overlay::wheel_adjust";
const WHEEL_CLASS_SUFFIX: &str = "WheelAdjust";
const UI_FONT_FAMILY: &str = "Microsoft YaHei UI";

const PAD_WIDTH_DIP: f32 = 228.0;
const PAD_HEIGHT_DIP: f32 = 128.0;
const BUBBLE_WIDTH_DIP: f32 = 212.0;
const BUBBLE_HEIGHT_DIP: f32 = 52.0;
const BUBBLE_TOP_MARGIN_DIP: f32 = 4.0;
const TRANSIENT_FEEDBACK_DURATION_MS: u64 = 950;
const WHEEL_DELTA_NOTCH: i32 = 120;

const DEFAULT_SPOTLIGHT_RADIUS_PX: u32 = 160;
const DEFAULT_SPOTLIGHT_BAND_HEIGHT_PX: u32 = 110;
const DEFAULT_SPOTLIGHT_DIM_PERCENT: u8 = 58;
const DEFAULT_PAPER_WARMTH: u8 = 55;
const DEFAULT_DIMMER_LEVEL: u8 = 30;
const DEFAULT_ACRYLIC_OPACITY_PERCENT: u8 = 76;

/// Actions emitted by a single [`WheelAdjustOverlay`] tick.
#[derive(Debug, Default)]
pub struct WheelAdjustTickOutcome {
    pub window_actions: Vec<(HwndId, WindowAction)>,
    pub config_mutations: Vec<OverlayConfigMutation>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct WheelBubbleRenderKey {
    show_bubble: bool,
    label: String,
    badge: String,
    value_text: String,
    progress_permille: u16,
    dark_surface: bool,
    accent_rgb: (u8, u8, u8),
    dpi: u32,
}

#[derive(Debug, Clone)]
struct ActiveWheelSession {
    target_hwnd: Option<HwndId>,
    target: WheelAdjustTarget,
    precision: WheelPrecision,
    hold_keys: WheelHoldKeySpec,
    last_activity_ms: u64,
    current_value: u32,
    min_value: u32,
    max_value: u32,
    unit_suffix: &'static str,
    wheel_delta_accum: i32,
    transient_until_ms: Option<u64>,
    is_reading_ruler: bool,
    activated_effect: bool,
}

/// Non-activating wheel-capture pad and optional live HUD value pill.
pub struct WheelAdjustOverlay {
    window: Option<LayeredSurfaceWindow>,
    session: Option<ActiveWheelSession>,
    last_render_key: Option<WheelBubbleRenderKey>,
    last_origin: Option<(i32, i32)>,
    exclude_from_capture: bool,
}

impl Default for WheelAdjustOverlay {
    fn default() -> Self {
        Self::new()
    }
}

impl WheelAdjustOverlay {
    /// Creates an idle [`WheelAdjustOverlay`] without allocating any Win32 window until triggered.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            window: None,
            session: None,
            last_render_key: None,
            last_origin: None,
            exclude_from_capture: false,
        }
    }

    /// Synchronizes `WDA_EXCLUDEFROMCAPTURE` / `WDA_NONE` on future and existing HUD windows.
    pub fn set_exclude_from_capture(&mut self, exclude: bool) {
        self.exclude_from_capture = exclude;
        if let Some(win) = self.window.as_mut() {
            let _ = win.set_exclude_from_capture(exclude);
        }
    }

    /// Returns `true` when either an interactive wheel session or transient feedback pill is active.
    #[must_use]
    pub const fn is_active(&self) -> bool {
        self.session.is_some()
    }

    /// Returns the active interactive target window handle if an interactive session is running.
    #[must_use]
    pub fn active_target_hwnd(&self) -> Option<HwndId> {
        self.session
            .as_ref()
            .filter(|s| s.transient_until_ms.is_none())
            .and_then(|s| s.target_hwnd)
    }

    /// Returns the live HWND of the internal `LumaPane.WheelAdjust` surface, if created.
    #[must_use]
    pub fn overlay_hwnd(&self) -> Option<HwndId> {
        self.window.as_ref().map(LayeredSurfaceWindow::hwnd_id)
    }

    /// Starts or toggles an interactive hotkey + wheel adjustment session.
    #[allow(clippy::too_many_arguments)]
    pub fn trigger_session(
        &mut self,
        d2d: &mut D2dContext,
        now_ms: u64,
        target_hwnd: Option<HwndId>,
        target: WheelAdjustTarget,
        precision: WheelPrecision,
        hold_keys: WheelHoldKeySpec,
        cursor: (i32, i32),
        config: &AppConfig,
        registry: &WindowStateRegistry,
    ) -> Win32Result<()> {
        if let Some(existing) = self.session.as_ref() {
            if existing.transient_until_ms.is_none()
                && config.wheel_adjust.trigger_mode == WheelTriggerMode::Toggle
                && existing.target == target
                && existing.precision == precision
            {
                self.dismiss();
                return Ok(());
            }
        }

        // Opacity, PaperWarmth, DimmerLevel, AcrylicOpacity require a valid target window.
        let needs_window = matches!(
            target,
            WheelAdjustTarget::Opacity
                | WheelAdjustTarget::PaperWarmth
                | WheelAdjustTarget::DimmerLevel
                | WheelAdjustTarget::AcrylicOpacity
        );
        if needs_window && target_hwnd.is_none() {
            return Ok(());
        }

        let (current_value, min_value, max_value, unit_suffix, is_reading_ruler) =
            read_target_bounds_and_value(target, target_hwnd, config, registry);

        let session = ActiveWheelSession {
            target_hwnd,
            target,
            precision,
            hold_keys,
            last_activity_ms: now_ms,
            current_value,
            min_value,
            max_value,
            unit_suffix,
            wheel_delta_accum: 0,
            transient_until_ms: None,
            is_reading_ruler,
            activated_effect: false,
        };
        self.session = Some(session);
        self.exclude_from_capture = !config.general.allow_screen_capture;
        self.ensure_window(false)?;
        self.present_current(d2d, cursor, config)?;

        debug!(
            module = MODULE_NAME,
            action = "trigger_session",
            ?target,
            ?precision,
            target_hwnd = target_hwnd.map(HwndId::as_i64),
            show_bubble = config.wheel_adjust.show_bubble,
            "Activated zero-hook wheel-adjust capture overlay"
        );
        Ok(())
    }

    /// Shows a brief click-through feedback pill (when `wheel_adjust.show_bubble == true`) after
    /// scrolling directly over the top-edge pull-down cue.
    pub fn show_transient_opacity_feedback(
        &mut self,
        d2d: &mut D2dContext,
        now_ms: u64,
        target_hwnd: HwndId,
        cursor: (i32, i32),
        next_opacity_percent: u8,
        config: &AppConfig,
    ) -> Win32Result<()> {
        // Do not overwrite an active interactive wheel session.
        if self
            .session
            .as_ref()
            .is_some_and(|s| s.transient_until_ms.is_none())
        {
            return Ok(());
        }
        if !config.wheel_adjust.show_bubble {
            return Ok(());
        }

        self.session = Some(ActiveWheelSession {
            target_hwnd: Some(target_hwnd),
            target: WheelAdjustTarget::Opacity,
            precision: WheelPrecision::Coarse,
            hold_keys: WheelHoldKeySpec::default(),
            last_activity_ms: now_ms,
            current_value: u32::from(
                next_opacity_percent.clamp(OPACITY_MIN_PERCENT, OPACITY_MAX_PERCENT),
            ),
            min_value: u32::from(OPACITY_MIN_PERCENT),
            max_value: u32::from(OPACITY_MAX_PERCENT),
            unit_suffix: "%",
            wheel_delta_accum: 0,
            transient_until_ms: Some(now_ms.saturating_add(TRANSIENT_FEEDBACK_DURATION_MS)),
            is_reading_ruler: false,
            activated_effect: true,
        });
        self.exclude_from_capture = !config.general.allow_screen_capture;
        self.ensure_window(true)?;
        self.present_current(d2d, cursor, config)?;
        Ok(())
    }

    /// Advances the active wheel-adjust session on each 16ms tick using real keyboard state.
    pub fn tick(
        &mut self,
        d2d: &mut D2dContext,
        now_ms: u64,
        cursor: (i32, i32),
        config: &AppConfig,
        registry: &WindowStateRegistry,
    ) -> Win32Result<WheelAdjustTickOutcome> {
        self.tick_internal(d2d, now_ms, cursor, config, registry, None)
    }

    /// Deterministic test entry point allowing callers to override physical key hold state.
    pub fn tick_with_hold_override(
        &mut self,
        d2d: &mut D2dContext,
        now_ms: u64,
        cursor: (i32, i32),
        config: &AppConfig,
        registry: &WindowStateRegistry,
        hold_still_pressed: bool,
    ) -> Win32Result<WheelAdjustTickOutcome> {
        self.tick_internal(
            d2d,
            now_ms,
            cursor,
            config,
            registry,
            Some(hold_still_pressed),
        )
    }

    fn tick_internal(
        &mut self,
        d2d: &mut D2dContext,
        now_ms: u64,
        cursor: (i32, i32),
        config: &AppConfig,
        registry: &WindowStateRegistry,
        hold_override: Option<bool>,
    ) -> Win32Result<WheelAdjustTickOutcome> {
        let mut outcome = WheelAdjustTickOutcome::default();
        let Some(session_snapshot) = self.session.clone() else {
            return Ok(outcome);
        };

        // 1. Transient feedback pill auto-expires without consuming input.
        if let Some(until_ms) = session_snapshot.transient_until_ms {
            if now_ms >= until_ms || !config.wheel_adjust.show_bubble {
                self.dismiss();
            }
            return Ok(outcome);
        }

        // 2. Abort if feature disabled or target window died.
        if !config.wheel_adjust.enabled {
            self.dismiss();
            return Ok(outcome);
        }
        if let Some(hwnd) = session_snapshot.target_hwnd {
            if !is_valid_window(hwnd) {
                self.dismiss();
                return Ok(outcome);
            }
        }

        // 3. Drain captured mouse events from the non-activating pad.
        let events = self
            .window
            .as_ref()
            .map(LayeredSurfaceWindow::drain_input_events)
            .unwrap_or_default();

        let mut should_dismiss = false;
        let mut wheel_delta_total: i32 = 0;
        let mut middle_reset = false;

        for event in events {
            match event {
                LayeredInputEvent::MouseWheel { delta, .. } => {
                    wheel_delta_total = wheel_delta_total.saturating_add(i32::from(delta));
                }
                LayeredInputEvent::MouseDown {
                    button: OverlayMouseButton::Middle,
                    ..
                } => {
                    middle_reset = true;
                }
                LayeredInputEvent::MouseDown {
                    button: OverlayMouseButton::Left | OverlayMouseButton::Right,
                    ..
                } if config.wheel_adjust.trigger_mode == WheelTriggerMode::Toggle => {
                    should_dismiss = true;
                }
                _ => {}
            }
        }

        // 4. Process wheel notches or middle-click reset.
        let mut value_changed = false;
        if let Some(session) = self.session.as_mut() {
            if middle_reset {
                session.last_activity_ms = now_ms;
                session.wheel_delta_accum = 0;
                apply_reset_for_session(session, &mut outcome);
                value_changed = true;
            } else if wheel_delta_total != 0 {
                session.last_activity_ms = now_ms;
                session.wheel_delta_accum = session
                    .wheel_delta_accum
                    .saturating_add(wheel_delta_total);
                let notches = session.wheel_delta_accum / WHEEL_DELTA_NOTCH;
                if notches != 0 {
                    session.wheel_delta_accum -= notches * WHEEL_DELTA_NOTCH;
                    let step = resolve_step_for_session(session, config);
                    let signed_delta = notches.saturating_mul(i32::from(step));
                    apply_delta_for_session(session, signed_delta, registry, &mut outcome);
                    value_changed = true;
                }
            }
        }

        // 5. Evaluate exit conditions (Hold release vs Toggle Esc / idle timeout).
        if !should_dismiss {
            if let Some(session) = self.session.as_ref() {
                match config.wheel_adjust.trigger_mode {
                    WheelTriggerMode::Hold => {
                        let still_held = hold_override
                            .unwrap_or_else(|| is_hold_keys_pressed(&session.hold_keys));
                        if !still_held {
                            should_dismiss = true;
                        }
                    }
                    WheelTriggerMode::Toggle => {
                        let esc_pressed = hold_override.is_none() && is_vk_pressed(VK_ESCAPE.0);
                        let idle_elapsed = now_ms.saturating_sub(session.last_activity_ms);
                        if esc_pressed
                            || idle_elapsed >= u64::from(config.wheel_adjust.toggle_idle_timeout_ms)
                        {
                            should_dismiss = true;
                        }
                    }
                }
            }
        }

        if should_dismiss {
            self.dismiss();
            return Ok(outcome);
        }

        // 6. Keep capture pad centered under cursor (zero-redraw move when visual key unchanged).
        if value_changed || self.last_origin.is_none() || self.window.is_some() {
            self.present_current(d2d, cursor, config)?;
        }

        Ok(outcome)
    }

    /// Cancels any active session and hides the overlay surface immediately.
    pub fn dismiss(&mut self) {
        self.session = None;
        self.last_render_key = None;
        self.last_origin = None;
        if let Some(win) = self.window.as_mut() {
            let _ = win.hide();
        }
    }

    /// Destroys the owned overlay window cleanly during shutdown.
    pub fn shutdown_all(&mut self) {
        self.session = None;
        self.last_render_key = None;
        self.last_origin = None;
        self.window = None;
    }

    fn ensure_window(&mut self, click_through: bool) -> Win32Result<()> {
        let needs_create = match self.window.as_ref() {
            Some(existing) => !is_valid_window(existing.hwnd_id()),
            None => true,
        };
        if needs_create {
            let win = LayeredSurfaceWindow::create(LayeredWindowOptions {
                class_suffix: WHEEL_CLASS_SUFFIX,
                click_through,
                topmost: true,
                exclude_from_capture: self.exclude_from_capture,
            })?;
            self.window = Some(win);
            self.last_render_key = None;
            self.last_origin = None;
        } else if let Some(win) = self.window.as_mut() {
            win.set_click_through(click_through)?;
            let _ = win.set_exclude_from_capture(self.exclude_from_capture);
        }
        Ok(())
    }

    fn present_current(
        &mut self,
        d2d: &mut D2dContext,
        cursor: (i32, i32),
        config: &AppConfig,
    ) -> Win32Result<()> {
        let Some(session) = self.session.as_ref() else {
            return Ok(());
        };
        let dpi = session
            .target_hwnd
            .map(get_dpi_for_hwnd)
            .unwrap_or(BASE_DPI);
        let work_rect = session
            .target_hwnd
            .and_then(|hwnd| get_monitor_bounds_for_hwnd(hwnd).ok().map(|b| b.work_rect))
            .unwrap_or_else(get_virtual_screen_bounds);

        let pad_w = scale_dip_to_px(PAD_WIDTH_DIP, dpi).max(120);
        let pad_h = scale_dip_to_px(PAD_HEIGHT_DIP, dpi).max(80);
        let safe_cursor = if cursor.0 == i32::MIN || cursor.1 == i32::MIN {
            (
                work_rect.left + work_rect.width() / 2,
                work_rect.top + work_rect.height() / 2,
            )
        } else {
            cursor
        };

        // Place pad so cursor stays inside the lower half of the capture surface while the
        // optional value pill renders directly above the pointer without obstructing it.
        let raw_x = safe_cursor.0.saturating_sub(pad_w / 2);
        let raw_y = safe_cursor.1.saturating_sub((pad_h * 68) / 100);
        let (sx, sy) = clamp_rect_origin(raw_x, raw_y, pad_w, pad_h, work_rect);

        let appearance = query_system_appearance_cached();
        let dark_surface = match config.hover_toolbar.theme {
            ToolbarTheme::Dark => true,
            ToolbarTheme::Light => false,
            ToolbarTheme::System | ToolbarTheme::Accent => appearance.apps_dark_mode,
        };
        let accent_rgb = appearance.accent_rgb;

        let span = session.max_value.saturating_sub(session.min_value).max(1);
        let progress_permille = (((session.current_value.saturating_sub(session.min_value) as u64)
            * 1000)
            / (span as u64))
            .min(1000) as u16;

        let label = target_display_label(session.target, session.is_reading_ruler).to_string();
        let badge = if session.transient_until_ms.is_some() {
            "顶边滚轮".to_string()
        } else {
            match session.precision {
                WheelPrecision::Coarse => "粗调".to_string(),
                WheelPrecision::Fine => "细调".to_string(),
            }
        };
        let value_text = format!("{}{}", session.current_value, session.unit_suffix);
        let show_bubble = config.wheel_adjust.show_bubble;

        let render_key = WheelBubbleRenderKey {
            show_bubble,
            label,
            badge,
            value_text,
            progress_permille,
            dark_surface,
            accent_rgb,
            dpi,
        };
        let size = PixelSize::new_clamped(pad_w as u32, pad_h as u32);

        let already_visible = self
            .window
            .as_ref()
            .is_some_and(LayeredSurfaceWindow::is_visible);
        if already_visible
            && self.last_render_key.as_ref() == Some(&render_key)
            && self.window.as_ref().and_then(LayeredSurfaceWindow::size_px) == Some(size)
        {
            if self.last_origin != Some((sx, sy)) {
                if let Some(win) = self.window.as_mut() {
                    win.move_without_redraw(sx, sy, Some(HWND_TOPMOST), true)?;
                }
                self.last_origin = Some((sx, sy));
            }
            return Ok(());
        }

        let label_format = d2d.create_text_format(
            UI_FONT_FAMILY,
            scale_dip_to_px_f32(12.0, dpi).max(11.0),
            false,
        )?;
        let _ = unsafe { label_format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING) };
        let _ = unsafe { label_format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER) };

        let value_format = d2d.create_text_format(
            UI_FONT_FAMILY,
            scale_dip_to_px_f32(13.5, dpi).max(12.0),
            true,
        )?;
        let _ = unsafe { value_format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_TRAILING) };
        let _ = unsafe { value_format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER) };

        let badge_format = d2d.create_text_format(
            UI_FONT_FAMILY,
            scale_dip_to_px_f32(10.0, dpi).max(9.0),
            false,
        )?;
        let _ = unsafe { badge_format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING) };
        let _ = unsafe { badge_format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER) };

        let key_ref = &render_key;
        if let Some(win) = self.window.as_mut() {
            win.render_and_commit(
                d2d,
                sx,
                sy,
                size,
                255,
                Some(HWND_TOPMOST),
                true,
                |rt, _dw, canvas_size| {
                    draw_wheel_capture_frame(
                        rt,
                        canvas_size,
                        key_ref,
                        &label_format,
                        &value_format,
                        &badge_format,
                    )
                },
            )?;
        }

        self.last_render_key = Some(render_key);
        self.last_origin = Some((sx, sy));
        Ok(())
    }
}

fn draw_wheel_capture_frame(
    rt: &ID2D1DCRenderTarget,
    canvas_size: PixelSize,
    key: &WheelBubbleRenderKey,
    label_format: &windows::Win32::Graphics::DirectWrite::IDWriteTextFormat,
    value_format: &windows::Win32::Graphics::DirectWrite::IDWriteTextFormat,
    badge_format: &windows::Win32::Graphics::DirectWrite::IDWriteTextFormat,
) -> Win32Result<()> {
    // 1/255 alpha floor across the capture pad guarantees Windows hit-testing routes
    // WM_MOUSEWHEEL to LumaPane.WheelAdjust even when `show_bubble == false`, while staying
    // completely invisible to the human eye.
    unsafe {
        rt.Clear(Some(&d2d_color_rgba(0, 0, 0, 1.0 / 255.0)));
    }

    if !key.show_bubble {
        return Ok(());
    }

    let cw = canvas_size.width as f32;
    let bubble_w = scale_dip_to_px_f32(BUBBLE_WIDTH_DIP, key.dpi).min(cw - 4.0);
    let bubble_h = scale_dip_to_px_f32(BUBBLE_HEIGHT_DIP, key.dpi);
    let left = ((cw - bubble_w) * 0.5).max(2.0);
    let top = scale_dip_to_px_f32(BUBBLE_TOP_MARGIN_DIP, key.dpi);
    let right = left + bubble_w;
    let bottom = top + bubble_h;
    let radius = scale_dip_to_px_f32(12.0, key.dpi);

    let (bg_color, border_color, text_primary, text_muted, track_bg) = if key.dark_surface {
        (
            d2d_color_rgba(24, 24, 27, 0.94),
            d2d_color_rgba(255, 255, 255, 0.14),
            d2d_color_rgba(244, 244, 245, 0.98),
            d2d_color_rgba(161, 161, 170, 0.92),
            d2d_color_rgba(255, 255, 255, 0.14),
        )
    } else {
        (
            d2d_color_rgba(255, 255, 255, 0.96),
            d2d_color_rgba(15, 23, 42, 0.14),
            d2d_color_rgba(15, 23, 42, 0.96),
            d2d_color_rgba(100, 116, 139, 0.92),
            d2d_color_rgba(15, 23, 42, 0.12),
        )
    };
    let (ar, ag, ab) = key.accent_rgb;
    let accent_color = d2d_color_rgba(ar, ag, ab, 0.98);

    let bg_brush = unsafe { rt.CreateSolidColorBrush(&bg_color, None) }.map_err(|source| {
        lumapane_win32::Win32Error::WinApi {
            context: "wheel_bg_brush",
            source,
        }
    })?;
    let border_brush =
        unsafe { rt.CreateSolidColorBrush(&border_color, None) }.map_err(|source| {
            lumapane_win32::Win32Error::WinApi {
                context: "wheel_border_brush",
                source,
            }
        })?;
    let text_brush = unsafe { rt.CreateSolidColorBrush(&text_primary, None) }.map_err(|source| {
        lumapane_win32::Win32Error::WinApi {
            context: "wheel_text_brush",
            source,
        }
    })?;
    let muted_brush = unsafe { rt.CreateSolidColorBrush(&text_muted, None) }.map_err(|source| {
        lumapane_win32::Win32Error::WinApi {
            context: "wheel_muted_brush",
            source,
        }
    })?;
    let track_brush = unsafe { rt.CreateSolidColorBrush(&track_bg, None) }.map_err(|source| {
        lumapane_win32::Win32Error::WinApi {
            context: "wheel_track_brush",
            source,
        }
    })?;
    let accent_brush =
        unsafe { rt.CreateSolidColorBrush(&accent_color, None) }.map_err(|source| {
            lumapane_win32::Win32Error::WinApi {
                context: "wheel_accent_brush",
                source,
            }
        })?;

    let pill_rr = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left,
            top,
            right,
            bottom,
        },
        radiusX: radius,
        radiusY: radius,
    };
    unsafe {
        rt.FillRoundedRectangle(&pill_rr, &bg_brush);
        rt.DrawRoundedRectangle(
            &pill_rr,
            &border_brush,
            scale_dip_to_px_f32(1.0, key.dpi).max(1.0),
            None,
        );
    }

    let pad_x = scale_dip_to_px_f32(12.0, key.dpi);
    let pad_top = scale_dip_to_px_f32(7.0, key.dpi);
    let header_h = scale_dip_to_px_f32(20.0, key.dpi);
    let label_wide: Vec<u16> = key.label.encode_utf16().collect();
    let badge_wide: Vec<u16> = format!("· {}", key.badge).encode_utf16().collect();
    let value_wide: Vec<u16> = key.value_text.encode_utf16().collect();

    let header_rect = D2D_RECT_F {
        left: left + pad_x,
        top: top + pad_top,
        right: right - pad_x,
        bottom: top + pad_top + header_h,
    };
    let label_rect = D2D_RECT_F {
        left: header_rect.left,
        top: header_rect.top,
        right: header_rect.left + scale_dip_to_px_f32(118.0, key.dpi),
        bottom: header_rect.bottom,
    };
    let badge_rect = D2D_RECT_F {
        left: header_rect.left
            + scale_dip_to_px_f32((key.label.chars().count() as f32 * 12.2 + 4.0).min(86.0), key.dpi),
        top: header_rect.top + scale_dip_to_px_f32(0.5, key.dpi),
        right: header_rect.right - scale_dip_to_px_f32(52.0, key.dpi),
        bottom: header_rect.bottom,
    };

    unsafe {
        rt.DrawText(
            &label_wide,
            label_format,
            &label_rect,
            &text_brush,
            D2D1_DRAW_TEXT_OPTIONS_NONE,
            windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
        );
        if badge_rect.right > badge_rect.left + 8.0 {
            rt.DrawText(
                &badge_wide,
                badge_format,
                &badge_rect,
                &muted_brush,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
                windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
            );
        }
        rt.DrawText(
            &value_wide,
            value_format,
            &header_rect,
            &accent_brush,
            D2D1_DRAW_TEXT_OPTIONS_NONE,
            windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
        );
    }

    // Progress bar
    let track_h = scale_dip_to_px_f32(5.5, key.dpi).max(4.0);
    let track_y = bottom - scale_dip_to_px_f32(13.0, key.dpi);
    let track_left = left + pad_x;
    let track_right = right - pad_x;
    let track_w = (track_right - track_left).max(1.0);
    let track_r = track_h * 0.5;

    let bg_track = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left: track_left,
            top: track_y,
            right: track_right,
            bottom: track_y + track_h,
        },
        radiusX: track_r,
        radiusY: track_r,
    };
    let fill_ratio = (f32::from(key.progress_permille) / 1000.0).clamp(0.0, 1.0);
    let fill_w = (track_w * fill_ratio).max(if fill_ratio > 0.0 { track_h } else { 0.0 });
    let fill_track = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left: track_left,
            top: track_y,
            right: (track_left + fill_w).min(track_right),
            bottom: track_y + track_h,
        },
        radiusX: track_r,
        radiusY: track_r,
    };

    let _ = D2D_SIZE_F::default();
    let _ = PCWSTR::null();

    unsafe {
        rt.FillRoundedRectangle(&bg_track, &track_brush);
        if fill_w > 0.5 {
            rt.FillRoundedRectangle(&fill_track, &accent_brush);
        }
    }

    Ok(())
}

fn read_target_bounds_and_value(
    target: WheelAdjustTarget,
    target_hwnd: Option<HwndId>,
    config: &AppConfig,
    registry: &WindowStateRegistry,
) -> (u32, u32, u32, &'static str, bool) {
    match target {
        WheelAdjustTarget::Opacity => {
            let current = target_hwnd
                .and_then(|hwnd| registry.entry(hwnd))
                .filter(|entry| entry.opacity_enabled)
                .map(|entry| u32::from(alpha_to_percent(entry.target_alpha)))
                .unwrap_or(u32::from(OPACITY_MAX_PERCENT));
            (
                current,
                u32::from(OPACITY_MIN_PERCENT),
                u32::from(OPACITY_MAX_PERCENT),
                "%",
                false,
            )
        }
        WheelAdjustTarget::SpotlightSize => {
            if config.spotlight.default_shape == SpotlightShape::ReadingRuler {
                (
                    config.spotlight.band_height_px,
                    SPOTLIGHT_BAND_HEIGHT_MIN_PX,
                    SPOTLIGHT_BAND_HEIGHT_MAX_PX,
                    "px",
                    true,
                )
            } else {
                (
                    config.spotlight.circle_radius_px,
                    SPOTLIGHT_CIRCLE_RADIUS_MIN_PX,
                    SPOTLIGHT_CIRCLE_RADIUS_MAX_PX,
                    "px",
                    false,
                )
            }
        }
        WheelAdjustTarget::SpotlightDim => (
            u32::from(config.spotlight.dim_opacity_percent),
            u32::from(SPOTLIGHT_DIM_OPACITY_MIN_PERCENT),
            u32::from(SPOTLIGHT_DIM_OPACITY_MAX_PERCENT),
            "%",
            false,
        ),
        WheelAdjustTarget::PaperWarmth => (
            u32::from(config.filters.paper_warmth),
            u32::from(PAPER_WARMTH_MIN),
            u32::from(PAPER_WARMTH_MAX),
            "%",
            false,
        ),
        WheelAdjustTarget::DimmerLevel => (
            u32::from(config.filters.dimmer_level),
            u32::from(DIMMER_LEVEL_MIN),
            u32::from(DIMMER_LEVEL_MAX),
            "%",
            false,
        ),
        WheelAdjustTarget::AcrylicOpacity => (
            u32::from(config.filters.acrylic_opacity_percent),
            u32::from(ACRYLIC_OPACITY_MIN_PERCENT),
            u32::from(ACRYLIC_OPACITY_MAX_PERCENT),
            "%",
            false,
        ),
    }
}

fn resolve_step_for_session(session: &ActiveWheelSession, config: &AppConfig) -> u16 {
    let item = config.wheel_adjust.item_for(session.target);
    match session.precision {
        WheelPrecision::Coarse => item.coarse_step.max(1),
        WheelPrecision::Fine => item.fine_step.max(1),
    }
}

fn apply_delta_for_session(
    session: &mut ActiveWheelSession,
    signed_delta: i32,
    registry: &WindowStateRegistry,
    outcome: &mut WheelAdjustTickOutcome,
) {
    let next = (session.current_value as i32)
        .saturating_add(signed_delta)
        .clamp(session.min_value as i32, session.max_value as i32) as u32;
    session.current_value = next;

    match session.target {
        WheelAdjustTarget::Opacity => {
            if let Some(hwnd) = session.target_hwnd {
                let delta_i16 = signed_delta.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16;
                outcome
                    .window_actions
                    .push((hwnd, WindowAction::AdjustOpacityPercent(delta_i16)));
            }
        }
        WheelAdjustTarget::SpotlightSize => {
            if !session.activated_effect {
                if let Some(hwnd) = session.target_hwnd {
                    if !registry.is_spotlight_enabled(hwnd) {
                        outcome
                            .window_actions
                            .push((hwnd, WindowAction::SetSpotlight(true)));
                    }
                }
                session.activated_effect = true;
            }
            if session.is_reading_ruler {
                outcome
                    .config_mutations
                    .push(OverlayConfigMutation::SetSpotlightBandHeight(next));
            } else {
                outcome
                    .config_mutations
                    .push(OverlayConfigMutation::SetSpotlightCircleRadius(next));
            }
        }
        WheelAdjustTarget::SpotlightDim => {
            if !session.activated_effect {
                if let Some(hwnd) = session.target_hwnd {
                    if !registry.is_spotlight_enabled(hwnd) {
                        outcome
                            .window_actions
                            .push((hwnd, WindowAction::SetSpotlight(true)));
                    }
                }
                session.activated_effect = true;
            }
            outcome
                .config_mutations
                .push(OverlayConfigMutation::SetSpotlightDimOpacity(next as u8));
        }
        WheelAdjustTarget::PaperWarmth => {
            if !session.activated_effect {
                if let Some(hwnd) = session.target_hwnd {
                    if !registry.shader_effects(hwnd).paper_tint {
                        outcome.window_actions.push((
                            hwnd,
                            WindowAction::SetWindowFilter(WindowFilterToggleKind::PaperTint, true),
                        ));
                    }
                }
                session.activated_effect = true;
            }
            outcome
                .config_mutations
                .push(OverlayConfigMutation::SetPaperWarmth(next as u8));
        }
        WheelAdjustTarget::DimmerLevel => {
            if !session.activated_effect {
                if let Some(hwnd) = session.target_hwnd {
                    if !registry.shader_effects(hwnd).dimmer {
                        outcome.window_actions.push((
                            hwnd,
                            WindowAction::SetWindowFilter(WindowFilterToggleKind::Dimmer, true),
                        ));
                    }
                }
                session.activated_effect = true;
            }
            outcome
                .config_mutations
                .push(OverlayConfigMutation::SetDimmerLevel(next as u8));
        }
        WheelAdjustTarget::AcrylicOpacity => {
            if !session.activated_effect {
                if let Some(hwnd) = session.target_hwnd {
                    if !registry.is_acrylic_mode(hwnd) {
                        outcome.window_actions.push((
                            hwnd,
                            WindowAction::SetWindowFilter(WindowFilterToggleKind::Acrylic, true),
                        ));
                    }
                }
                session.activated_effect = true;
            }
            outcome
                .config_mutations
                .push(OverlayConfigMutation::SetAcrylicOpacity(next as u8));
        }
    }
}

fn apply_reset_for_session(
    session: &mut ActiveWheelSession,
    outcome: &mut WheelAdjustTickOutcome,
) {
    match session.target {
        WheelAdjustTarget::Opacity => {
            session.current_value = u32::from(OPACITY_MAX_PERCENT);
            if let Some(hwnd) = session.target_hwnd {
                outcome
                    .window_actions
                    .push((hwnd, WindowAction::ResetOpacity));
            }
        }
        WheelAdjustTarget::SpotlightSize => {
            if session.is_reading_ruler {
                session.current_value = DEFAULT_SPOTLIGHT_BAND_HEIGHT_PX;
                outcome.config_mutations.push(
                    OverlayConfigMutation::SetSpotlightBandHeight(DEFAULT_SPOTLIGHT_BAND_HEIGHT_PX),
                );
            } else {
                session.current_value = DEFAULT_SPOTLIGHT_RADIUS_PX;
                outcome
                    .config_mutations
                    .push(OverlayConfigMutation::SetSpotlightCircleRadius(
                        DEFAULT_SPOTLIGHT_RADIUS_PX,
                    ));
            }
        }
        WheelAdjustTarget::SpotlightDim => {
            session.current_value = u32::from(DEFAULT_SPOTLIGHT_DIM_PERCENT);
            outcome
                .config_mutations
                .push(OverlayConfigMutation::SetSpotlightDimOpacity(
                    DEFAULT_SPOTLIGHT_DIM_PERCENT,
                ));
        }
        WheelAdjustTarget::PaperWarmth => {
            session.current_value = u32::from(DEFAULT_PAPER_WARMTH);
            outcome
                .config_mutations
                .push(OverlayConfigMutation::SetPaperWarmth(DEFAULT_PAPER_WARMTH));
        }
        WheelAdjustTarget::DimmerLevel => {
            session.current_value = u32::from(DEFAULT_DIMMER_LEVEL);
            outcome
                .config_mutations
                .push(OverlayConfigMutation::SetDimmerLevel(DEFAULT_DIMMER_LEVEL));
        }
        WheelAdjustTarget::AcrylicOpacity => {
            session.current_value = u32::from(DEFAULT_ACRYLIC_OPACITY_PERCENT);
            outcome
                .config_mutations
                .push(OverlayConfigMutation::SetAcrylicOpacity(
                    DEFAULT_ACRYLIC_OPACITY_PERCENT,
                ));
        }
    }
}

fn target_display_label(target: WheelAdjustTarget, is_reading_ruler: bool) -> &'static str {
    match target {
        WheelAdjustTarget::Opacity => "窗口透明度",
        WheelAdjustTarget::SpotlightSize => {
            if is_reading_ruler {
                "阅读尺高度"
            } else {
                "聚光灯光圈"
            }
        }
        WheelAdjustTarget::SpotlightDim => "聚光灯压暗",
        WheelAdjustTarget::PaperWarmth => "纸感暖度",
        WheelAdjustTarget::DimmerLevel => "单窗降亮",
        WheelAdjustTarget::AcrylicOpacity => "磨砂透明",
    }
}

fn clamp_rect_origin(x: i32, y: i32, w: i32, h: i32, bounds: RectI32) -> (i32, i32) {
    let max_x = bounds.right.saturating_sub(w).max(bounds.left);
    let max_y = bounds.bottom.saturating_sub(h).max(bounds.top);
    (x.clamp(bounds.left, max_x), y.clamp(bounds.top, max_y))
}

fn is_vk_pressed(vk: u16) -> bool {
    if vk == 0x5B {
        // Check either Left Win or Right Win.
        let l = (unsafe { GetAsyncKeyState(0x5B) } as u16 & 0x8000) != 0;
        let r = (unsafe { GetAsyncKeyState(0x5C) } as u16 & 0x8000) != 0;
        return l || r;
    }
    (unsafe { GetAsyncKeyState(i32::from(vk)) } as u16 & 0x8000) != 0
}

fn is_hold_keys_pressed(spec: &WheelHoldKeySpec) -> bool {
    if !spec.modifier_vks.is_empty() {
        let all_mods_held = spec.modifier_vks.iter().all(|&vk| is_vk_pressed(vk));
        if spec.primary_vk.is_none() {
            // Modifier-only wheel shortcuts require an exact modifier match so releasing any
            // required modifier or pressing an unrelated extra modifier cleanly ends the session.
            const ALL_MODIFIER_VKS: [u16; 4] = [0x11, 0x12, 0x10, 0x5B];
            let no_extra_mods = ALL_MODIFIER_VKS
                .iter()
                .all(|vk| spec.modifier_vks.contains(vk) || !is_vk_pressed(*vk));
            return all_mods_held && no_extra_mods;
        }
        let primary_held = spec.primary_vk.is_some_and(is_vk_pressed);
        return all_mods_held || primary_held;
    }
    if let Some(primary) = spec.primary_vk {
        return is_vk_pressed(primary);
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamp_rect_origin_keeps_pad_inside_work_area() {
        let bounds = RectI32::new(0, 0, 1920, 1040);
        assert_eq!(clamp_rect_origin(-50, -30, 228, 128, bounds), (0, 0));
        assert_eq!(
            clamp_rect_origin(1900, 1020, 228, 128, bounds),
            (1692, 912)
        );
        assert_eq!(clamp_rect_origin(500, 400, 228, 128, bounds), (500, 400));
    }

    #[test]
    fn apply_delta_and_reset_clamp_all_targets_and_auto_activate_effects() {
        let registry = WindowStateRegistry::with_in_memory_ledger();
        let hwnd = HwndId::from_raw(42);

        let mut opacity_session = ActiveWheelSession {
            target_hwnd: Some(hwnd),
            target: WheelAdjustTarget::Opacity,
            precision: WheelPrecision::Fine,
            hold_keys: WheelHoldKeySpec::default(),
            last_activity_ms: 0,
            current_value: 5,
            min_value: 3,
            max_value: 100,
            unit_suffix: "%",
            wheel_delta_accum: 0,
            transient_until_ms: None,
            is_reading_ruler: false,
            activated_effect: false,
        };
        let mut out = WheelAdjustTickOutcome::default();
        apply_delta_for_session(&mut opacity_session, -10, &registry, &mut out);
        assert_eq!(opacity_session.current_value, 3);
        assert_eq!(
            out.window_actions,
            vec![(hwnd, WindowAction::AdjustOpacityPercent(-10))]
        );

        out.window_actions.clear();
        apply_reset_for_session(&mut opacity_session, &mut out);
        assert_eq!(opacity_session.current_value, 100);
        assert_eq!(out.window_actions, vec![(hwnd, WindowAction::ResetOpacity)]);

        let mut paper_session = ActiveWheelSession {
            target_hwnd: Some(hwnd),
            target: WheelAdjustTarget::PaperWarmth,
            precision: WheelPrecision::Coarse,
            hold_keys: WheelHoldKeySpec::default(),
            last_activity_ms: 0,
            current_value: 55,
            min_value: 0,
            max_value: 100,
            unit_suffix: "%",
            wheel_delta_accum: 0,
            transient_until_ms: None,
            is_reading_ruler: false,
            activated_effect: false,
        };
        let mut paper_out = WheelAdjustTickOutcome::default();
        apply_delta_for_session(&mut paper_session, 10, &registry, &mut paper_out);
        assert_eq!(paper_session.current_value, 65);
        assert_eq!(
            paper_out.window_actions,
            vec![(
                hwnd,
                WindowAction::SetWindowFilter(WindowFilterToggleKind::PaperTint, true)
            )]
        );
        assert_eq!(
            paper_out.config_mutations,
            vec![OverlayConfigMutation::SetPaperWarmth(65)]
        );
    }
}
