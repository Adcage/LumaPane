//! Focus Spotlight shared mask renderer (`SpotlightMaskRenderer`), per-monitor surface pool
//! (`SpotlightSurfacePool`), and window/desktop adapters (`WindowSpotlightAdapter`,
//! `DesktopSpotlightAdapter`, exposed via [`SpotlightManager`]).
//!
//! Zero `WH_MOUSE_LL` hooks: smooth 60fps cursor tracking runs strictly on-demand via
//! `OverlayController::on_high_freq_cursor_tick` only when an active `Circle`/`ReadingRuler`
//! spotlight or laser pulse animation is running.

use std::collections::{HashMap, HashSet};
use std::mem::size_of;

use lumapane_core::{
    AppConfig, HwndId, RectI32, SpotlightScope, SpotlightShape, SPOTLIGHT_BAND_HEIGHT_MAX_PX,
    SPOTLIGHT_BAND_HEIGHT_MIN_PX, SPOTLIGHT_CIRCLE_RADIUS_MAX_PX, SPOTLIGHT_CIRCLE_RADIUS_MIN_PX,
    SPOTLIGHT_DIM_OPACITY_MAX_PERCENT, SPOTLIGHT_DIM_OPACITY_MIN_PERCENT, SPOTLIGHT_FEATHER_MAX_PX,
    SPOTLIGHT_FEATHER_MIN_PX,
};
use lumapane_win32::{
    get_dpi_for_hwnd, get_extended_frame_bounds, get_virtual_screen_bounds, get_window_class_name,
    hwnd_from_id, id_from_hwnd, is_valid_window, is_window_cloaked, is_window_minimized,
    is_window_visible, query_window_corner_kind, ToggleOrSet, Win32Error, Win32Result,
    WindowStateRegistry, LUMAPANE_OVERLAY_CLASS_PREFIX,
};
use tracing::{info, trace};
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_COLOR_F, D2D1_GRADIENT_STOP, D2D_POINT_2F, D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DCRenderTarget, ID2D1Factory1, ID2D1Geometry, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
    D2D1_COMBINE_MODE_EXCLUDE, D2D1_ELLIPSE, D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2,
    D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES, D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES,
    D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetTopWindow, GetWindow, GetWindowLongPtrW, IsWindowVisible, SetWindowPos, GWL_EXSTYLE,
    GW_HWNDNEXT, GW_HWNDPREV, HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, WS_EX_TOPMOST,
};

use crate::d2d::{d2d_color_rgba, D2dContext, PixelSize, PremultipliedDibSurface};
use crate::layered_hwnd::{LayeredSurfaceWindow, LayeredWindowOptions};

const MODULE_NAME: &str = "overlay::spotlight";

/// Duration (`750ms`) of the expanding cyan laser-ring pulse animation.
pub const SPOTLIGHT_PULSE_DURATION_MS: u64 = 750;
const PULSE_MAX_EXPAND_PX: f32 = 72.0;

const SPOTLIGHT_WINDOW_OPTIONS: LayeredWindowOptions = LayeredWindowOptions {
    class_suffix: "Spotlight",
    click_through: true,
    topmost: true,
    exclude_from_capture: false,
};

/// Active display monitor geometry in virtual desktop physical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActiveMonitor {
    /// Raw Win32 `HMONITOR` handle stored as `isize`.
    pub id: isize,
    /// Full physical monitor rectangle.
    pub monitor_rect: RectI32,
}

/// Enumerates all active monitors via `EnumDisplayMonitors` + `GetMonitorInfoW`, falling back to
/// the virtual desktop rectangle when enumeration yields no monitors.
#[must_use]
pub fn enumerate_active_monitors() -> Vec<ActiveMonitor> {
    unsafe extern "system" fn enum_proc(
        hmonitor: HMONITOR,
        _hdc: HDC,
        _rect: *mut RECT,
        lparam: LPARAM,
    ) -> BOOL {
        if lparam.0 == 0 || hmonitor.is_invalid() {
            return BOOL(1);
        }
        let out = unsafe { &mut *(lparam.0 as *mut Vec<ActiveMonitor>) };
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if unsafe { GetMonitorInfoW(hmonitor, &mut info).as_bool() } {
            let rect = RectI32::new(
                info.rcMonitor.left,
                info.rcMonitor.top,
                info.rcMonitor.right,
                info.rcMonitor.bottom,
            );
            if rect.width() > 0 && rect.height() > 0 {
                out.push(ActiveMonitor {
                    id: hmonitor.0 as isize,
                    monitor_rect: rect,
                });
            }
        }
        BOOL(1)
    }

    let mut monitors: Vec<ActiveMonitor> = Vec::new();
    let ptr = (&mut monitors as *mut Vec<ActiveMonitor>) as isize;
    let _ = unsafe { EnumDisplayMonitors(HDC::default(), None, Some(enum_proc), LPARAM(ptr)) };

    if monitors.is_empty() {
        let vscreen = get_virtual_screen_bounds();
        if vscreen.width() > 0 && vscreen.height() > 0 {
            monitors.push(ActiveMonitor {
                id: 1,
                monitor_rect: vscreen,
            });
        }
    }

    monitors
}

/// Complete rendering specification consumed by [`SpotlightMaskRenderer`].
#[derive(Debug, Clone, PartialEq)]
pub struct SpotlightRenderSpec {
    /// Physical screen bounds covered by this spotlight surface.
    pub surface_rect: RectI32,
    /// Mask geometry mode.
    pub shape: SpotlightShape,
    /// Dimming mask opacity (`0.0..=0.88`, where `0.0` draws only the transient pulse ring).
    pub dim_opacity: f32,
    /// Live screen-space cursor position for `Circle` / `ReadingRuler` / pulse rendering.
    pub cursor_screen: Option<(i32, i32)>,
    /// Outer spotlight circle radius in physical pixels.
    pub circle_radius_px: f32,
    /// Smooth edge feather width in physical pixels.
    pub feather_px: f32,
    /// Reading-ruler bright band height in physical pixels.
    pub band_height_px: f32,
    /// Whether to draw the 2px `#38BDF8` cyan laser ring / guide lines.
    pub laser_ring_enabled: bool,
    /// Normalized `0.0..=1.0` progress of the expanding presentation pulse ring, if active.
    pub pulse_progress: Option<f32>,
    /// Screen-space bounds of the window excluded from `WindowCutout` / `AutoDimInactive`.
    pub cutout_rect_screen: Option<RectI32>,
    /// Corner radius in physical pixels for the excluded window cutout.
    pub cutout_corner_radius_px: f32,
}

impl SpotlightRenderSpec {
    /// Derives a canonical cache key so static cutouts and non-cursor monitors avoid redraws.
    #[must_use]
    pub fn cache_key(&self) -> Option<SpotlightRenderCacheKey> {
        let w = self.surface_rect.width();
        let h = self.surface_rect.height();
        if w <= 0 || h <= 0 {
            return None;
        }
        let size = PixelSize {
            width: w as u32,
            height: h as u32,
        };

        let dim_opacity = if self.dim_opacity.is_finite() {
            self.dim_opacity.clamp(0.0, 0.95)
        } else {
            0.60
        };
        let circle_r = sanitize_pos(self.circle_radius_px, 150.0);
        let feather = sanitize_pos(self.feather_px, 48.0);
        let band_h = sanitize_pos(self.band_height_px, 110.0);
        let pulse_q = self
            .pulse_progress
            .filter(|p| p.is_finite())
            .map(|p| (p.clamp(0.0, 1.0) * 120.0).round() as u16);

        let cursor_local = match self.shape {
            SpotlightShape::Circle => self.cursor_screen.and_then(|(cx, cy)| {
                let reach = (circle_r + feather + PULSE_MAX_EXPAND_PX + 8.0).ceil() as i32;
                let expanded = RectI32::new(
                    self.surface_rect.left.saturating_sub(reach),
                    self.surface_rect.top.saturating_sub(reach),
                    self.surface_rect.right.saturating_add(reach),
                    self.surface_rect.bottom.saturating_add(reach),
                );
                if expanded.contains_point(cx, cy) {
                    Some((
                        cx.saturating_sub(self.surface_rect.left),
                        cy.saturating_sub(self.surface_rect.top),
                    ))
                } else {
                    None
                }
            }),
            SpotlightShape::ReadingRuler => self.cursor_screen.and_then(|(_cx, cy)| {
                let reach = (band_h * 0.5 + feather + 8.0).ceil() as i32;
                let min_y = self.surface_rect.top.saturating_sub(reach);
                let max_y = self.surface_rect.bottom.saturating_add(reach);
                if cy >= min_y && cy <= max_y {
                    Some((0, cy.saturating_sub(self.surface_rect.top)))
                } else {
                    None
                }
            }),
            SpotlightShape::WindowCutout | SpotlightShape::AutoDimInactive => {
                if pulse_q.is_some() {
                    self.cursor_screen.and_then(|(cx, cy)| {
                        let reach = (circle_r + PULSE_MAX_EXPAND_PX + 8.0).ceil() as i32;
                        let expanded = RectI32::new(
                            self.surface_rect.left.saturating_sub(reach),
                            self.surface_rect.top.saturating_sub(reach),
                            self.surface_rect.right.saturating_add(reach),
                            self.surface_rect.bottom.saturating_add(reach),
                        );
                        if expanded.contains_point(cx, cy) {
                            Some((
                                cx.saturating_sub(self.surface_rect.left),
                                cy.saturating_sub(self.surface_rect.top),
                            ))
                        } else {
                            None
                        }
                    })
                } else {
                    None
                }
            }
        };

        let cutout_local = match self.shape {
            SpotlightShape::WindowCutout | SpotlightShape::AutoDimInactive => self
                .cutout_rect_screen
                .and_then(|rc| rc.intersect(&self.surface_rect))
                .filter(|rc| rc.width() > 0 && rc.height() > 0)
                .map(|rc| {
                    (
                        rc.left.saturating_sub(self.surface_rect.left),
                        rc.top.saturating_sub(self.surface_rect.top),
                        rc.right.saturating_sub(self.surface_rect.left),
                        rc.bottom.saturating_sub(self.surface_rect.top),
                    )
                }),
            SpotlightShape::Circle | SpotlightShape::ReadingRuler => None,
        };

        Some(SpotlightRenderCacheKey {
            size,
            shape: self.shape,
            dim_opacity_bits: canonical_f32_bits(dim_opacity),
            cursor_local,
            circle_radius_bits: canonical_f32_bits(circle_r),
            feather_bits: canonical_f32_bits(feather),
            band_height_bits: canonical_f32_bits(band_h),
            laser_ring_enabled: self.laser_ring_enabled,
            pulse_quantized: pulse_q,
            cutout_local,
            cutout_corner_radius_bits: canonical_f32_bits(
                sanitize_pos(self.cutout_corner_radius_px, 0.0),
            ),
        })
    }
}

/// Immutable cache key avoiding redundant Direct2D draws on static cutouts and non-cursor monitors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SpotlightRenderCacheKey {
    pub size: PixelSize,
    pub shape: SpotlightShape,
    pub dim_opacity_bits: u32,
    pub cursor_local: Option<(i32, i32)>,
    pub circle_radius_bits: u32,
    pub feather_bits: u32,
    pub band_height_bits: u32,
    pub laser_ring_enabled: bool,
    pub pulse_quantized: Option<u16>,
    pub cutout_local: Option<(i32, i32, i32, i32)>,
    pub cutout_corner_radius_bits: u32,
}

/// Shared Direct2D mask renderer for `Circle`, `ReadingRuler`, `WindowCutout`, and `AutoDimInactive`.
#[derive(Debug, Default, Clone, Copy)]
pub struct SpotlightMaskRenderer;

impl SpotlightMaskRenderer {
    /// Draws `spec` onto an active `ID2D1DCRenderTarget`.
    pub fn draw(
        d2d_factory: &ID2D1Factory1,
        rt: &ID2D1DCRenderTarget,
        canvas_size: PixelSize,
        spec: &SpotlightRenderSpec,
    ) -> Win32Result<()> {
        let w = canvas_size.width as f32;
        let h = canvas_size.height as f32;
        let dim_opacity = if spec.dim_opacity.is_finite() {
            spec.dim_opacity.clamp(0.0, 0.95)
        } else {
            0.60
        };
        let full_rect = D2D_RECT_F {
            left: 0.0,
            top: 0.0,
            right: w,
            bottom: h,
        };
        let dim_color = d2d_color_rgba(0x05, 0x08, 0x10, dim_opacity);
        let clear_color = d2d_color_rgba(0x05, 0x08, 0x10, 0.0);

        unsafe {
            rt.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        }

        let cursor_local = spec.cursor_screen.map(|(cx, cy)| {
            (
                (cx - spec.surface_rect.left) as f32,
                (cy - spec.surface_rect.top) as f32,
            )
        });

        match spec.shape {
            SpotlightShape::Circle => {
                let outer_r = sanitize_pos(spec.circle_radius_px, 150.0).max(4.0);
                let feather = sanitize_pos(spec.feather_px, 48.0).min(outer_r - 1.0).max(1.0);
                let inner_r = (outer_r - feather).max(0.0);

                if let Some((lx, ly)) = cursor_local {
                    if dim_opacity > 0.001 {
                        let inner_stop = (inner_r / outer_r).clamp(0.0, 0.995);
                        let stops = [
                            D2D1_GRADIENT_STOP {
                                position: 0.0,
                                color: clear_color,
                            },
                            D2D1_GRADIENT_STOP {
                                position: inner_stop,
                                color: clear_color,
                            },
                            D2D1_GRADIENT_STOP {
                                position: 1.0,
                                color: dim_color,
                            },
                        ];
                        let stop_collection = unsafe {
                            rt.CreateGradientStopCollection(
                                &stops,
                                D2D1_GAMMA_2_2,
                                D2D1_EXTEND_MODE_CLAMP,
                            )
                        }
                        .map_err(|source| Win32Error::WinApi {
                            context: "ID2D1RenderTarget::CreateGradientStopCollection(Circle)",
                            source,
                        })?;

                        let props = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                            center: pt2f(lx, ly),
                            gradientOriginOffset: pt2f(0.0, 0.0),
                            radiusX: outer_r,
                            radiusY: outer_r,
                        };
                        let brush = unsafe {
                            rt.CreateRadialGradientBrush(&props, None, &stop_collection)
                        }
                        .map_err(|source| Win32Error::WinApi {
                            context: "ID2D1RenderTarget::CreateRadialGradientBrush",
                            source,
                        })?;
                        unsafe {
                            rt.FillRectangle(&full_rect, &brush);
                        }
                    }

                    if spec.laser_ring_enabled && dim_opacity > 0.001 {
                        let ring_color = d2d_color_rgba(0x38, 0xBD, 0xF8, 0.78);
                        let ring_brush =
                            unsafe { rt.CreateSolidColorBrush(&ring_color, None) }.map_err(
                                |source| Win32Error::WinApi {
                                    context: "CreateSolidColorBrush(LaserRing)",
                                    source,
                                },
                            )?;
                        let ring = D2D1_ELLIPSE {
                            point: pt2f(lx, ly),
                            radiusX: outer_r,
                            radiusY: outer_r,
                        };
                        unsafe {
                            rt.DrawEllipse(&ring, &ring_brush, 2.0, None);
                        }
                    }
                } else if dim_opacity > 0.001 {
                    fill_solid_rect(rt, full_rect, dim_color)?;
                }
            }
            SpotlightShape::ReadingRuler => {
                let half_band = (sanitize_pos(spec.band_height_px, 110.0) * 0.5).max(8.0);
                let feather = sanitize_pos(spec.feather_px, 48.0).max(4.0);

                if let Some((_lx, ly)) = cursor_local {
                    let top_inner = ly - half_band;
                    let bot_inner = ly + half_band;
                    let top_outer = top_inner - feather;
                    let bot_outer = bot_inner + feather;
                    let span = (bot_outer - top_outer).max(1.0);

                    if dim_opacity > 0.001 {
                        let t1 = (feather / span).clamp(0.01, 0.49);
                        let t2 = (1.0 - feather / span).clamp(0.51, 0.99);
                        let stops = [
                            D2D1_GRADIENT_STOP {
                                position: 0.0,
                                color: dim_color,
                            },
                            D2D1_GRADIENT_STOP {
                                position: t1,
                                color: clear_color,
                            },
                            D2D1_GRADIENT_STOP {
                                position: t2,
                                color: clear_color,
                            },
                            D2D1_GRADIENT_STOP {
                                position: 1.0,
                                color: dim_color,
                            },
                        ];
                        let stop_collection = unsafe {
                            rt.CreateGradientStopCollection(
                                &stops,
                                D2D1_GAMMA_2_2,
                                D2D1_EXTEND_MODE_CLAMP,
                            )
                        }
                        .map_err(|source| Win32Error::WinApi {
                            context: "ID2D1RenderTarget::CreateGradientStopCollection(Ruler)",
                            source,
                        })?;

                        let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                            startPoint: pt2f(0.0, top_outer),
                            endPoint: pt2f(0.0, bot_outer),
                        };
                        let brush = unsafe {
                            rt.CreateLinearGradientBrush(&props, None, &stop_collection)
                        }
                        .map_err(|source| Win32Error::WinApi {
                            context: "ID2D1RenderTarget::CreateLinearGradientBrush",
                            source,
                        })?;
                        unsafe {
                            rt.FillRectangle(&full_rect, &brush);
                        }
                    }

                    if spec.laser_ring_enabled && dim_opacity > 0.001 {
                        let guide_color = d2d_color_rgba(0x38, 0xBD, 0xF8, 0.52);
                        let guide_brush =
                            unsafe { rt.CreateSolidColorBrush(&guide_color, None) }.map_err(
                                |source| Win32Error::WinApi {
                                    context: "CreateSolidColorBrush(RulerGuide)",
                                    source,
                                },
                            )?;
                        unsafe {
                            rt.DrawLine(
                                pt2f(0.0, top_inner),
                                pt2f(w, top_inner),
                                &guide_brush,
                                1.5,
                                None,
                            );
                            rt.DrawLine(
                                pt2f(0.0, bot_inner),
                                pt2f(w, bot_inner),
                                &guide_brush,
                                1.5,
                                None,
                            );
                        }
                    }
                } else if dim_opacity > 0.001 {
                    fill_solid_rect(rt, full_rect, dim_color)?;
                }
            }
            SpotlightShape::WindowCutout | SpotlightShape::AutoDimInactive => {
                if dim_opacity > 0.001 {
                    let local_cutout = spec
                        .cutout_rect_screen
                        .and_then(|rc| rc.intersect(&spec.surface_rect))
                        .filter(|rc| rc.width() > 0 && rc.height() > 0)
                        .map(|rc| D2D_RECT_F {
                            left: (rc.left - spec.surface_rect.left) as f32,
                            top: (rc.top - spec.surface_rect.top) as f32,
                            right: (rc.right - spec.surface_rect.left) as f32,
                            bottom: (rc.bottom - spec.surface_rect.top) as f32,
                        });

                    if let Some(hole_rect) = local_cutout {
                        let outer_geom: ID2D1Geometry =
                            unsafe { d2d_factory.CreateRectangleGeometry(&full_rect) }
                                .map_err(|source| Win32Error::WinApi {
                                    context: "CreateRectangleGeometry(SpotlightOuter)",
                                    source,
                                })?
                                .into();

                        let corner_r = sanitize_pos(spec.cutout_corner_radius_px, 0.0);
                        let hole_geom: ID2D1Geometry = if corner_r > 0.5 {
                            let rr = D2D1_ROUNDED_RECT {
                                rect: hole_rect,
                                radiusX: corner_r,
                                radiusY: corner_r,
                            };
                            unsafe { d2d_factory.CreateRoundedRectangleGeometry(&rr) }
                                .map_err(|source| Win32Error::WinApi {
                                    context: "CreateRoundedRectangleGeometry(SpotlightHole)",
                                    source,
                                })?
                                .into()
                        } else {
                            unsafe { d2d_factory.CreateRectangleGeometry(&hole_rect) }
                                .map_err(|source| Win32Error::WinApi {
                                    context: "CreateRectangleGeometry(SpotlightHole)",
                                    source,
                                })?
                                .into()
                        };

                        let combined_path =
                            unsafe { d2d_factory.CreatePathGeometry() }.map_err(|source| {
                                Win32Error::WinApi {
                                    context: "CreatePathGeometry(SpotlightCutout)",
                                    source,
                                }
                            })?;
                        let sink = unsafe { combined_path.Open() }.map_err(|source| {
                            Win32Error::WinApi {
                                context: "ID2D1PathGeometry::Open",
                                source,
                            }
                        })?;
                        unsafe {
                            outer_geom.CombineWithGeometry(
                                &hole_geom,
                                D2D1_COMBINE_MODE_EXCLUDE,
                                None,
                                0.25,
                                &sink,
                            )
                        }
                        .map_err(|source| Win32Error::WinApi {
                            context: "ID2D1Geometry::CombineWithGeometry(EXCLUDE)",
                            source,
                        })?;
                        unsafe { sink.Close() }.map_err(|source| Win32Error::WinApi {
                            context: "ID2D1GeometrySink::Close",
                            source,
                        })?;

                        let dim_brush = unsafe { rt.CreateSolidColorBrush(&dim_color, None) }
                            .map_err(|source| Win32Error::WinApi {
                                context: "CreateSolidColorBrush(SpotlightCutout)",
                                source,
                            })?;
                        unsafe {
                            rt.FillGeometry(&combined_path, &dim_brush, None);
                        }
                    } else {
                        fill_solid_rect(rt, full_rect, dim_color)?;
                    }
                }
            }
        }

        if let (Some(progress), Some((lx, ly))) = (spec.pulse_progress, cursor_local) {
            if progress.is_finite() {
                let p = progress.clamp(0.0, 1.0);
                let base_r = match spec.shape {
                    SpotlightShape::Circle => sanitize_pos(spec.circle_radius_px, 150.0).max(24.0),
                    _ => 36.0,
                };
                let pulse_r = base_r + p * PULSE_MAX_EXPAND_PX;
                let pulse_alpha = (0.90 * (1.0 - p)).clamp(0.0, 1.0);
                let pulse_stroke = (3.2 * (1.0 - p * 0.45)).max(1.2);
                if pulse_alpha > 0.01 {
                    let pulse_color = d2d_color_rgba(0x38, 0xBD, 0xF8, pulse_alpha);
                    let pulse_brush =
                        unsafe { rt.CreateSolidColorBrush(&pulse_color, None) }.map_err(
                            |source| Win32Error::WinApi {
                                context: "CreateSolidColorBrush(PulseRing)",
                                source,
                            },
                        )?;
                    let ring = D2D1_ELLIPSE {
                        point: pt2f(lx, ly),
                        radiusX: pulse_r,
                        radiusY: pulse_r,
                    };
                    unsafe {
                        rt.DrawEllipse(&ring, &pulse_brush, pulse_stroke, None);
                    }
                }
            }
        }

        Ok(())
    }

    /// Renders `spec` into an offscreen [`PremultipliedDibSurface`].
    pub fn render_to_dib(
        d2d: &mut D2dContext,
        dib: &mut PremultipliedDibSurface,
        spec: &SpotlightRenderSpec,
    ) -> Win32Result<()> {
        let w = spec.surface_rect.width().max(1) as u32;
        let h = spec.surface_rect.height().max(1) as u32;
        let size = PixelSize { width: w, height: h }.validate()?;
        dib.ensure_size(size)?;
        let factory = d2d.d2d_factory().clone();
        d2d.render_to_dib(dib, |rt, _dw, canvas_size| {
            Self::draw(&factory, rt, canvas_size, spec)
        })
    }
}

/// Deterministic helper rendering `spec` into a new [`PremultipliedDibSurface`] for unit and
/// pixel-assertion tests.
pub fn render_spotlight_surface_for_test(
    d2d: &mut D2dContext,
    spec: &SpotlightRenderSpec,
) -> Win32Result<PremultipliedDibSurface> {
    let w = spec.surface_rect.width().max(1) as u32;
    let h = spec.surface_rect.height().max(1) as u32;
    let size = PixelSize { width: w, height: h }.validate()?;
    let mut dib = PremultipliedDibSurface::new(size)?;
    SpotlightMaskRenderer::render_to_dib(d2d, &mut dib, spec)?;
    Ok(dib)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SurfaceZOrder {
    Topmost,
    AboveTarget(HwndId),
    BehindTarget(HwndId),
}

struct PooledSurface {
    window: LayeredSurfaceWindow,
    last_cache_key: Option<SpotlightRenderCacheKey>,
    redraw_count: u64,
}

/// Reusable pool of per-monitor and per-window `LumaPane.Spotlight` layered windows.
#[derive(Default)]
pub struct SpotlightSurfacePool {
    monitor_surfaces: HashMap<isize, PooledSurface>,
    window_surfaces: HashMap<HwndId, PooledSurface>,
}

impl SpotlightSurfacePool {
    /// Creates an empty surface pool with zero allocated Win32 windows.
    #[must_use]
    pub fn new() -> Self {
        Self {
            monitor_surfaces: HashMap::new(),
            window_surfaces: HashMap::new(),
        }
    }

    /// Renders (on cache miss) and commits the per-monitor spotlight surface for `monitor_id`.
    pub fn sync_monitor_surface(
        &mut self,
        d2d: &mut D2dContext,
        monitor_id: isize,
        spec: &SpotlightRenderSpec,
        z_order: SurfaceZOrder,
    ) -> Win32Result<()> {
        let Some(cache_key) = spec.cache_key() else {
            return Ok(());
        };
        let needs_create = match self.monitor_surfaces.get(&monitor_id) {
            Some(entry) => !is_valid_window(entry.window.hwnd_id()),
            None => true,
        };
        if needs_create {
            let _ = self.monitor_surfaces.remove(&monitor_id);
            let window = LayeredSurfaceWindow::create(SPOTLIGHT_WINDOW_OPTIONS)?;
            self.monitor_surfaces.insert(
                monitor_id,
                PooledSurface {
                    window,
                    last_cache_key: None,
                    redraw_count: 0,
                },
            );
        }

        let factory = d2d.d2d_factory().clone();
        if let Some(entry) = self.monitor_surfaces.get_mut(&monitor_id) {
            commit_pooled_surface(entry, d2d, &factory, spec, cache_key, z_order)?;
        }
        Ok(())
    }

    /// Renders (on cache miss) and commits the window-scoped spotlight surface for `target_hwnd`.
    pub fn sync_window_surface(
        &mut self,
        d2d: &mut D2dContext,
        target_hwnd: HwndId,
        spec: &SpotlightRenderSpec,
        z_order: SurfaceZOrder,
    ) -> Win32Result<()> {
        let Some(cache_key) = spec.cache_key() else {
            return Ok(());
        };
        let needs_create = match self.window_surfaces.get(&target_hwnd) {
            Some(entry) => !is_valid_window(entry.window.hwnd_id()),
            None => true,
        };
        if needs_create {
            let _ = self.window_surfaces.remove(&target_hwnd);
            let window = LayeredSurfaceWindow::create(SPOTLIGHT_WINDOW_OPTIONS)?;
            self.window_surfaces.insert(
                target_hwnd,
                PooledSurface {
                    window,
                    last_cache_key: None,
                    redraw_count: 0,
                },
            );
        }

        let factory = d2d.d2d_factory().clone();
        if let Some(entry) = self.window_surfaces.get_mut(&target_hwnd) {
            commit_pooled_surface(entry, d2d, &factory, spec, cache_key, z_order)?;
        }
        Ok(())
    }

    /// Destroys any monitor surface whose `HMONITOR` id is not in `active_ids`.
    pub fn retain_monitors(&mut self, active_ids: &[isize]) {
        let active_set: HashSet<isize> = active_ids.iter().copied().collect();
        self.monitor_surfaces
            .retain(|id, _| active_set.contains(id));
    }

    /// Hides or clears all per-monitor spotlight surfaces.
    pub fn clear_monitors(&mut self) {
        self.monitor_surfaces.clear();
    }

    /// Destroys all per-window spotlight surfaces.
    pub fn clear_windows(&mut self) {
        self.window_surfaces.clear();
    }

    /// Destroys the window-scoped spotlight surface for `target_hwnd`, if allocated.
    pub fn remove_window(&mut self, target_hwnd: HwndId) {
        self.window_surfaces.remove(&target_hwnd);
    }

    /// Hides the window-scoped spotlight surface for `target_hwnd` without destroying it.
    pub fn hide_window(&mut self, target_hwnd: HwndId) {
        if let Some(entry) = self.window_surfaces.get_mut(&target_hwnd) {
            let _ = entry.window.hide();
        }
    }

    /// Returns the total number of currently visible `LumaPane.Spotlight` windows.
    #[must_use]
    pub fn active_visible_count(&self) -> usize {
        self.monitor_surfaces
            .values()
            .filter(|e| e.window.is_visible())
            .count()
            + self
                .window_surfaces
                .values()
                .filter(|e| e.window.is_visible())
                .count()
    }

    /// Returns the owned `LumaPane.Spotlight` [`HwndId`] for a window-scoped session, if present.
    #[must_use]
    pub fn window_surface_hwnd_for(&self, target_hwnd: HwndId) -> Option<HwndId> {
        self.window_surfaces
            .get(&target_hwnd)
            .map(|e| e.window.hwnd_id())
    }

    /// Returns all currently pooled monitor surface [`HwndId`]s.
    #[must_use]
    pub fn monitor_surface_hwnds(&self) -> Vec<HwndId> {
        self.monitor_surfaces
            .values()
            .map(|e| e.window.hwnd_id())
            .collect()
    }

    /// Returns the cumulative D2D redraw count for a given monitor surface, if present.
    #[must_use]
    pub fn monitor_redraw_count(&self, monitor_id: isize) -> Option<u64> {
        self.monitor_surfaces
            .get(&monitor_id)
            .map(|e| e.redraw_count)
    }

    /// Destroys every pooled spotlight surface window.
    pub fn shutdown_all(&mut self) {
        self.monitor_surfaces.clear();
        self.window_surfaces.clear();
    }
}

/// Per-window Focus Spotlight adapter managing per-`HWND` bindings via [`WindowStateRegistry`].
#[derive(Debug, Default)]
pub struct WindowSpotlightAdapter {
    bound_windows: HashSet<HwndId>,
}

impl WindowSpotlightAdapter {
    /// Creates an empty [`WindowSpotlightAdapter`].
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Toggles or explicitly sets per-window spotlight binding on `target_hwnd`.
    pub fn set_window_enabled(
        &mut self,
        target_hwnd: HwndId,
        mode: ToggleOrSet,
        registry: &mut WindowStateRegistry,
    ) -> Win32Result<bool> {
        if !is_valid_window(target_hwnd) {
            self.bound_windows.remove(&target_hwnd);
            return Err(Win32Error::InvalidWindow(target_hwnd));
        }

        let current = self.bound_windows.contains(&target_hwnd)
            || registry.is_spotlight_enabled(target_hwnd);
        let next = mode.resolve(current);
        registry.set_spotlight_enabled(target_hwnd, next)?;

        if next {
            self.bound_windows.insert(target_hwnd);
        } else {
            self.bound_windows.remove(&target_hwnd);
        }

        Ok(next)
    }

    /// Removes `target_hwnd` from the adapter and clears its registry flag if still valid.
    pub fn remove_window(&mut self, target_hwnd: HwndId, registry: &mut WindowStateRegistry) {
        self.bound_windows.remove(&target_hwnd);
        if is_valid_window(target_hwnd) && registry.is_spotlight_enabled(target_hwnd) {
            let _ = registry.set_spotlight_enabled(target_hwnd, false);
        }
    }

    /// Returns `true` when `target_hwnd` has an active per-window spotlight binding.
    #[must_use]
    pub fn is_window_enabled(&self, target_hwnd: HwndId) -> bool {
        self.bound_windows.contains(&target_hwnd)
    }

    /// Returns `true` when no windows are bound to per-window spotlight.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.bound_windows.is_empty()
    }

    /// Returns all currently bound target window handles.
    #[must_use]
    pub fn active_windows(&self) -> Vec<HwndId> {
        self.bound_windows.iter().copied().collect()
    }

    /// Clears all bindings and resets `spotlight_enabled` on live windows in `registry`.
    pub fn shutdown_all(&mut self, registry: &mut WindowStateRegistry) {
        let hwnds: Vec<HwndId> = self.bound_windows.drain().collect();
        for hwnd in hwnds {
            if is_valid_window(hwnd) && registry.is_spotlight_enabled(hwnd) {
                let _ = registry.set_spotlight_enabled(hwnd, false);
            }
        }
    }
}

/// Global desktop Focus Spotlight & `AutoDimInactive` adapter.
#[derive(Debug, Default)]
pub struct DesktopSpotlightAdapter {
    active: bool,
    pulse_started_ms: Option<u64>,
    last_cursor_screen: Option<(i32, i32)>,
    fg_hwnd: Option<HwndId>,
    fullscreen_paused: bool,
}

impl DesktopSpotlightAdapter {
    /// Creates a new inactive [`DesktopSpotlightAdapter`].
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Toggles global desktop spotlight active state and returns the new state.
    pub fn toggle_active(&mut self) -> bool {
        self.active = !self.active;
        self.active
    }

    /// Explicitly sets global desktop spotlight active state.
    pub fn set_active(&mut self, active: bool) {
        self.active = active;
    }

    /// Returns `true` when global desktop spotlight is toggled on.
    #[must_use]
    pub fn is_active(&self) -> bool {
        self.active
    }

    /// Starts or restarts a `750ms` presentation pulse ring animation at `now_ms`.
    pub fn trigger_pulse(&mut self, now_ms: u64) {
        self.pulse_started_ms = Some(now_ms);
    }

    /// Updates tracked foreground window and fullscreen suspension state, skipping LumaPane's
    /// own `LumaPane.*` overlay windows.
    pub fn on_foreground_changed(
        &mut self,
        fg_hwnd: Option<HwndId>,
        fullscreen_active: bool,
    ) {
        self.fullscreen_paused = fullscreen_active;
        if let Some(hwnd) = fg_hwnd {
            if is_valid_window(hwnd) && !is_lumapane_overlay_window(hwnd) {
                self.fg_hwnd = Some(hwnd);
            } else {
                self.fg_hwnd = None;
            }
        } else {
            self.fg_hwnd = None;
        }
    }

    /// Computes active `0.0..=1.0` pulse animation progress or clears completed pulses.
    pub fn resolve_pulse_progress(&mut self, now_ms: u64) -> Option<f32> {
        let start = self.pulse_started_ms?;
        let elapsed = now_ms.saturating_sub(start);
        if elapsed >= SPOTLIGHT_PULSE_DURATION_MS {
            self.pulse_started_ms = None;
            None
        } else {
            Some((elapsed as f32 / SPOTLIGHT_PULSE_DURATION_MS as f32).clamp(0.0, 1.0))
        }
    }
}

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

fn commit_pooled_surface(
    entry: &mut PooledSurface,
    d2d: &mut D2dContext,
    d2d_factory: &ID2D1Factory1,
    spec: &SpotlightRenderSpec,
    cache_key: SpotlightRenderCacheKey,
    z_order: SurfaceZOrder,
) -> Win32Result<()> {
    align_surface_z_band(entry.window.hwnd_id(), z_order)?;
    let insert_after = resolve_insert_after(entry.window.hwnd_id(), z_order);

    if entry.last_cache_key == Some(cache_key) && entry.window.size_px() == Some(cache_key.size) {
        entry.window.move_without_redraw(
            spec.surface_rect.left,
            spec.surface_rect.top,
            insert_after,
            true,
        )?;
        return Ok(());
    }

    entry.window.render_and_commit(
        d2d,
        spec.surface_rect.left,
        spec.surface_rect.top,
        cache_key.size,
        255,
        insert_after,
        true,
        |rt, _dw, canvas_size| SpotlightMaskRenderer::draw(d2d_factory, rt, canvas_size, spec),
    )?;
    entry.last_cache_key = Some(cache_key);
    entry.redraw_count = entry.redraw_count.saturating_add(1);
    trace!(
        module = MODULE_NAME,
        action = "render_spotlight_surface",
        hwnd = entry.window.hwnd_id().as_i64(),
        shape = ?spec.shape,
        width = cache_key.size.width,
        height = cache_key.size.height,
        redraw_count = entry.redraw_count,
        "Rendered and committed LumaPane.Spotlight mask surface"
    );
    Ok(())
}

fn align_surface_z_band(overlay_hwnd: HwndId, z_order: SurfaceZOrder) -> Win32Result<()> {
    let overlay_raw = hwnd_from_id(overlay_hwnd);
    let overlay_ex = unsafe { GetWindowLongPtrW(overlay_raw, GWL_EXSTYLE) } as u32;
    let overlay_topmost = (overlay_ex & WS_EX_TOPMOST.0) != 0;

    let want_topmost = match z_order {
        SurfaceZOrder::Topmost => true,
        SurfaceZOrder::AboveTarget(target) | SurfaceZOrder::BehindTarget(target) => {
            if !is_valid_window(target) {
                false
            } else {
                let target_ex = unsafe { GetWindowLongPtrW(hwnd_from_id(target), GWL_EXSTYLE) } as u32;
                (target_ex & WS_EX_TOPMOST.0) != 0
            }
        }
    };

    if want_topmost != overlay_topmost {
        let band = if want_topmost {
            HWND_TOPMOST
        } else {
            HWND_NOTOPMOST
        };
        unsafe {
            SetWindowPos(
                overlay_raw,
                band,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            )
        }
        .map_err(|source| Win32Error::WinApi {
            context: "SetWindowPos(Spotlight::align_z_band)",
            source,
        })?;
    }
    Ok(())
}

fn is_lumapane_interactive_chrome_class(class_name: &str) -> bool {
    class_name.starts_with(LUMAPANE_OVERLAY_CLASS_PREFIX)
        && !matches!(
            class_name,
            "LumaPane.Spotlight"
                | "LumaPane.AcrylicBackdrop"
                | "LumaPane.FilterOverlay"
                | "LumaPane.TopmostBorder"
        )
}

fn resolve_insert_after(overlay_hwnd: HwndId, z_order: SurfaceZOrder) -> Option<HWND> {
    let overlay_raw = hwnd_from_id(overlay_hwnd);
    match z_order {
        SurfaceZOrder::Topmost => {
            // Keep LumaPane's own toolbars, subpanels, tooltips, anchors, and PiP windows strictly
            // above the Spotlight dimming veil so 60fps cursor tracking never dims our UI chrome.
            let mut cursor = unsafe { GetTopWindow(None) }.ok().filter(|h| !h.0.is_null());
            let mut last_chrome: Option<HWND> = None;
            let mut steps = 0_u8;
            while let Some(curr) = cursor {
                if steps >= 64 {
                    break;
                }
                steps += 1;
                let ex = unsafe { GetWindowLongPtrW(curr, GWL_EXSTYLE) } as u32;
                if (ex & WS_EX_TOPMOST.0) == 0 {
                    break;
                }
                if curr != overlay_raw && unsafe { IsWindowVisible(curr) }.as_bool() {
                    let cls = get_window_class_name(id_from_hwnd(curr));
                    if is_lumapane_interactive_chrome_class(&cls) {
                        last_chrome = Some(curr);
                    }
                }
                cursor = unsafe { GetWindow(curr, GW_HWNDNEXT) }.ok().filter(|h| !h.0.is_null());
            }

            if let Some(chrome) = last_chrome {
                let next_after_chrome =
                    unsafe { GetWindow(chrome, GW_HWNDNEXT) }.ok().filter(|h| !h.0.is_null());
                if next_after_chrome == Some(overlay_raw) {
                    None
                } else {
                    Some(chrome)
                }
            } else if unsafe { GetTopWindow(None) }.ok().filter(|h| !h.0.is_null())
                == Some(overlay_raw)
            {
                None
            } else {
                Some(HWND_TOPMOST)
            }
        }
        SurfaceZOrder::BehindTarget(target) => {
            if is_valid_window(target) {
                Some(hwnd_from_id(target))
            } else {
                Some(HWND_TOPMOST)
            }
        }
        SurfaceZOrder::AboveTarget(target) => {
            if !is_valid_window(target) {
                return Some(HWND_TOPMOST);
            }
            let target_raw = hwnd_from_id(target);
            let mut cursor = target_raw;
            for _ in 0..64 {
                let prev = unsafe { GetWindow(cursor, GW_HWNDPREV) }.ok();
                let Some(prev_hwnd) = prev.filter(|h| !h.0.is_null()) else {
                    return Some(HWND_TOPMOST);
                };
                if prev_hwnd == overlay_raw {
                    return None;
                }
                if unsafe { IsWindowVisible(prev_hwnd) }.as_bool() {
                    return Some(prev_hwnd);
                }
                cursor = prev_hwnd;
            }
            Some(HWND_TOPMOST)
        }
    }
}

fn is_lumapane_overlay_window(hwnd: HwndId) -> bool {
    get_window_class_name(hwnd).starts_with(LUMAPANE_OVERLAY_CLASS_PREFIX)
}

fn fill_solid_rect(
    rt: &ID2D1DCRenderTarget,
    rect: D2D_RECT_F,
    color: D2D1_COLOR_F,
) -> Win32Result<()> {
    let brush = unsafe { rt.CreateSolidColorBrush(&color, None) }.map_err(|source| {
        Win32Error::WinApi {
            context: "ID2D1DCRenderTarget::CreateSolidColorBrush(SpotlightFill)",
            source,
        }
    })?;
    unsafe {
        rt.FillRectangle(&rect, &brush);
    }
    Ok(())
}

const fn pt2f(x: f32, y: f32) -> D2D_POINT_2F {
    D2D_POINT_2F { x, y }
}

fn sanitize_pos(val: f32, fallback: f32) -> f32 {
    if val.is_finite() {
        val.max(0.0)
    } else {
        fallback
    }
}

fn canonical_f32_bits(value: f32) -> u32 {
    if value == 0.0 {
        0.0_f32.to_bits()
    } else {
        value.to_bits()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spotlight_mask_renderer_circle_ruler_and_cutout_pixel_alphas() {
        let mut d2d = D2dContext::new().expect("D2dContext::new");

        // 1. Circle: center transparent (alpha 0), outside radius ~0.60 * 255 (153)
        let circle_spec = SpotlightRenderSpec {
            surface_rect: RectI32::new(0, 0, 400, 300),
            shape: SpotlightShape::Circle,
            dim_opacity: 0.60,
            cursor_screen: Some((200, 150)),
            circle_radius_px: 100.0,
            feather_px: 30.0,
            band_height_px: 100.0,
            laser_ring_enabled: false,
            pulse_progress: None,
            cutout_rect_screen: None,
            cutout_corner_radius_px: 0.0,
        };
        let circle_dib =
            render_spotlight_surface_for_test(&mut d2d, &circle_spec).expect("render Circle");
        assert_eq!(circle_dib.pixel_bgra(200, 150).unwrap()[3], 0);
        let outside_circle_a = circle_dib.pixel_bgra(20, 20).unwrap()[3];
        assert!(
            (145..=162).contains(&outside_circle_a),
            "expected outside Circle alpha ~153, got {outside_circle_a}"
        );

        // 2. ReadingRuler: inside band at y=150 alpha 0, far outside y=20 alpha ~153
        let ruler_spec = SpotlightRenderSpec {
            surface_rect: RectI32::new(0, 0, 400, 300),
            shape: SpotlightShape::ReadingRuler,
            dim_opacity: 0.60,
            cursor_screen: Some((200, 150)),
            circle_radius_px: 100.0,
            feather_px: 24.0,
            band_height_px: 80.0,
            laser_ring_enabled: false,
            pulse_progress: None,
            cutout_rect_screen: None,
            cutout_corner_radius_px: 0.0,
        };
        let ruler_dib =
            render_spotlight_surface_for_test(&mut d2d, &ruler_spec).expect("render ReadingRuler");
        assert_eq!(ruler_dib.pixel_bgra(200, 150).unwrap()[3], 0);
        assert_eq!(
            ruler_dib.pixel_bgra(200, 110).unwrap()[3],
            0,
            "ReadingRuler edge must have no line when laser_ring_enabled is false"
        );
        let outside_ruler_a = ruler_dib.pixel_bgra(200, 20).unwrap()[3];
        assert!(
            (145..=162).contains(&outside_ruler_a),
            "expected outside ReadingRuler alpha ~153, got {outside_ruler_a}"
        );

        // 3. WindowCutout: inside cutout (100..300, 80..220) alpha 0, outside alpha ~153
        let cutout_spec = SpotlightRenderSpec {
            surface_rect: RectI32::new(0, 0, 400, 300),
            shape: SpotlightShape::WindowCutout,
            dim_opacity: 0.60,
            cursor_screen: None,
            circle_radius_px: 100.0,
            feather_px: 24.0,
            band_height_px: 80.0,
            laser_ring_enabled: false,
            pulse_progress: None,
            cutout_rect_screen: Some(RectI32::new(100, 80, 300, 220)),
            cutout_corner_radius_px: 8.0,
        };
        let cutout_dib =
            render_spotlight_surface_for_test(&mut d2d, &cutout_spec).expect("render WindowCutout");
        assert_eq!(cutout_dib.pixel_bgra(200, 150).unwrap()[3], 0);
        let outside_cutout_a = cutout_dib.pixel_bgra(20, 20).unwrap()[3];
        assert!(
            (145..=162).contains(&outside_cutout_a),
            "expected outside WindowCutout alpha ~153, got {outside_cutout_a}"
        );
    }

    #[test]
    fn spotlight_cache_key_ignores_cursor_for_static_cutout_and_distant_monitors() {
        let cutout_a = SpotlightRenderSpec {
            surface_rect: RectI32::new(0, 0, 1920, 1080),
            shape: SpotlightShape::WindowCutout,
            dim_opacity: 0.60,
            cursor_screen: Some((100, 100)),
            circle_radius_px: 150.0,
            feather_px: 48.0,
            band_height_px: 110.0,
            laser_ring_enabled: true,
            pulse_progress: None,
            cutout_rect_screen: Some(RectI32::new(200, 200, 800, 600)),
            cutout_corner_radius_px: 8.0,
        };
        let mut cutout_b = cutout_a.clone();
        cutout_b.cursor_screen = Some((1200, 900));
        assert_eq!(cutout_a.cache_key(), cutout_b.cache_key());

        let mon2_a = SpotlightRenderSpec {
            surface_rect: RectI32::new(1920, 0, 3840, 1080),
            shape: SpotlightShape::Circle,
            dim_opacity: 0.60,
            cursor_screen: Some((400, 400)),
            circle_radius_px: 150.0,
            feather_px: 48.0,
            band_height_px: 110.0,
            laser_ring_enabled: true,
            pulse_progress: None,
            cutout_rect_screen: None,
            cutout_corner_radius_px: 0.0,
        };
        let mut mon2_b = mon2_a.clone();
        mon2_b.cursor_screen = Some((500, 500));
        assert_eq!(mon2_a.cache_key(), mon2_b.cache_key());
    }
}
