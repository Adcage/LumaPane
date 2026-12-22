//! Direct2D anti-aliased rounded highlight border overlays for pinned topmost windows.
//!
//! Renders hollow outer borders strictly outside each target window's visible DWM frame
//! (`DWMWA_EXTENDED_FRAME_BOUNDS`) so interior client/caption content is never clipped.
//! Positions each `LumaPane.TopmostBorder` overlay immediately behind its target window in
//! Z-order (`SetWindowPos(border, target, ...)` -> `GW_HWNDNEXT`) so target context menus
//! and higher topmost windows remain unobstructed, while caching rendered DIB surfaces so
//! pure window translations execute with zero Direct2D redraws.

use std::collections::{HashMap, HashSet};

use lumapane_core::{parse_hex_rgb, HwndId, RectI32, TopmostConfig};
use lumapane_win32::{
    get_dpi_for_hwnd, get_extended_frame_bounds, hwnd_from_id, is_valid_window, is_window_cloaked,
    is_window_maximized, is_window_minimized, is_window_visible, query_window_corner_kind,
    scale_dip_to_px, Win32Error, Win32Result, WindowCornerKind,
};
use tracing::{debug, trace};
use windows::Win32::Graphics::Direct2D::Common::{D2D1_COLOR_F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{ID2D1DCRenderTarget, D2D1_ROUNDED_RECT};

use crate::d2d::{d2d_color_from_hex, D2dContext, PixelSize};
use crate::layered_hwnd::{LayeredSurfaceWindow, LayeredWindowOptions};

const MODULE_NAME: &str = "overlay::border";

const BORDER_WINDOW_OPTIONS: LayeredWindowOptions = LayeredWindowOptions {
    class_suffix: "TopmostBorder",
    click_through: true,
    topmost: true,
    exclude_from_capture: false,
};

/// Computed physical-pixel layout for a target window's outer highlight border.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BorderGeometry {
    /// Expanded screen-space rectangle `[L - pad, T - pad, R + pad, B + pad]`.
    pub overlay_rect: RectI32,
    /// Physical surface dimensions matching `overlay_rect`.
    pub overlay_size: PixelSize,
    /// Physical border stroke thickness (`>= 1` px).
    pub stroke_px: u32,
    /// Inner corner radius matching the target window's visible corner radius in physical pixels.
    pub inner_radius_px: f32,
    /// Stroke centerline corner radius (`inner_radius_px + stroke_px * 0.5`, or `0.0` when square).
    pub centerline_radius_px: f32,
}

/// Immutable cache key capturing every visual input that affects the rendered border bitmap.
///
/// Pure window translation changes screen `(x, y)` without changing any field in this key,
/// allowing `BorderOverlayManager` to skip Direct2D rendering and move via `SetWindowPos` alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BorderRenderCacheKey {
    /// Physical pixel dimensions of the expanded border surface.
    pub overlay_size: PixelSize,
    /// Physical stroke thickness in pixels.
    pub stroke_px: u32,
    /// Parsed 8-bit sRGB border color channels `(r, g, b)`.
    pub color_rgb: (u8, u8, u8),
    /// Canonical `f32::to_bits` representation of clamped border opacity (`0.0..=1.0`).
    pub opacity_bits: u32,
    /// Canonical `f32::to_bits` representation of the centerline corner radius in pixels.
    pub corner_radius_bits: u32,
}

struct BorderEntry {
    window: LayeredSurfaceWindow,
    last_render_key: Option<BorderRenderCacheKey>,
    redraw_count: u64,
}

/// Manages one `LumaPane.TopmostBorder` layered overlay per active pinned target window.
#[derive(Default)]
pub struct BorderOverlayManager {
    entries: HashMap<HwndId, BorderEntry>,
}

impl BorderOverlayManager {
    /// Creates an empty border overlay manager with no allocated Win32 surfaces.
    #[must_use]
    pub fn new() -> Self {
        Self {
            entries: HashMap::new(),
        }
    }

    /// Synchronizes visibility, geometry, rendered bitmap cache, and behind-target Z-order
    /// for `target_hwnd` under `config`.
    ///
    /// Automatically prunes and destroys the border overlay if `target_hwnd` is no longer a valid
    /// Win32 window, and hides it when disabled, minimized, hidden, cloaked, or auto-paused while
    /// maximized.
    pub fn sync_window_border(
        &mut self,
        d2d: &mut D2dContext,
        target_hwnd: HwndId,
        should_show: bool,
        config: &TopmostConfig,
    ) -> Win32Result<()> {
        if !is_valid_window(target_hwnd) {
            self.remove_window_border(target_hwnd);
            return Ok(());
        }

        let opacity_disabled = !config.border_opacity.is_finite() || config.border_opacity <= 0.0;
        if !should_show
            || !config.border_enabled
            || opacity_disabled
            || !is_window_visible(target_hwnd)
            || is_window_minimized(target_hwnd)
            || is_window_cloaked(target_hwnd)
            || (config.pause_when_maximized && is_window_maximized(target_hwnd))
        {
            return self.hide_window_border(target_hwnd);
        }

        let target_bounds = match get_extended_frame_bounds(target_hwnd) {
            Ok(bounds) => bounds,
            Err(Win32Error::InvalidWindow(_)) => {
                self.remove_window_border(target_hwnd);
                return Ok(());
            }
            Err(err) => return Err(err),
        };

        let dpi = get_dpi_for_hwnd(target_hwnd);
        let corner_kind = query_window_corner_kind(target_hwnd, config.adapt_rounded_corners);
        let Some(geometry) =
            compute_border_geometry(target_bounds, dpi, config.border_width, corner_kind)
        else {
            return self.hide_window_border(target_hwnd);
        };

        let overlay_size = geometry.overlay_size.validate()?;
        let color_rgb = parse_hex_rgb(&config.border_color)?;
        let clamped_opacity = config.border_opacity.clamp(0.0, 1.0);
        let stroke_color = d2d_color_from_hex(&config.border_color, clamped_opacity)?;
        let cache_key = BorderRenderCacheKey {
            overlay_size,
            stroke_px: geometry.stroke_px,
            color_rgb,
            opacity_bits: canonical_f32_bits(clamped_opacity),
            corner_radius_bits: canonical_f32_bits(geometry.centerline_radius_px),
        };

        let needs_create = match self.entries.get(&target_hwnd) {
            Some(existing) => !is_valid_window(existing.window.hwnd_id()),
            None => true,
        };
        if needs_create {
            let _ = self.entries.remove(&target_hwnd);
            let window = LayeredSurfaceWindow::create(BORDER_WINDOW_OPTIONS)?;
            debug!(
                module = MODULE_NAME,
                action = "create_border_overlay",
                target_hwnd = target_hwnd.as_i64(),
                border_hwnd = window.hwnd_id().as_i64(),
                "Created topmost highlight border overlay window"
            );
            self.entries.insert(
                target_hwnd,
                BorderEntry {
                    window,
                    last_render_key: None,
                    redraw_count: 0,
                },
            );
        }

        let insert_after = Some(hwnd_from_id(target_hwnd));
        let sync_res = if let Some(entry) = self.entries.get_mut(&target_hwnd) {
            if entry.last_render_key == Some(cache_key)
                && entry.window.size_px() == Some(overlay_size)
            {
                let res = entry.window.move_without_redraw(
                    geometry.overlay_rect.left,
                    geometry.overlay_rect.top,
                    insert_after,
                    true,
                );
                if res.is_ok() {
                    trace!(
                        module = MODULE_NAME,
                        action = "sync_border_cache_hit",
                        target_hwnd = target_hwnd.as_i64(),
                        border_hwnd = entry.window.hwnd_id().as_i64(),
                        x = geometry.overlay_rect.left,
                        y = geometry.overlay_rect.top,
                        "Moved border overlay with 0-pixel redraw cache hit"
                    );
                }
                res
            } else {
                let res = entry.window.render_and_commit(
                    d2d,
                    geometry.overlay_rect.left,
                    geometry.overlay_rect.top,
                    overlay_size,
                    255,
                    insert_after,
                    true,
                    |target, _dwrite, canvas_size| {
                        draw_border_stroke(
                            target,
                            canvas_size,
                            geometry.stroke_px,
                            stroke_color,
                            geometry.centerline_radius_px,
                        )
                    },
                );
                if res.is_ok() {
                    entry.last_render_key = Some(cache_key);
                    entry.redraw_count = entry.redraw_count.saturating_add(1);
                    trace!(
                        module = MODULE_NAME,
                        action = "sync_border_redrawn",
                        target_hwnd = target_hwnd.as_i64(),
                        border_hwnd = entry.window.hwnd_id().as_i64(),
                        width = overlay_size.width,
                        height = overlay_size.height,
                        stroke_px = geometry.stroke_px,
                        redraw_count = entry.redraw_count,
                        "Rendered and committed highlight border overlay"
                    );
                }
                res
            }
        } else {
            Ok(())
        };

        if let Err(err) = sync_res {
            if !is_valid_window(target_hwnd) {
                self.remove_window_border(target_hwnd);
                return Ok(());
            }
            return Err(err);
        }

        Ok(())
    }

    /// Reconciles all managed border overlays against the current active topmost window list and
    /// updated [`TopmostConfig`].
    ///
    /// Destroys and removes any stale border whose target is no longer in `active_topmost_hwnds`
    /// or no longer valid, hides all borders when `!config.border_enabled`, and re-renders active
    /// borders whose visual cache key changed.
    pub fn on_config_updated(
        &mut self,
        d2d: &mut D2dContext,
        active_topmost_hwnds: &[HwndId],
        config: &TopmostConfig,
    ) -> Win32Result<()> {
        let active_set: HashSet<HwndId> = active_topmost_hwnds.iter().copied().collect();
        self.entries
            .retain(|hwnd, _| active_set.contains(hwnd) && is_valid_window(*hwnd));

        let mut seen = HashSet::with_capacity(active_set.len());
        for &target_hwnd in active_topmost_hwnds {
            if !seen.insert(target_hwnd) {
                continue;
            }
            self.sync_window_border(d2d, target_hwnd, config.border_enabled, config)?;
        }

        Ok(())
    }

    /// Destroys and removes the border overlay associated with `target_hwnd`, if any.
    pub fn remove_window_border(&mut self, target_hwnd: HwndId) {
        if let Some(removed) = self.entries.remove(&target_hwnd) {
            debug!(
                module = MODULE_NAME,
                action = "remove_border_overlay",
                target_hwnd = target_hwnd.as_i64(),
                border_hwnd = removed.window.hwnd_id().as_i64(),
                "Removed and destroyed highlight border overlay"
            );
        }
    }

    /// Hides the border overlay for `target_hwnd` without destroying its cached surface.
    pub fn hide_window_border(&mut self, target_hwnd: HwndId) -> Win32Result<()> {
        let hide_res = match self.entries.get_mut(&target_hwnd) {
            Some(entry) => entry.window.hide(),
            None => return Ok(()),
        };

        match hide_res {
            Ok(()) => Ok(()),
            Err(Win32Error::InvalidWindow(_)) => {
                let _ = self.entries.remove(&target_hwnd);
                Ok(())
            }
            Err(err) => Err(err),
        }
    }

    /// Returns the count of managed border overlays that are currently visible on screen.
    #[must_use]
    pub fn active_visible_count(&self) -> usize {
        self.entries
            .values()
            .filter(|entry| entry.window.is_visible())
            .count()
    }

    /// Returns the owned `LumaPane.TopmostBorder` overlay [`HwndId`] for `target_hwnd`, if created.
    #[must_use]
    pub fn border_hwnd_for(&self, target_hwnd: HwndId) -> Option<HwndId> {
        self.entries
            .get(&target_hwnd)
            .map(|entry| entry.window.hwnd_id())
    }

    /// Returns the cumulative number of Direct2D redraws performed for `target_hwnd`'s border.
    #[must_use]
    pub fn redraw_count_for(&self, target_hwnd: HwndId) -> Option<u64> {
        self.entries
            .get(&target_hwnd)
            .map(|entry| entry.redraw_count)
    }

    /// Destroys and clears every managed border overlay window.
    pub fn shutdown_all(&mut self) {
        let count = self.entries.len();
        self.entries.clear();
        if count > 0 {
            debug!(
                module = MODULE_NAME,
                action = "shutdown_all_borders",
                destroyed_count = count,
                "Destroyed all managed highlight border overlays"
            );
        }
    }
}

/// Computes the outward-expanded physical pixel rectangle, stroke thickness, and rounded-corner
/// centerline radius for a target window.
///
/// Returns `None` when `target_bounds` has non-positive width or height or overflows `i32`.
#[must_use]
pub fn compute_border_geometry(
    target_bounds: RectI32,
    dpi: u32,
    border_width_dip: u8,
    corner_kind: WindowCornerKind,
) -> Option<BorderGeometry> {
    if target_bounds.width() <= 0 || target_bounds.height() <= 0 {
        return None;
    }

    let stroke_px = scale_dip_to_px(f32::from(border_width_dip), dpi).max(1) as u32;
    let pad = i32::try_from(stroke_px).ok()?;

    let left = target_bounds.left.checked_sub(pad)?;
    let top = target_bounds.top.checked_sub(pad)?;
    let right = target_bounds.right.checked_add(pad)?;
    let bottom = target_bounds.bottom.checked_add(pad)?;
    let overlay_rect = RectI32::new(left, top, right, bottom);

    let width = overlay_rect.width();
    let height = overlay_rect.height();
    if width <= 0 || height <= 0 {
        return None;
    }

    let overlay_size = PixelSize {
        width: width as u32,
        height: height as u32,
    };
    let inner_radius_px = corner_kind.radius_px(dpi).max(0.0);
    let half = (stroke_px as f32) * 0.5;
    let centerline_radius_px = if inner_radius_px > 0.0 {
        inner_radius_px + half
    } else {
        0.0
    };

    Some(BorderGeometry {
        overlay_rect,
        overlay_size,
        stroke_px,
        inner_radius_px,
        centerline_radius_px,
    })
}

fn canonical_f32_bits(value: f32) -> u32 {
    if value == 0.0 {
        0.0_f32.to_bits()
    } else {
        value.to_bits()
    }
}

fn draw_border_stroke(
    target: &ID2D1DCRenderTarget,
    canvas_size: PixelSize,
    stroke_px: u32,
    stroke_color: D2D1_COLOR_F,
    centerline_radius: f32,
) -> Win32Result<()> {
    let half = (stroke_px as f32) * 0.5;
    let rect = D2D_RECT_F {
        left: half,
        top: half,
        right: (canvas_size.width as f32) - half,
        bottom: (canvas_size.height as f32) - half,
    };

    let brush = unsafe { target.CreateSolidColorBrush(&stroke_color, None) }.map_err(|source| {
        Win32Error::WinApi {
            context: "ID2D1DCRenderTarget::CreateSolidColorBrush(Border)",
            source,
        }
    })?;

    if centerline_radius > 0.0 {
        let rounded = D2D1_ROUNDED_RECT {
            rect,
            radiusX: centerline_radius,
            radiusY: centerline_radius,
        };
        unsafe {
            target.DrawRoundedRectangle(&rounded, &brush, stroke_px as f32, None);
        }
    } else {
        unsafe {
            target.DrawRectangle(&rect, &brush, stroke_px as f32, None);
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use lumapane_win32::BASE_DPI;

    use super::*;
    use crate::d2d::PremultipliedDibSurface;

    #[test]
    fn compute_border_geometry_expands_outward_and_scales_corners_by_dpi() {
        let target = RectI32::new(100, 200, 500, 450);

        let geom_96 = compute_border_geometry(target, BASE_DPI, 2, WindowCornerKind::RoundDefault)
            .expect("valid 96 DPI geometry");
        assert_eq!(geom_96.stroke_px, 2);
        assert_eq!(geom_96.overlay_rect, RectI32::new(98, 198, 502, 452));
        assert_eq!(
            geom_96.overlay_size,
            PixelSize {
                width: 404,
                height: 254
            }
        );
        assert!((geom_96.inner_radius_px - 8.0).abs() < 1e-4);
        assert!((geom_96.centerline_radius_px - 9.0).abs() < 1e-4);

        let geom_144 = compute_border_geometry(target, 144, 2, WindowCornerKind::RoundSmall)
            .expect("valid 144 DPI geometry");
        assert_eq!(geom_144.stroke_px, 3);
        assert_eq!(geom_144.overlay_rect, RectI32::new(97, 197, 503, 453));
        assert!((geom_144.inner_radius_px - 6.0).abs() < 1e-4);
        assert!((geom_144.centerline_radius_px - 7.5).abs() < 1e-4);

        let geom_square = compute_border_geometry(target, 192, 0, WindowCornerKind::Square)
            .expect("zero DIP width clamps to 1px");
        assert_eq!(geom_square.stroke_px, 1);
        assert_eq!(geom_square.overlay_rect, RectI32::new(99, 199, 501, 451));
        assert_eq!(geom_square.inner_radius_px, 0.0);
        assert_eq!(geom_square.centerline_radius_px, 0.0);

        assert!(compute_border_geometry(
            RectI32::new(100, 100, 100, 200),
            BASE_DPI,
            2,
            WindowCornerKind::RoundDefault
        )
        .is_none());
        assert!(compute_border_geometry(
            RectI32::new(100, 200, 200, 150),
            BASE_DPI,
            2,
            WindowCornerKind::RoundDefault
        )
        .is_none());
    }

    #[test]
    fn draw_border_stroke_renders_hollow_square_and_rounded_frames_with_transparent_interior() {
        let mut d2d = D2dContext::new().expect("D2dContext::new");
        let stroke_color = d2d_color_from_hex("#3B82F6", 0.8).expect("valid hex color");

        // Square border: outer stroke is colored, interior [stroke_px..w-stroke_px] is [0,0,0,0].
        let size = PixelSize {
            width: 120,
            height: 80,
        };
        let mut square_dib = PremultipliedDibSurface::new(size).expect("square DIB");
        d2d.render_to_dib(&mut square_dib, |target, _dw, canvas_size| {
            draw_border_stroke(target, canvas_size, 4, stroke_color, 0.0)
        })
        .expect("render square border");

        assert_eq!(square_dib.pixel_bgra(60, 40), Some([0, 0, 0, 0]));
        assert_eq!(square_dib.pixel_bgra(4, 4), Some([0, 0, 0, 0]));
        assert_eq!(square_dib.pixel_bgra(115, 75), Some([0, 0, 0, 0]));

        let [b, g, r, a] = square_dib.pixel_bgra(60, 2).expect("top stroke pixel");
        assert!(
            (i32::from(b) - 197).abs() <= 4
                && (i32::from(g) - 104).abs() <= 4
                && (i32::from(r) - 47).abs() <= 4
                && (i32::from(a) - 204).abs() <= 4,
            "unexpected square top stroke premultiplied BGRA: [{b}, {g}, {r}, {a}]"
        );
        assert!(square_dib.pixel_bgra(0, 0).expect("square corner pixel")[3] > 180);

        // Rounded border: far corner (0, 0) stays transparent while side midpoints carry stroke.
        let mut rounded_dib = PremultipliedDibSurface::new(size).expect("rounded DIB");
        d2d.render_to_dib(&mut rounded_dib, |target, _dw, canvas_size| {
            draw_border_stroke(target, canvas_size, 4, stroke_color, 10.0)
        })
        .expect("render rounded border");

        assert_eq!(rounded_dib.pixel_bgra(60, 40), Some([0, 0, 0, 0]));
        assert_eq!(rounded_dib.pixel_bgra(0, 0), Some([0, 0, 0, 0]));
        assert_eq!(rounded_dib.pixel_bgra(119, 0), Some([0, 0, 0, 0]));
        let [rb, rg, rr, ra] = rounded_dib.pixel_bgra(60, 2).expect("rounded top stroke");
        assert!(
            (i32::from(rb) - 197).abs() <= 4
                && (i32::from(rg) - 104).abs() <= 4
                && (i32::from(rr) - 47).abs() <= 4
                && (i32::from(ra) - 204).abs() <= 4,
            "unexpected rounded top stroke premultiplied BGRA: [{rb}, {rg}, {rr}, {ra}]"
        );
    }

    #[test]
    fn canonical_f32_bits_normalizes_negative_zero() {
        assert_eq!(canonical_f32_bits(-0.0), canonical_f32_bits(0.0));
        assert_ne!(canonical_f32_bits(0.5), canonical_f32_bits(0.9));
    }
}
