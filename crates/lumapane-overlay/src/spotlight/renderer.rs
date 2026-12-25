
use lumapane_core::SpotlightShape;
use lumapane_win32::{
    Win32Error, Win32Result,
};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_COLOR_F, D2D1_GRADIENT_STOP, D2D_POINT_2F, D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DCRenderTarget, ID2D1Factory1, ID2D1Geometry, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
    D2D1_COMBINE_MODE_EXCLUDE, D2D1_ELLIPSE, D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2,
    D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES, D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES,
    D2D1_ROUNDED_RECT,
};

use crate::d2d::{d2d_color_rgba, D2dContext, PixelSize, PremultipliedDibSurface};


use super::spec::*;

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


pub(super) fn fill_solid_rect(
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

pub(super) const fn pt2f(x: f32, y: f32) -> D2D_POINT_2F {
    D2D_POINT_2F { x, y }
}

pub(super) fn sanitize_pos(val: f32, fallback: f32) -> f32 {
    if val.is_finite() {
        val.max(0.0)
    } else {
        fallback
    }
}

