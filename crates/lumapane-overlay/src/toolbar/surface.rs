use lumapane_core::{
    HoverToolbarConfig, HwndId, RectI32, ToolbarButtonId, ToolbarTheme,
};
use lumapane_win32::{
    is_valid_window,
    scale_dip_to_px, scale_dip_to_px_f32, Win32Error, Win32Result,
};
use tracing::trace;
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING,
};
use windows::Win32::UI::WindowsAndMessaging::HWND_TOPMOST;

use crate::d2d::{D2dContext, PixelSize};
use crate::layered_hwnd::{
    LayeredSurfaceWindow, LayeredWindowOptions, OverlayCursorKind,
};

use super::probe::{clamp_position_to_work_area, is_overlay_above_target};
use super::render_capsule::*;
use super::render_subpanel::draw_subpanel_frame;
use super::types::*;
use super::HoverToolbarOverlay;

impl HoverToolbarOverlay {
    pub(super) fn commit_capsule_surface(
        &mut self,
        d2d: &mut D2dContext,
        layout: &CapsuleLayout,
        theme: ToolbarTheme,
        state: &ToolbarTargetState,
        hovered_button: Option<ToolbarButtonId>,
    ) -> Win32Result<()> {
        let needs_create = match self.toolbar_window.as_ref() {
            Some(existing) => !is_valid_window(existing.hwnd_id()),
            None => true,
        };
        if needs_create {
            self.toolbar_window = Some(LayeredSurfaceWindow::create(MAIN_TOOLBAR_WINDOW_OPTIONS)?);
            self.last_capsule_key = None;
        }

        let button_states: Vec<(ToolbarButtonId, bool)> = layout
            .buttons
            .iter()
            .map(|slot| (slot.id, state.is_button_active(slot.id)))
            .collect();

        let resolved_theme = resolve_toolbar_theme_live(theme);
        let cache_key = MainCapsuleCacheKey {
            size: layout.size,
            dpi: layout.dpi,
            theme: resolved_theme,
            buttons: button_states,
            hovered_button,
            opacity_percent: state.opacity_percent,
        };

        let was_visible = self
            .toolbar_window
            .as_ref()
            .is_some_and(LayeredSurfaceWindow::is_visible);

        if self.last_capsule_key.as_ref() == Some(&cache_key)
            && self
                .toolbar_window
                .as_ref()
                .and_then(LayeredSurfaceWindow::size_px)
                == Some(layout.size)
        {
            if let Some(win) = self.toolbar_window.as_mut() {
                win.move_without_redraw(
                    layout.screen_rect.left,
                    layout.screen_rect.top,
                    Some(HWND_TOPMOST),
                    true,
                )?;
                if !was_visible {
                    let _ = win.drain_input_events();
                }
            }
        } else {
            let font_px = scale_dip_to_px_f32(11.0, layout.dpi).max(9.0);
            let text_format = d2d.create_text_format(UI_FONT_FAMILY, font_px, true)?;
            let _ = unsafe { text_format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER) };
            let _ = unsafe { text_format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER) };

            if let Some(win) = self.toolbar_window.as_mut() {
                win.render_and_commit(
                    d2d,
                    layout.screen_rect.left,
                    layout.screen_rect.top,
                    layout.size,
                    255,
                    Some(HWND_TOPMOST),
                    true,
                    |rt, _dw, canvas_size| {
                        draw_main_capsule_frame(
                            rt,
                            canvas_size,
                            layout,
                            resolved_theme,
                            state,
                            hovered_button,
                            &text_format,
                        )
                    },
                )?;
                if !was_visible {
                    let _ = win.drain_input_events();
                }
            }
            self.last_capsule_key = Some(cache_key);
            self.capsule_redraws = self.capsule_redraws.saturating_add(1);
            trace!(
                module = MODULE_NAME,
                action = "render_main_capsule",
                width = layout.size.width,
                height = layout.size.height,
                redraws = self.capsule_redraws,
                "Rendered and committed main hover toolbar capsule"
            );
        }

        if let Some(win) = self.toolbar_window.as_ref() {
            win.set_cursor(if hovered_button.is_some() {
                OverlayCursorKind::Hand
            } else {
                OverlayCursorKind::Arrow
            });
        }
        self.capsule_layout = Some(layout.clone());
        Ok(())
    }

    pub(super) fn commit_subpanel_surface(
        &mut self,
        d2d: &mut D2dContext,
        layout: &SubPanelLayout,
        theme: ToolbarTheme,
        state: &ToolbarTargetState,
        hovered_discrete: Option<SubPanelDiscreteControl>,
    ) -> Win32Result<()> {
        let needs_create = match self.subpanel_window.as_ref() {
            Some(existing) => !is_valid_window(existing.hwnd_id()),
            None => true,
        };
        if needs_create {
            self.subpanel_window = Some(LayeredSurfaceWindow::create(SUBPANEL_WINDOW_OPTIONS)?);
            self.last_subpanel_key = None;
        }

        let resolved_theme = resolve_toolbar_theme_live(theme);
        let cache_key = SubPanelCacheKey {
            size: layout.size,
            dpi: layout.dpi,
            theme: resolved_theme,
            kind: layout.kind,
            hovered_discrete,
            opacity_percent: state.opacity_percent,
            click_through: state.click_through,
            pip_interact: state.pip_interact,
            pip_hide_original: state.pip_hide_original,
            shader_effects: state.shader_effects,
            acrylic_active: state.acrylic_active,
            paper_warmth: state.paper_warmth,
            acrylic_opacity_percent: state.acrylic_opacity_percent,
            acrylic_blur_radius: state.acrylic_blur_radius,
            spotlight_scope: state.spotlight_scope,
            spotlight_shape: state.spotlight_shape,
            spotlight_circle_radius_px: state.spotlight_circle_radius_px,
            spotlight_dim_opacity_percent: state.spotlight_dim_opacity_percent,
        };

        let was_visible = self
            .subpanel_window
            .as_ref()
            .is_some_and(LayeredSurfaceWindow::is_visible);

        if self.last_subpanel_key == Some(cache_key)
            && self
                .subpanel_window
                .as_ref()
                .and_then(LayeredSurfaceWindow::size_px)
                == Some(layout.size)
        {
            if let Some(sub_win) = self.subpanel_window.as_mut() {
                sub_win.move_without_redraw(
                    layout.screen_rect.left,
                    layout.screen_rect.top,
                    Some(HWND_TOPMOST),
                    true,
                )?;
                if !was_visible {
                    let _ = sub_win.drain_input_events();
                }
            }
        } else {
            let label_font_px = scale_dip_to_px_f32(12.0, layout.dpi).max(10.0);
            let label_format = d2d.create_text_format(UI_FONT_FAMILY, label_font_px, false)?;
            let _ = unsafe { label_format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING) };
            let _ =
                unsafe { label_format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER) };

            let value_format = d2d.create_text_format(UI_FONT_FAMILY, label_font_px, true)?;
            let _ = unsafe { value_format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_TRAILING) };
            let _ =
                unsafe { value_format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER) };

            if let Some(sub_win) = self.subpanel_window.as_mut() {
                sub_win.render_and_commit(
                    d2d,
                    layout.screen_rect.left,
                    layout.screen_rect.top,
                    layout.size,
                    255,
                    Some(HWND_TOPMOST),
                    true,
                    |rt, _dw, canvas_size| {
                        draw_subpanel_frame(
                            rt,
                            canvas_size,
                            layout,
                            resolved_theme,
                            state,
                            hovered_discrete,
                            &label_format,
                            &value_format,
                        )
                    },
                )?;
                if !was_visible {
                    let _ = sub_win.drain_input_events();
                }
            }
            self.last_subpanel_key = Some(cache_key);
            self.subpanel_redraws = self.subpanel_redraws.saturating_add(1);
            trace!(
                module = MODULE_NAME,
                action = "render_subpanel",
                kind = ?layout.kind,
                width = layout.size.width,
                height = layout.size.height,
                redraws = self.subpanel_redraws,
                "Rendered and committed secondary hover toolbar sub-panel"
            );
        }

        if let Some(sub_win) = self.subpanel_window.as_ref() {
            sub_win.set_cursor(if hovered_discrete.is_some() || self.active_drag.is_some() {
                OverlayCursorKind::Hand
            } else {
                OverlayCursorKind::Arrow
            });
        }
        self.subpanel_layout = Some(layout.clone());
        Ok(())
    }

    pub(super) fn hide_subpanel_only(&mut self) -> Win32Result<()> {
        self.active_subpanel = None;
        self.subpanel_layout = None;
        self.pressed_subpanel_control = None;
        self.active_drag = None;
        self.last_drag_opacity_percent = None;
        self.last_drag_u8 = None;
        self.last_drag_u32 = None;
        if let Some(sub) = self.subpanel_window.as_ref() {
            sub.end_mouse_capture();
            let _ = sub.drain_input_events();
        }
        self.hide_subpanel_window_handle()
    }

    pub(super) fn hide_main_window_handle(&mut self) -> Win32Result<()> {
        let hide_res = match self.toolbar_window.as_mut() {
            Some(win) => win.hide(),
            None => return Ok(()),
        };
        match hide_res {
            Ok(()) => Ok(()),
            Err(Win32Error::InvalidWindow(_)) => {
                self.toolbar_window = None;
                self.last_capsule_key = None;
                Ok(())
            }
            Err(err) => Err(err),
        }
    }

    pub(super) fn hide_subpanel_window_handle(&mut self) -> Win32Result<()> {
        let hide_res = match self.subpanel_window.as_mut() {
            Some(win) => win.hide(),
            None => return Ok(()),
        };
        match hide_res {
            Ok(()) => Ok(()),
            Err(Win32Error::InvalidWindow(_)) => {
                self.subpanel_window = None;
                self.last_subpanel_key = None;
                Ok(())
            }
            Err(err) => Err(err),
        }
    }

    pub(super) fn hide_trigger_indicator_handle(&mut self) -> Win32Result<()> {
        let hide_res = match self.trigger_indicator_window.as_mut() {
            Some(win) => win.hide(),
            None => return Ok(()),
        };
        match hide_res {
            Ok(()) => Ok(()),
            Err(Win32Error::InvalidWindow(_)) => {
                self.trigger_indicator_window = None;
                self.indicator_screen_rect = None;
                Ok(())
            }
            Err(err) => Err(err),
        }
    }

    pub(super) fn clear_tooltip_state(&mut self) {
        self.tooltip_hover_button = None;
        self.tooltip_hover_started_ms = None;
        self.tooltip_visible_text = None;
        self.tooltip_screen_rect = None;
    }

    pub(super) fn hide_tooltip_handle(&mut self) -> Win32Result<()> {
        let hide_res = match self.tooltip_window.as_mut() {
            Some(win) => win.hide(),
            None => return Ok(()),
        };
        match hide_res {
            Ok(()) => Ok(()),
            Err(Win32Error::InvalidWindow(_)) => {
                self.tooltip_window = None;
                self.tooltip_visible_text = None;
                self.tooltip_screen_rect = None;
                Ok(())
            }
            Err(err) => Err(err),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn show_clickable_top_edge_cue(
        &mut self,
        d2d: &mut D2dContext,
        target_hwnd: HwndId,
        cue_rect: RectI32,
        dpi: u32,
        toolbar_cfg: &HoverToolbarConfig,
        hovered: bool,
        pressed: bool,
    ) -> Win32Result<()> {
        let appearance = CueAppearance::from_config(toolbar_cfg);
        self.commit_cue_surface(
            d2d,
            target_hwnd,
            cue_rect,
            dpi,
            toolbar_cfg.theme,
            appearance,
            true,
            hovered,
            pressed,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn commit_cue_surface(
        &mut self,
        d2d: &mut D2dContext,
        target_hwnd: HwndId,
        next_rect: RectI32,
        dpi: u32,
        theme: ToolbarTheme,
        appearance: CueAppearance,
        interactive: bool,
        hovered: bool,
        pressed: bool,
    ) -> Win32Result<()> {
        let needs_create = match self.trigger_indicator_window.as_ref() {
            Some(existing) => !is_valid_window(existing.hwnd_id()),
            None => true,
        };
        if needs_create {
            self.trigger_indicator_window =
                Some(LayeredSurfaceWindow::create(TRIGGER_CUE_WINDOW_OPTIONS)?);
            self.last_cue_key = None;
        }

        let desired_click_through = !interactive;
        let desired_cursor = if interactive {
            OverlayCursorKind::Hand
        } else {
            OverlayCursorKind::Arrow
        };
        if let Some(cue_win) = self.trigger_indicator_window.as_mut() {
            if cue_win.is_click_through() != desired_click_through {
                cue_win.set_click_through(desired_click_through)?;
            }
            cue_win.set_cursor(desired_cursor);
        }

        let w = next_rect.width().max(1);
        let h = next_rect.height().max(1);
        let size = PixelSize::new_clamped(w as u32, h as u32);
        let resolved_theme = resolve_toolbar_theme_live(theme);
        let cache_key = CueRenderCacheKey {
            size,
            dpi,
            theme: resolved_theme,
            appearance,
            interactive,
            hovered,
            pressed,
        };
        let was_visible = self
            .trigger_indicator_window
            .as_ref()
            .is_some_and(LayeredSurfaceWindow::is_visible);
        let above_target = self
            .trigger_indicator_window
            .as_ref()
            .is_some_and(|win| is_overlay_above_target(win.hwnd_id(), target_hwnd));

        if was_visible
            && above_target
            && self.indicator_screen_rect == Some(next_rect)
            && self.last_cue_key == Some(cache_key)
            && self
                .trigger_indicator_window
                .as_ref()
                .and_then(LayeredSurfaceWindow::size_px)
                == Some(size)
        {
            return Ok(());
        }

        if let Some(cue_win) = self.trigger_indicator_window.as_mut() {
            if self.last_cue_key == Some(cache_key) && cue_win.size_px() == Some(size) {
                cue_win.move_without_redraw(
                    next_rect.left,
                    next_rect.top,
                    Some(HWND_TOPMOST),
                    true,
                )?;
            } else {
                cue_win.render_and_commit(
                    d2d,
                    next_rect.left,
                    next_rect.top,
                    size,
                    255,
                    Some(HWND_TOPMOST),
                    true,
                    |rt, _dw, canvas_size| {
                        draw_collapsed_chevron_cue(
                            rt,
                            canvas_size,
                            dpi,
                            resolved_theme,
                            appearance,
                            interactive,
                            hovered,
                            pressed,
                        )
                    },
                )?;
            }
            if !was_visible {
                let _ = cue_win.drain_input_events();
            }
        }
        self.last_cue_key = Some(cache_key);
        self.indicator_screen_rect = Some(next_rect);
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn sync_button_tooltip(
        &mut self,
        d2d: &mut D2dContext,
        now_ms: u64,
        hovered_button: Option<ToolbarButtonId>,
        capsule: &CapsuleLayout,
        work_rect: RectI32,
        dpi: u32,
        theme: ToolbarTheme,
    ) -> Win32Result<()> {
        if self.active_drag.is_some() || self.pressed_toolbar_button.is_some() {
            self.clear_tooltip_state();
            return self.hide_tooltip_handle();
        }

        let Some(btn) = hovered_button else {
            self.clear_tooltip_state();
            return self.hide_tooltip_handle();
        };

        let started_ms = if self.tooltip_hover_button == Some(btn) {
            *self.tooltip_hover_started_ms.get_or_insert(now_ms)
        } else {
            self.tooltip_hover_button = Some(btn);
            self.tooltip_hover_started_ms = Some(now_ms);
            self.tooltip_visible_text = None;
            self.tooltip_screen_rect = None;
            let _ = self.hide_tooltip_handle();
            now_ms
        };

        if now_ms.saturating_sub(started_ms) < TOOLTIP_HOVER_DELAY_MS {
            return Ok(());
        }

        let Some(slot) = capsule.button_slot(btn) else {
            self.clear_tooltip_state();
            return self.hide_tooltip_handle();
        };
        let label = toolbar_button_tooltip_label(btn);
        let mut anchor_for_tip = slot.screen_rect;
        if let Some(sub) = self.active_subpanel.and(self.subpanel_layout.as_ref()) {
            let total_h_est = scale_dip_to_px(26.0, dpi).max(20);
            let gap_est = scale_dip_to_px(TOOLTIP_GAP_DIP, dpi).max(3);
            if anchor_for_tip
                .top
                .saturating_sub(total_h_est)
                .saturating_sub(gap_est)
                < work_rect.top
            {
                anchor_for_tip.bottom = anchor_for_tip.bottom.max(sub.screen_rect.bottom);
            }
        }
        let rect = render_tooltip_pill(
            &mut self.tooltip_window,
            TOOLBAR_TOOLTIP_WINDOW_OPTIONS,
            d2d,
            label,
            anchor_for_tip,
            work_rect,
            dpi,
            theme,
            self.tooltip_visible_text.as_deref(),
            self.tooltip_screen_rect,
        )?;
        self.tooltip_visible_text = Some(label.to_string());
        self.tooltip_screen_rect = Some(rect);
        Ok(())
    }

}

const fn toolbar_button_tooltip_label(button: ToolbarButtonId) -> &'static str {
    match button {
        ToolbarButtonId::Pip => "画中画 (PiP)",
        ToolbarButtonId::Dark => "视觉滤镜",
        ToolbarButtonId::Topmost => "置顶窗口",
        ToolbarButtonId::Anchor => "悬浮锚点",
        ToolbarButtonId::Spotlight => "聚光灯专注",
        ToolbarButtonId::Opacity => "窗口透明度",
    }
}

/// Renders or repositions a click-through, non-activating Direct2D tooltip pill anchored above
/// `anchor_rect` (or below when near the top of `work_rect`), shared by HoverToolbar and PipMiniBar.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_tooltip_pill(
    window_slot: &mut Option<LayeredSurfaceWindow>,
    window_options: LayeredWindowOptions,
    d2d: &mut D2dContext,
    text: &str,
    anchor_rect: RectI32,
    work_rect: RectI32,
    dpi: u32,
    theme: ToolbarTheme,
    prev_text: Option<&str>,
    prev_rect: Option<RectI32>,
) -> Win32Result<RectI32> {
    let char_units: f32 = text
        .chars()
        .map(|ch| if ch.is_ascii() { 0.6 } else { 1.05 })
        .sum();
    let pad_x_dip = 10.0;
    let font_dip = 11.5;
    let total_w = scale_dip_to_px((char_units * font_dip + pad_x_dip * 2.0).max(56.0), dpi).max(48);
    let total_h = scale_dip_to_px(26.0, dpi).max(20);
    let gap = scale_dip_to_px(TOOLTIP_GAP_DIP, dpi).max(3);

    let anchor_cx = anchor_rect.left.saturating_add(anchor_rect.width() / 2);
    let raw_x = anchor_cx.saturating_sub(total_w / 2);
    let above_y = anchor_rect.top.saturating_sub(total_h).saturating_sub(gap);
    let raw_y = if above_y >= work_rect.top {
        above_y
    } else {
        anchor_rect.bottom.saturating_add(gap)
    };
    let (sx, sy) = clamp_position_to_work_area(raw_x, raw_y, total_w, total_h, work_rect);
    let next_rect = RectI32::new(sx, sy, sx.saturating_add(total_w), sy.saturating_add(total_h));
    let size = PixelSize::new_clamped(total_w as u32, total_h as u32);

    let needs_create = match window_slot.as_ref() {
        Some(existing) => !is_valid_window(existing.hwnd_id()),
        None => true,
    };
    if needs_create {
        *window_slot = Some(LayeredSurfaceWindow::create(window_options)?);
    }

    let already_visible = window_slot
        .as_ref()
        .is_some_and(LayeredSurfaceWindow::is_visible);
    if already_visible
        && prev_text == Some(text)
        && prev_rect == Some(next_rect)
        && window_slot.as_ref().and_then(LayeredSurfaceWindow::size_px) == Some(size)
    {
        if let Some(tip_win) = window_slot.as_mut() {
            tip_win.move_without_redraw(sx, sy, Some(HWND_TOPMOST), true)?;
        }
        return Ok(next_rect);
    }

    let font_px = scale_dip_to_px_f32(font_dip, dpi).max(10.0);
    let text_format = d2d.create_text_format(UI_FONT_FAMILY, font_px, false)?;
    let _ = unsafe { text_format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER) };
    let _ = unsafe { text_format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER) };

    if let Some(tip_win) = window_slot.as_mut() {
        tip_win.render_and_commit(
            d2d,
            sx,
            sy,
            size,
            245,
            Some(HWND_TOPMOST),
            true,
            |rt, _dw, canvas_size| draw_tooltip_pill_frame(rt, canvas_size, dpi, theme, text, &text_format),
        )?;
    }

    Ok(next_rect)
}

