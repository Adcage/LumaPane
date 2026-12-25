use std::mem::size_of;

use lumapane_core::{
    RectI32, SpotlightShape,
};
use lumapane_win32::get_virtual_screen_bounds;
use windows::Win32::Foundation::{BOOL, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO,
};

use crate::d2d::PixelSize;
use crate::layered_hwnd::LayeredWindowOptions;

use super::renderer::sanitize_pos;


pub(super) const MODULE_NAME: &str = "overlay::spotlight";

/// Duration (`750ms`) of the expanding cyan laser-ring pulse animation.
pub const SPOTLIGHT_PULSE_DURATION_MS: u64 = 750;
pub(super) const PULSE_MAX_EXPAND_PX: f32 = 72.0;

pub(super) const SPOTLIGHT_WINDOW_OPTIONS: LayeredWindowOptions = LayeredWindowOptions {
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

pub(super) fn canonical_f32_bits(value: f32) -> u32 {
    if value == 0.0 {
        0.0_f32.to_bits()
    } else {
        value.to_bits()
    }
}
