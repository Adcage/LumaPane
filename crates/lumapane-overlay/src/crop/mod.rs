//! Interactive magnetic visual-block snapping and 8-handle region crop selector overlay
//! (`LumaPane.CropSelector`) integrated with [`crate::pip::PipManager`].
//!
//! Combines `EnumChildWindows` + shallow UI Automation (`IUIAutomation`, depth `<= 2`, capped at
//! `64` elements) candidate block discovery, three smooth interaction phases (`HoverSnap`,
//! `FreehandDrag`, `FineTune`), 8-handle magnetic edge-snapped resizing, interior pan, automatic
//! edge-flipping floating action controls, edge-triggered keyboard shortcuts without global input
//! hooks, and temporary keep-alive source window reveal/re-hide through [`WindowStateRegistry`].


use lumapane_core::{AppConfig, HwndId, NormalizedCropRect, RectI32};
use lumapane_win32::{
    get_dpi_for_hwnd, get_extended_frame_bounds, get_window_rect_raw,
    is_valid_window, is_window_minimized, Win32Error,
    Win32Result, WindowStateRegistry,
};
use tracing::{debug, info};
use windows::Win32::Foundation::POINT;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, MOD_NOREPEAT, VK_ESCAPE, VK_RETURN,
};
use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;

use crate::d2d::D2dContext;
use crate::layered_hwnd::{
    LayeredInputEvent, LayeredSurfaceWindow, LayeredWindowOptions, OverlayMouseButton,
};
use crate::pip::PipManager;


mod geometry;
mod render;
mod session;
mod types;
mod uia;

pub use geometry::{
    apply_eight_handle_resize, collect_magnetic_snap_blocks, filter_and_sort_candidate_blocks,
    find_smallest_enclosing_block, normalized_crop_to_screen_rect,
    screen_selection_to_normalized_crop, snap_coordinate_to_edges,
};
pub use types::{
    CropActionButton, CropHandle, CropInteractionPhase, CropOutcome, CROP_DRAG_THRESHOLD_DIP,
    CROP_EDGE_SNAP_THRESHOLD_DIP, CROP_HANDLE_HIT_RADIUS_DIP, CROP_HOTKEY_ID_CANCEL,
    CROP_HOTKEY_ID_CONFIRM, CROP_MIN_BLOCK_SIZE_DIP, CROP_OVERLAY_CLASS_SUFFIX,
    CROP_UIA_MAX_ELEMENTS,
};

use render::is_vk_down;
use session::ActiveCropSession;
use types::{PendingGestureCommand, CROP_WINDOW_OPTIONS, MODULE_NAME};

/// Non-activating Direct2D magnetic region crop selector overlay (`LumaPane.CropSelector`).
#[derive(Default)]
pub struct CropSelectorOverlay {
    active: Option<ActiveCropSession>,
    exclude_from_capture: bool,
}

impl CropSelectorOverlay {
    /// Creates an inactive [`CropSelectorOverlay`].
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Updates capture exclusion affinity (`WDA_EXCLUDEFROMCAPTURE` / `WDA_NONE`) for the
    /// current and future crop selector overlay windows.
    pub fn set_exclude_from_capture(&mut self, exclude: bool) {
        self.exclude_from_capture = exclude;
        if let Some(session) = self.active.as_mut() {
            let _ = session.window.set_exclude_from_capture(exclude);
        }
    }

    /// Returns `true` when an interactive crop session is currently open.
    #[must_use]
    pub fn is_active(&self) -> bool {
        self.active.is_some()
    }

    /// Returns `true` when periodic UI ticks are needed (`self.is_active()`).
    #[must_use]
    pub fn needs_periodic_tick(&self) -> bool {
        self.is_active()
    }

    /// Returns the current interaction phase if active.
    #[must_use]
    pub fn phase(&self) -> Option<CropInteractionPhase> {
        self.active.as_ref().map(|s| s.phase)
    }

    /// Returns the external target window currently being cropped, if active.
    #[must_use]
    pub fn active_target_hwnd(&self) -> Option<HwndId> {
        self.active.as_ref().map(|s| s.target_hwnd)
    }

    /// Returns the owned `LumaPane.CropSelector` layered window handle, if active.
    #[must_use]
    pub fn overlay_hwnd(&self) -> Option<HwndId> {
        self.active.as_ref().map(|s| s.window.hwnd_id())
    }

    /// Returns discovered magnetic snap visual blocks sorted ascending by area.
    #[must_use]
    pub fn candidate_blocks(&self) -> &[RectI32] {
        match self.active.as_ref() {
            Some(s) => &s.candidates,
            None => &[],
        }
    }

    /// Returns the active hovered, dragged, or locked selection rectangle in screen coordinates.
    #[must_use]
    pub fn current_selection_screen_rect(&self) -> Option<RectI32> {
        self.active
            .as_ref()
            .and_then(ActiveCropSession::current_selection_screen_rect)
    }

    /// Returns the screen-space hit rectangle of `btn` on the floating action bar in `FineTune` mode.
    #[must_use]
    pub fn action_button_screen_rect(&self, btn: CropActionButton) -> Option<RectI32> {
        let session = self.active.as_ref()?;
        let layout = session.action_bar.as_ref()?;
        Some(layout.button_screen_rects[btn.index()])
    }

    /// Returns the screen-space center `(x, y)` of `handle` in `FineTune` mode.
    #[must_use]
    pub fn handle_screen_center(&self, handle: CropHandle) -> Option<(i32, i32)> {
        let session = self.active.as_ref()?;
        if session.phase != CropInteractionPhase::FineTune {
            return None;
        }
        let sel = session.selection?;
        Some(handle.center_on_rect(sel))
    }

    /// Opens the interactive crop selector over `target_hwnd`, temporarily revealing `target_hwnd`
    /// via [`WindowStateRegistry::exit_pip_restore`] if it was keep-alive hidden.
    pub fn start_for_window(
        &mut self,
        d2d: &mut D2dContext,
        target_hwnd: HwndId,
        initial_crop: Option<NormalizedCropRect>,
        registry: &mut WindowStateRegistry,
    ) -> Win32Result<()> {
        if !is_valid_window(target_hwnd) || is_window_minimized(target_hwnd) {
            return Err(Win32Error::InvalidWindow(target_hwnd));
        }

        // Tear down any previous session cleanly before starting a new one.
        let mut inherited_revealed = false;
        if let Some(prev) = self.active.take() {
            let prev_hwnd = prev.target_hwnd;
            let prev_revealed = prev.temporarily_revealed_pip_source;
            drop(prev);
            if prev_hwnd == target_hwnd {
                inherited_revealed = prev_revealed;
            } else if prev_revealed
                && is_valid_window(prev_hwnd)
                && !registry
                    .entry(prev_hwnd)
                    .is_some_and(|e| e.pip_hidden_active)
            {
                let _ = registry.enter_pip_keepalive_hide(prev_hwnd);
            }
        }

        let was_pip_hidden = registry
            .entry(target_hwnd)
            .is_some_and(|e| e.pip_hidden_active);
        if was_pip_hidden {
            registry.exit_pip_restore(target_hwnd)?;
        }
        let temporarily_revealed_pip_source = inherited_revealed || was_pip_hidden;

        let setup_res = (|| -> Win32Result<ActiveCropSession> {
            let visible_bounds = get_extended_frame_bounds(target_hwnd)?;
            let raw_window_rect = get_window_rect_raw(target_hwnd)?;
            if visible_bounds.width() <= 0 || visible_bounds.height() <= 0 {
                return Err(Win32Error::InvalidWindow(target_hwnd));
            }

            let dpi = get_dpi_for_hwnd(target_hwnd);
            let candidates = collect_magnetic_snap_blocks(target_hwnd, visible_bounds, dpi);
            let (snap_x_edges, snap_y_edges) =
                ActiveCropSession::build_snap_edges(visible_bounds, &candidates);

            let window = LayeredSurfaceWindow::create(LayeredWindowOptions {
                exclude_from_capture: self.exclude_from_capture,
                ..CROP_WINDOW_OPTIONS
            })?;
            // Register scoped non-repeating Enter/Escape hotkeys on the crop overlay HWND so
            // confirming or cancelling never leaks Enter/Esc into the underlying foreground app.
            let registered_enter_hotkey = unsafe {
                RegisterHotKey(
                    window.hwnd(),
                    CROP_HOTKEY_ID_CONFIRM,
                    MOD_NOREPEAT,
                    u32::from(VK_RETURN.0),
                )
            }
            .is_ok();
            let registered_esc_hotkey = unsafe {
                RegisterHotKey(
                    window.hwnd(),
                    CROP_HOTKEY_ID_CANCEL,
                    MOD_NOREPEAT,
                    u32::from(VK_ESCAPE.0),
                )
            }
            .is_ok();

            let (phase, selection) = match initial_crop {
                Some(crop) => {
                    let pre = normalized_crop_to_screen_rect(crop, raw_window_rect, visible_bounds);
                    (CropInteractionPhase::FineTune, Some(pre))
                }
                None => (CropInteractionPhase::HoverSnap, None),
            };

            let mut session = ActiveCropSession {
                window,
                target_hwnd,
                dpi,
                visible_bounds,
                candidates,
                snap_x_edges,
                snap_y_edges,
                temporarily_revealed_pip_source,
                phase,
                hovered_block: None,
                selection,
                action_bar: None,
                hovered_handle: None,
                hovered_button: None,
                gesture: None,
                registered_enter_hotkey,
                registered_esc_hotkey,
                return_was_down: is_vk_down(i32::from(VK_RETURN.0)),
                escape_was_down: is_vk_down(i32::from(VK_ESCAPE.0)),
                last_render_key: None,
            };
            session.recompute_layout();
            session.render_if_needed(d2d, true)?;
            Ok(session)
        })();

        match setup_res {
            Ok(session) => {
                info!(
                    module = MODULE_NAME,
                    action = "start_crop_overlay",
                    target_hwnd = target_hwnd.as_i64(),
                    overlay_hwnd = session.window.hwnd_id().as_i64(),
                    candidate_count = session.candidates.len(),
                    phase = ?session.phase,
                    temporarily_revealed_pip_source,
                    "Opened interactive magnetic region crop selector overlay"
                );
                self.active = Some(session);
                Ok(())
            }
            Err(err) => {
                if temporarily_revealed_pip_source && is_valid_window(target_hwnd) {
                    let _ = registry.enter_pip_keepalive_hide(target_hwnd);
                }
                Err(err)
            }
        }
    }

    /// Queries live `GetCursorPos` and advances pointer gestures, keyboard shortcuts, and rendering.
    pub fn tick(
        &mut self,
        d2d: &mut D2dContext,
        config: &AppConfig,
        pip: &mut PipManager,
        registry: &mut WindowStateRegistry,
    ) -> Win32Result<Option<CropOutcome>> {
        if !self.is_active() {
            return Ok(None);
        }

        let mut pt = POINT::default();
        unsafe { GetCursorPos(&mut pt) }.map_err(|source| Win32Error::WinApi {
            context: "GetCursorPos(CropSelectorOverlay::tick)",
            source,
        })?;
        self.tick_with_cursor(d2d, (pt.x, pt.y), config, pip, registry)
    }

    /// Deterministic cursor-driven tick advancing pointer gestures, keyboard shortcuts, and rendering.
    pub fn tick_with_cursor(
        &mut self,
        d2d: &mut D2dContext,
        cursor_screen: (i32, i32),
        config: &AppConfig,
        pip: &mut PipManager,
        registry: &mut WindowStateRegistry,
    ) -> Win32Result<Option<CropOutcome>> {
        let Some(target_hwnd) = self.active_target_hwnd() else {
            return Ok(None);
        };

        if !is_valid_window(target_hwnd) {
            self.on_target_destroyed(target_hwnd);
            registry.on_window_destroyed(target_hwnd);
            pip.on_target_destroyed(target_hwnd, registry);
            return Ok(None);
        }

        let mut pending_cmd: Option<PendingGestureCommand> = None;

        if let Some(session) = self.active.as_mut() {
            let origin = (session.visible_bounds.left, session.visible_bounds.top);
            let events = session.window.drain_input_events();
            let mut saw_pointer_event = false;

            for ev in events {
                match ev {
                    LayeredInputEvent::MouseMove { x, y } => {
                        saw_pointer_event = true;
                        let pt = (origin.0.saturating_add(x), origin.1.saturating_add(y));
                        session.on_pointer_move(pt);
                    }
                    LayeredInputEvent::MouseLeave => {
                        if session.gesture.is_none() {
                            session.hovered_button = None;
                            session.hovered_handle = None;
                        }
                    }
                    LayeredInputEvent::MouseDown { button, x, y } => {
                        saw_pointer_event = true;
                        if button == OverlayMouseButton::Left {
                            session.window.begin_mouse_capture();
                            let pt = (origin.0.saturating_add(x), origin.1.saturating_add(y));
                            session.on_left_down(pt);
                        }
                    }
                    LayeredInputEvent::MouseUp { button, x, y } => {
                        saw_pointer_event = true;
                        match button {
                            OverlayMouseButton::Right => {
                                session.window.end_mouse_capture();
                                pending_cmd = Some(PendingGestureCommand::Cancel);
                                break;
                            }
                            OverlayMouseButton::Left => {
                                session.window.end_mouse_capture();
                                let pt = (origin.0.saturating_add(x), origin.1.saturating_add(y));
                                if let Some(cmd) = session.on_left_up(pt) {
                                    pending_cmd = Some(cmd);
                                    break;
                                }
                            }
                            OverlayMouseButton::Middle => {}
                        }
                    }
                    LayeredInputEvent::CaptureLost => {
                        session.window.end_mouse_capture();
                        if session.gesture.is_some() {
                            let _ = session.on_left_up(cursor_screen);
                        }
                    }
                    LayeredInputEvent::HotKey { id } => {
                        if id == CROP_HOTKEY_ID_CANCEL {
                            session.window.end_mouse_capture();
                            pending_cmd = Some(PendingGestureCommand::Cancel);
                            break;
                        } else if id == CROP_HOTKEY_ID_CONFIRM {
                            session.window.end_mouse_capture();
                            pending_cmd = Some(PendingGestureCommand::Confirm);
                            break;
                        }
                    }
                    LayeredInputEvent::MouseWheel { .. } | LayeredInputEvent::Timer { .. } => {}
                }
            }

            if pending_cmd.is_none() && !saw_pointer_event {
                session.on_pointer_move(cursor_screen);
            }

            // Fallback edge-triggered polling only for keys whose scoped RegisterHotKey failed.
            let esc_down = is_vk_down(i32::from(VK_ESCAPE.0));
            let ret_down = is_vk_down(i32::from(VK_RETURN.0));
            if pending_cmd.is_none() {
                if !session.registered_esc_hotkey && !session.escape_was_down && esc_down {
                    pending_cmd = Some(PendingGestureCommand::Cancel);
                } else if !session.registered_enter_hotkey && !session.return_was_down && ret_down {
                    pending_cmd = Some(PendingGestureCommand::Confirm);
                }
            }
            session.escape_was_down = esc_down;
            session.return_was_down = ret_down;
        }

        match pending_cmd {
            Some(PendingGestureCommand::Confirm) => {
                return self.confirm_active(d2d, config, pip, registry);
            }
            Some(PendingGestureCommand::ResetFull) => {
                return self.reset_full_active(d2d, pip, registry);
            }
            Some(PendingGestureCommand::Cancel) => {
                return self.cancel_active(registry);
            }
            None => {}
        }

        if let Some(session) = self.active.as_mut() {
            session.render_if_needed(d2d, false)?;
        }

        Ok(None)
    }

    /// Confirms the current selection, applies it to [`PipManager`], and closes the crop overlay.
    pub fn confirm_active(
        &mut self,
        d2d: &mut D2dContext,
        config: &AppConfig,
        pip: &mut PipManager,
        registry: &mut WindowStateRegistry,
    ) -> Win32Result<Option<CropOutcome>> {
        let Some(session) = self.active.take() else {
            return Ok(None);
        };

        let target_hwnd = session.target_hwnd;
        let visible_bounds = session.visible_bounds;
        let selection_screen = match session.current_selection_screen_rect() {
            Some(sel) => sel,
            None => visible_bounds,
        };
        let temporarily_revealed = session.temporarily_revealed_pip_source;

        // Destroy the crop selector window before querying/mutating PiP or re-hiding source.
        drop(session);

        if !is_valid_window(target_hwnd) {
            registry.on_window_destroyed(target_hwnd);
            pip.on_target_destroyed(target_hwnd, registry);
            return Err(Win32Error::InvalidWindow(target_hwnd));
        }

        let raw_window_rect = get_window_rect_raw(target_hwnd)?;
        let crop = match screen_selection_to_normalized_crop(selection_screen, raw_window_rect) {
            Some(c) => c,
            None => NormalizedCropRect {
                x: 0.0,
                y: 0.0,
                width: 1.0,
                height: 1.0,
            },
        };

        if pip.has_pip(target_hwnd) {
            pip.set_crop_rect(target_hwnd, Some(crop.clone()))?;
            let pip_wants_hide = pip
                .pip_session_snapshot(target_hwnd)
                .is_some_and(|s| s.hide_original_active);
            if (temporarily_revealed || pip_wants_hide)
                && !registry
                    .entry(target_hwnd)
                    .is_some_and(|e| e.pip_hidden_active)
            {
                registry.enter_pip_keepalive_hide(target_hwnd)?;
            }
        } else {
            let _ = pip.toggle_pip(d2d, target_hwnd, Some(crop.clone()), config, registry)?;
        }

        info!(
            module = MODULE_NAME,
            action = "confirm_crop",
            target_hwnd = target_hwnd.as_i64(),
            crop_x = crop.x,
            crop_y = crop.y,
            crop_w = crop.width,
            crop_h = crop.height,
            "Confirmed region crop and synchronized with PipManager"
        );

        Ok(Some(CropOutcome::Confirmed { target_hwnd, crop }))
    }

    /// Alias for [`Self::confirm_active`].
    pub fn confirm_selection(
        &mut self,
        d2d: &mut D2dContext,
        config: &AppConfig,
        pip: &mut PipManager,
        registry: &mut WindowStateRegistry,
    ) -> Win32Result<Option<CropOutcome>> {
        self.confirm_active(d2d, config, pip, registry)
    }

    fn reset_full_active(
        &mut self,
        d2d: &mut D2dContext,
        pip: &mut PipManager,
        registry: &mut WindowStateRegistry,
    ) -> Win32Result<Option<CropOutcome>> {
        let Some(target_hwnd) = self.active_target_hwnd() else {
            return Ok(None);
        };

        if pip.has_pip(target_hwnd) {
            let Some(session) = self.active.take() else {
                return Ok(None);
            };
            let temporarily_revealed = session.temporarily_revealed_pip_source;
            drop(session);

            if !is_valid_window(target_hwnd) {
                registry.on_window_destroyed(target_hwnd);
                pip.on_target_destroyed(target_hwnd, registry);
                return Err(Win32Error::InvalidWindow(target_hwnd));
            }

            pip.set_crop_rect(target_hwnd, None)?;
            let pip_wants_hide = pip
                .pip_session_snapshot(target_hwnd)
                .is_some_and(|s| s.hide_original_active);
            if (temporarily_revealed || pip_wants_hide)
                && !registry
                    .entry(target_hwnd)
                    .is_some_and(|e| e.pip_hidden_active)
            {
                registry.enter_pip_keepalive_hide(target_hwnd)?;
            }

            info!(
                module = MODULE_NAME,
                action = "reset_full_crop",
                target_hwnd = target_hwnd.as_i64(),
                "Cleared custom PiP crop back to full-window view"
            );
            return Ok(Some(CropOutcome::ResetFull { target_hwnd }));
        }

        if let Some(session) = self.active.as_mut() {
            session.phase = CropInteractionPhase::FineTune;
            session.selection = Some(session.visible_bounds);
            session.hovered_block = None;
            session.gesture = None;
            session.recompute_layout();
            session.render_if_needed(d2d, false)?;
            debug!(
                module = MODULE_NAME,
                action = "reset_selection_to_visible_bounds",
                target_hwnd = target_hwnd.as_i64(),
                "Reset live crop selection to full visible window bounds"
            );
        }

        Ok(None)
    }

    /// Cancels the active crop session, restoring keep-alive source hiding if needed.
    pub fn cancel_active(
        &mut self,
        registry: &mut WindowStateRegistry,
    ) -> Win32Result<Option<CropOutcome>> {
        let Some(session) = self.active.take() else {
            return Ok(None);
        };

        let target_hwnd = session.target_hwnd;
        let temporarily_revealed = session.temporarily_revealed_pip_source;
        drop(session);

        if temporarily_revealed
            && is_valid_window(target_hwnd)
            && !registry
                .entry(target_hwnd)
                .is_some_and(|e| e.pip_hidden_active)
        {
            registry.enter_pip_keepalive_hide(target_hwnd)?;
        }

        info!(
            module = MODULE_NAME,
            action = "cancel_crop",
            target_hwnd = target_hwnd.as_i64(),
            rehidden = temporarily_revealed,
            "Cancelled region crop session"
        );

        Ok(Some(CropOutcome::Cancelled { target_hwnd }))
    }

    /// Alias for [`Self::cancel_active`].
    pub fn cancel_selection(
        &mut self,
        registry: &mut WindowStateRegistry,
    ) -> Win32Result<Option<CropOutcome>> {
        self.cancel_active(registry)
    }

    /// Tears down the crop overlay immediately if `hwnd` matches the active target window.
    pub fn on_target_destroyed(&mut self, hwnd: HwndId) {
        if self.active.as_ref().is_some_and(|s| s.target_hwnd == hwnd) {
            self.active = None;
            debug!(
                module = MODULE_NAME,
                action = "target_destroyed",
                target_hwnd = hwnd.as_i64(),
                "Closed crop selector after target window destruction"
            );
        }
    }

    /// Closes any active crop overlay and re-hides temporarily revealed PiP source windows.
    pub fn shutdown_all(&mut self, registry: &mut WindowStateRegistry) {
        let _ = self.cancel_active(registry);
    }
}
