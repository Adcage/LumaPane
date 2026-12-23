//! Flicker-free `WDA_EXCLUDEFROMCAPTURE` desktop content density sampling and smooth
//! cubic-ease-out `Auto-Move` whitespace avoidance for Picture-in-Picture windows and
//! floating desktop anchors.
//!
//! Because LumaPane overlays set `WDA_EXCLUDEFROMCAPTURE`, downsampling the desktop screen DC
//! via `StretchBlt` into a reusable `64x64` top-down 32-bit BGRA DIB section captures only the
//! underlying editor, document, or browser content without hiding or flickering the overlay.

use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::size_of;
use std::ptr;

use lumapane_core::{HwndId, RectI32};
use windows::core::Error as WinError;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GdiFlush, GetDC, ReleaseDC,
    SelectObject, SetStretchBltMode, StretchBlt, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    COLORONCOLOR, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ, SRCCOPY,
};

use crate::error::{Win32Error, Win32Result};

/// Width and height in pixels of the downsampled BGRA density probe buffer (`64x64`).
pub const AUTO_MOVE_SAMPLE_SIZE: usize = 64;

/// Minimum interval in milliseconds between underlying desktop content density polls (`350ms`).
pub const AUTO_MOVE_POLL_INTERVAL_MS: u64 = 350;

/// Duration in milliseconds of each cubic ease-out avoidance slide (`180ms`).
pub const AUTO_MOVE_SLIDE_DURATION_MS: u64 = 180;

/// Normalized edge-gradient density threshold above which underlying content is considered busy.
pub const AUTO_MOVE_DENSITY_THRESHOLD: f32 = 0.085;

/// Minimum density improvement hysteresis preventing endless bouncing on uniform busy wallpapers.
pub const AUTO_MOVE_MIN_IMPROVEMENT: f32 = 0.030;

/// Cursor proximity guard margin (`20px`) around an overlay within which auto-move freezes.
pub const AUTO_MOVE_HOVER_GUARD_PX: i32 = 20;

const SAMPLE_BYTE_LEN: usize = AUTO_MOVE_SAMPLE_SIZE * AUTO_MOVE_SAMPLE_SIZE * 4;
const COMBINED_DISTANCE_WEIGHT: f32 = 0.15;
const DISTANCE_TIE_EPSILON: f64 = 1e-3;

/// Identifier distinguishing Picture-in-Picture overlays from floating desktop anchors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AutoMoveItemKey {
    /// Active Picture-in-Picture window keyed by its source target `HwndId`.
    Pip(HwndId),
    /// Active floating desktop anchor keyed by its source target `HwndId`.
    Anchor(HwndId),
}

/// Geometry and screen-bound descriptor for a single overlay managed by [`AutoMoveEngine`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AutoMoveItemDescriptor {
    /// Stable overlay item identifier.
    pub key: AutoMoveItemKey,
    /// Current screen-space bounding rectangle of the overlay in physical pixels.
    pub current_rect: RectI32,
    /// Monitor work-area bounds constraining candidate placement.
    pub work_rect: RectI32,
    /// Edge inset margin in physical pixels from `work_rect` borders.
    pub margin_px: i32,
}

/// Evaluates the cubic ease-out curve `1 - (1 - t)^3` for normalized progress `t in [0.0, 1.0]`.
#[must_use]
pub fn cubic_ease_out(t: f32) -> f32 {
    let clamped = if t.is_finite() {
        t.clamp(0.0, 1.0)
    } else {
        1.0
    };
    1.0 - (1.0 - clamped).powi(3)
}

/// Computes normalized luminance edge-gradient density (`0.0..=1.0`) for a top-down 32-bit BGRA buffer.
///
/// Uses Rec.709 luminance `L = (0.2126*R + 0.7152*G + 0.0722*B) / 255.0` and evaluates
/// horizontal + vertical finite-difference gradient magnitude across all interior cells so
/// solid whitespace scores near `0.0` while dense text strokes and high-contrast textures score
/// well above [`AUTO_MOVE_DENSITY_THRESHOLD`].
#[must_use]
pub fn compute_content_density(bgra: &[u8], width: usize, height: usize) -> f32 {
    if width < 2 || height < 2 {
        return 0.0;
    }

    let Some(required_bytes) = width.checked_mul(height).and_then(|px| px.checked_mul(4)) else {
        return 0.0;
    };
    if bgra.len() < required_bytes {
        return 0.0;
    }

    let mut energy_sum = 0.0_f64;
    let interior_cols = width - 1;
    let interior_rows = height - 1;

    for y in 0..interior_rows {
        let row_offset = y * width;
        let next_row_offset = (y + 1) * width;
        for x in 0..interior_cols {
            let l00 = bgra_luma_at(bgra, (row_offset + x) * 4);
            let l10 = bgra_luma_at(bgra, (row_offset + x + 1) * 4);
            let l01 = bgra_luma_at(bgra, (next_row_offset + x) * 4);

            let dx = (l10 - l00).abs();
            let dy = (l01 - l00).abs();
            let grad = dx.hypot(dy).min(1.0);
            energy_sum += f64::from(grad);
        }
    }

    let cell_count = (interior_cols * interior_rows) as f64;
    if cell_count <= 0.0 {
        0.0
    } else {
        (energy_sum / cell_count).clamp(0.0, 1.0) as f32
    }
}

#[inline]
fn bgra_luma_at(bgra: &[u8], byte_idx: usize) -> f32 {
    let b = f32::from(bgra[byte_idx]);
    let g = f32::from(bgra[byte_idx + 1]);
    let r = f32::from(bgra[byte_idx + 2]);
    (0.2126 * r + 0.7152 * g + 0.0722 * b) / 255.0
}

/// Generates up to 8 canonical perimeter/corner candidate rectangles of `current_rect`'s size
/// inside `work_rect` inset by `margin_px`:
/// top-left, top-center, top-right, mid-left, mid-right, bottom-left, bottom-center, bottom-right.
///
/// Filters out invalid/out-of-bounds rectangles, the current identical position, duplicate slots,
/// and any candidate overlapping an obstacle in `obstacle_rects` by `>= 25%` of its area.
#[must_use]
pub fn generate_eight_candidate_rects(
    current_rect: RectI32,
    work_rect: RectI32,
    margin_px: i32,
    obstacle_rects: &[RectI32],
) -> Vec<RectI32> {
    let w = current_rect.width();
    let h = current_rect.height();
    let work_w = work_rect.width();
    let work_h = work_rect.height();
    if w <= 0 || h <= 0 || work_w < w || work_h < h {
        return Vec::new();
    }

    let clamped_margin = margin_px.max(0);
    let avail_w = work_w.saturating_sub(w);
    let avail_h = work_h.saturating_sub(h);
    let mx = clamped_margin.min(avail_w / 2);
    let my = clamped_margin.min(avail_h / 2);

    let left_x = work_rect.left.saturating_add(mx);
    let right_x = work_rect.right.saturating_sub(mx).saturating_sub(w);
    let center_x = left_x.saturating_add((right_x.saturating_sub(left_x)) / 2);

    let top_y = work_rect.top.saturating_add(my);
    let bottom_y = work_rect.bottom.saturating_sub(my).saturating_sub(h);
    let mid_y = top_y.saturating_add((bottom_y.saturating_sub(top_y)) / 2);

    let raw_positions = [
        (left_x, top_y),
        (center_x, top_y),
        (right_x, top_y),
        (left_x, mid_y),
        (right_x, mid_y),
        (left_x, bottom_y),
        (center_x, bottom_y),
        (right_x, bottom_y),
    ];

    let mut out = Vec::with_capacity(8);
    for (x, y) in raw_positions {
        let cand = RectI32::new(x, y, x.saturating_add(w), y.saturating_add(h));
        if cand.width() != w || cand.height() != h {
            continue;
        }
        if cand.left < work_rect.left
            || cand.top < work_rect.top
            || cand.right > work_rect.right
            || cand.bottom > work_rect.bottom
        {
            continue;
        }
        if cand == current_rect || out.contains(&cand) {
            continue;
        }
        if overlaps_any_obstacle_quarter(cand, obstacle_rects) {
            continue;
        }
        out.push(cand);
    }

    out
}

fn overlaps_any_obstacle_quarter(candidate: RectI32, obstacle_rects: &[RectI32]) -> bool {
    let cand_area = candidate.area();
    if cand_area <= 0 {
        return true;
    }

    obstacle_rects.iter().any(|obstacle| {
        candidate
            .intersect(obstacle)
            .is_some_and(|inter| inter.area().saturating_mul(4) >= cand_area)
    })
}

/// Selects the optimal whitespace relocation candidate from pre-sampled `(rect, density)` pairs.
///
/// - Returns `None` if `current_density` is non-finite or already `<= threshold`.
/// - Enforces anti-oscillation hysteresis (`cand_density + AUTO_MOVE_MIN_IMPROVEMENT < current_density`).
/// - Prefers genuine whitespace (`cand_density <= threshold`) closest in Euclidean distance to
///   `current_rect` center (breaking distance ties by lower density).
/// - Otherwise selects the qualifying candidate minimizing `cand_density + 0.15 * normalized_distance`.
#[must_use]
pub fn pick_best_whitespace_candidate(
    current_rect: RectI32,
    current_density: f32,
    candidates_with_density: &[(RectI32, f32)],
    threshold: f32,
) -> Option<RectI32> {
    if !current_density.is_finite() || !threshold.is_finite() || current_density <= threshold {
        return None;
    }

    let (cur_cx, cur_cy) = rect_center(current_rect);
    let mut qualifying: Vec<(RectI32, f32, f64)> =
        Vec::with_capacity(candidates_with_density.len());

    for &(rect, density) in candidates_with_density {
        if !density.is_finite() || rect == current_rect || rect.width() <= 0 || rect.height() <= 0 {
            continue;
        }
        if density + AUTO_MOVE_MIN_IMPROVEMENT < current_density {
            let (cand_cx, cand_cy) = rect_center(rect);
            let dist = (cand_cx - cur_cx).hypot(cand_cy - cur_cy);
            qualifying.push((rect, density, dist));
        }
    }

    if qualifying.is_empty() {
        return None;
    }

    // Priority 1: genuine whitespace candidates (density <= threshold), nearest center first.
    let mut best_whitespace: Option<(RectI32, f32, f64)> = None;
    for &(rect, density, dist) in &qualifying {
        if density > threshold {
            continue;
        }
        let is_better = match best_whitespace {
            None => true,
            Some((_, best_density, best_dist)) => {
                if (dist - best_dist).abs() <= DISTANCE_TIE_EPSILON {
                    density < best_density
                } else {
                    dist < best_dist
                }
            }
        };
        if is_better {
            best_whitespace = Some((rect, density, dist));
        }
    }

    if let Some((rect, _, _)) = best_whitespace {
        return Some(rect);
    }

    // Priority 2: fallback among slightly-above-threshold candidates by combined density + distance.
    let max_dist = qualifying
        .iter()
        .map(|&(_, _, d)| d)
        .fold(0.0_f64, f64::max);

    let mut best_fallback: Option<(RectI32, f32, f32, f64)> = None;
    for &(rect, density, dist) in &qualifying {
        let norm_dist = if max_dist > 1e-6 {
            (dist / max_dist) as f32
        } else {
            0.0
        };
        let cost = density + COMBINED_DISTANCE_WEIGHT * norm_dist;
        let is_better = match best_fallback {
            None => true,
            Some((_, best_cost, best_density, best_dist)) => {
                if (cost - best_cost).abs() <= 1e-6 {
                    if (density - best_density).abs() <= 1e-6 {
                        dist < best_dist
                    } else {
                        density < best_density
                    }
                } else {
                    cost < best_cost
                }
            }
        };
        if is_better {
            best_fallback = Some((rect, cost, density, dist));
        }
    }

    best_fallback.map(|(rect, _, _, _)| rect)
}

#[inline]
fn rect_center(rect: RectI32) -> (f64, f64) {
    (
        (f64::from(rect.left) + f64::from(rect.right)) * 0.5,
        (f64::from(rect.top) + f64::from(rect.bottom)) * 0.5,
    )
}

#[inline]
fn is_cursor_in_hover_guard(rect: RectI32, cursor: (i32, i32)) -> bool {
    let guarded = RectI32::new(
        rect.left.saturating_sub(AUTO_MOVE_HOVER_GUARD_PX),
        rect.top.saturating_sub(AUTO_MOVE_HOVER_GUARD_PX),
        rect.right.saturating_add(AUTO_MOVE_HOVER_GUARD_PX),
        rect.bottom.saturating_add(AUTO_MOVE_HOVER_GUARD_PX),
    );
    guarded.contains_point(cursor.0, cursor.1)
}

/// RAII guard for the desktop screen device context (`GetDC(None)` -> `ReleaseDC(None, hdc)`).
struct DesktopDcGuard(HDC);

impl DesktopDcGuard {
    fn acquire() -> Win32Result<Self> {
        let hdc = unsafe { GetDC(HWND::default()) };
        if hdc.is_invalid() {
            return Err(Win32Error::WinApi {
                context: "GetDC(NULL)",
                source: WinError::from_win32(),
            });
        }
        Ok(Self(hdc))
    }

    fn raw(&self) -> HDC {
        self.0
    }
}

impl Drop for DesktopDcGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = ReleaseDC(HWND::default(), self.0);
            }
        }
    }
}

/// RAII wrapper for a GDI memory `HDC`.
struct OwnedMemoryDc(HDC);

impl OwnedMemoryDc {
    fn create_compatible() -> Win32Result<Self> {
        let hdc = unsafe { CreateCompatibleDC(HDC::default()) };
        if hdc.is_invalid() {
            return Err(Win32Error::WinApi {
                context: "CreateCompatibleDC",
                source: WinError::from_win32(),
            });
        }
        Ok(Self(hdc))
    }

    fn raw(&self) -> HDC {
        self.0
    }
}

impl Drop for OwnedMemoryDc {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = DeleteDC(self.0);
            }
        }
    }
}

/// RAII wrapper for a top-down 32-bit BGRA `HBITMAP` created via `CreateDIBSection`.
struct OwnedDibSection {
    bitmap: HBITMAP,
    bits: *const u8,
}

impl OwnedDibSection {
    fn create_top_down_bgra(hdc: HDC, width: i32, height: i32) -> Win32Result<Self> {
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let mut bits_ptr: *mut c_void = ptr::null_mut();
        let bitmap = unsafe { CreateDIBSection(hdc, &bmi, DIB_RGB_COLORS, &mut bits_ptr, None, 0) }
            .map_err(|source| Win32Error::WinApi {
                context: "CreateDIBSection",
                source,
            })?;

        if bitmap.is_invalid() || bits_ptr.is_null() {
            if !bitmap.is_invalid() {
                unsafe {
                    let _ = DeleteObject(HGDIOBJ(bitmap.0));
                }
            }
            return Err(Win32Error::WinApi {
                context: "CreateDIBSection",
                source: WinError::from_win32(),
            });
        }

        Ok(Self {
            bitmap,
            bits: bits_ptr.cast::<u8>(),
        })
    }

    fn handle(&self) -> HBITMAP {
        self.bitmap
    }

    fn bits_slice(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.bits, SAMPLE_BYTE_LEN) }
    }
}

impl Drop for OwnedDibSection {
    fn drop(&mut self) {
        if !self.bitmap.is_invalid() {
            unsafe {
                let _ = DeleteObject(HGDIOBJ(self.bitmap.0));
            }
        }
    }
}

/// RAII guard restoring the previous GDI object into `hdc` before the bitmap or DC is destroyed.
struct SelectedGdiObject {
    hdc: HDC,
    previous: HGDIOBJ,
}

impl SelectedGdiObject {
    fn select(hdc: HDC, object: HGDIOBJ) -> Win32Result<Self> {
        let previous = unsafe { SelectObject(hdc, object) };
        if previous.is_invalid() {
            return Err(Win32Error::WinApi {
                context: "SelectObject",
                source: WinError::from_win32(),
            });
        }
        Ok(Self { hdc, previous })
    }
}

impl Drop for SelectedGdiObject {
    fn drop(&mut self) {
        if !self.hdc.is_invalid() && !self.previous.is_invalid() {
            unsafe {
                let _ = SelectObject(self.hdc, self.previous);
            }
        }
    }
}

/// Reusable RAII `64x64` GDI desktop density sampler with zero GDI leaks.
///
/// Captures underlying desktop regions directly through `WDA_EXCLUDEFROMCAPTURE` overlays
/// using crisp `COLORONCOLOR` downsampling so text strokes remain sharp without overlay flicker.
pub struct DesktopDensitySampler {
    // Field drop order is load-bearing for GDI safety:
    // 1. Restore original bitmap in mem_dc (`SelectObject`)
    // 2. Delete DIB section (`DeleteObject`)
    // 3. Delete memory DC (`DeleteDC`)
    _selected: SelectedGdiObject,
    dib: OwnedDibSection,
    mem_dc: OwnedMemoryDc,
}

impl DesktopDensitySampler {
    /// Allocates a reusable `64x64` top-down 32-bit BGRA DIB section bound to a memory `HDC`.
    pub fn new() -> Win32Result<Self> {
        let mem_dc = OwnedMemoryDc::create_compatible()?;
        let size = AUTO_MOVE_SAMPLE_SIZE as i32;
        let dib = OwnedDibSection::create_top_down_bgra(mem_dc.raw(), size, size)?;
        let selected = SelectedGdiObject::select(mem_dc.raw(), HGDIOBJ(dib.handle().0))?;
        unsafe {
            let _ = SetStretchBltMode(mem_dc.raw(), COLORONCOLOR);
        }

        Ok(Self {
            _selected: selected,
            dib,
            mem_dc,
        })
    }

    /// Downsamples the screen rectangle `rect` into the `64x64` BGRA buffer and returns its
    /// normalized content density (`0.0..=1.0`).
    pub fn sample_screen_rect_density(&mut self, rect: RectI32) -> Win32Result<f32> {
        let src_w = rect.width();
        let src_h = rect.height();
        if src_w <= 0 || src_h <= 0 {
            return Ok(0.0);
        }

        let screen_dc = DesktopDcGuard::acquire()?;
        let dst_size = AUTO_MOVE_SAMPLE_SIZE as i32;

        unsafe {
            let _ = SetStretchBltMode(self.mem_dc.raw(), COLORONCOLOR);
            let ok = StretchBlt(
                self.mem_dc.raw(),
                0,
                0,
                dst_size,
                dst_size,
                screen_dc.raw(),
                rect.left,
                rect.top,
                src_w,
                src_h,
                SRCCOPY,
            );
            if !ok.as_bool() {
                return Err(Win32Error::WinApi {
                    context: "StretchBlt",
                    source: WinError::from_win32(),
                });
            }
            let _ = GdiFlush();
        }

        Ok(compute_content_density(
            self.dib.bits_slice(),
            AUTO_MOVE_SAMPLE_SIZE,
            AUTO_MOVE_SAMPLE_SIZE,
        ))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct AutoMoveSlideTrack {
    start_x: i32,
    start_y: i32,
    target_x: i32,
    target_y: i32,
    start_ms: u64,
    duration_ms: u64,
}

/// Stateful content-avoidance engine driving `350ms` density polling, `20px` hover-freeze
/// safeguards, and `180ms` cubic ease-out slides across active PiP and floating anchor overlays.
#[derive(Default)]
pub struct AutoMoveEngine {
    slides: HashMap<AutoMoveItemKey, AutoMoveSlideTrack>,
    last_poll_ms: Option<u64>,
    sampler: Option<DesktopDensitySampler>,
}

impl AutoMoveEngine {
    /// Creates an idle [`AutoMoveEngine`] holding zero GDI resources until first desktop poll.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns `true` if at least one overlay currently has an active avoidance slide in flight.
    #[must_use]
    pub fn has_active_slides(&self) -> bool {
        !self.slides.is_empty()
    }

    /// Cancels any active slide animation for `key`.
    pub fn cancel_item(&mut self, key: AutoMoveItemKey) {
        self.slides.remove(&key);
    }

    /// Cancels all active slides belonging to Picture-in-Picture overlays.
    pub fn cancel_all_pip(&mut self) {
        self.slides
            .retain(|key, _| !matches!(key, AutoMoveItemKey::Pip(_)));
    }

    /// Cancels all active slides belonging to floating desktop anchors.
    pub fn cancel_all_anchors(&mut self) {
        self.slides
            .retain(|key, _| !matches!(key, AutoMoveItemKey::Anchor(_)));
    }

    /// Clears all active slide tracks, resets polling cadence, and releases any cached GDI sampler.
    pub fn clear(&mut self) {
        self.slides.clear();
        self.last_poll_ms = None;
        self.sampler = None;
    }

    /// Steps active avoidance slides and periodically samples the real desktop via
    /// [`DesktopDensitySampler`], returning `(item_key, next_x, next_y)` moves to apply.
    pub fn evaluate_and_step(
        &mut self,
        now_ms: u64,
        cursor_screen: (i32, i32),
        items: &[AutoMoveItemDescriptor],
    ) -> Vec<(AutoMoveItemKey, i32, i32)> {
        let sampler_slot = &mut self.sampler;
        Self::evaluate_and_step_inner(
            &mut self.slides,
            &mut self.last_poll_ms,
            now_ms,
            cursor_screen,
            items,
            |rect| {
                if sampler_slot.is_none() {
                    match DesktopDensitySampler::new() {
                        Ok(created) => *sampler_slot = Some(created),
                        Err(_) => return 0.0,
                    }
                }
                sampler_slot
                    .as_mut()
                    .and_then(|s| s.sample_screen_rect_density(rect).ok())
                    .unwrap_or(0.0)
            },
        )
    }

    /// Steps active avoidance slides and evaluates candidate slots using a custom density closure
    /// (ideal for deterministic unit tests without live desktop coupling).
    pub fn evaluate_and_step_with_sampler<F>(
        &mut self,
        now_ms: u64,
        cursor_screen: (i32, i32),
        items: &[AutoMoveItemDescriptor],
        sampler: F,
    ) -> Vec<(AutoMoveItemKey, i32, i32)>
    where
        F: FnMut(RectI32) -> f32,
    {
        Self::evaluate_and_step_inner(
            &mut self.slides,
            &mut self.last_poll_ms,
            now_ms,
            cursor_screen,
            items,
            sampler,
        )
    }

    fn evaluate_and_step_inner<F>(
        slides: &mut HashMap<AutoMoveItemKey, AutoMoveSlideTrack>,
        last_poll_ms: &mut Option<u64>,
        now_ms: u64,
        cursor_screen: (i32, i32),
        items: &[AutoMoveItemDescriptor],
        mut sampler: F,
    ) -> Vec<(AutoMoveItemKey, i32, i32)>
    where
        F: FnMut(RectI32) -> f32,
    {
        if items.is_empty() {
            slides.clear();
            return Vec::new();
        }

        // Prune slides for overlays that are no longer active.
        slides.retain(|key, _| items.iter().any(|item| item.key == *key));

        // Hover freeze safeguard: cancel any slide whose overlay is currently under/near the cursor.
        for item in items {
            if is_cursor_in_hover_guard(item.current_rect, cursor_screen) {
                slides.remove(&item.key);
            }
        }

        // Advance all active slides smoothly along the cubic ease-out curve.
        let mut moves = Vec::new();
        let mut stepped_keys = Vec::new();
        for item in items {
            if let Some(track) = slides.get(&item.key).copied() {
                let t = if track.duration_ms == 0 {
                    1.0_f32
                } else {
                    (now_ms.saturating_sub(track.start_ms) as f32 / track.duration_ms as f32)
                        .clamp(0.0, 1.0)
                };
                let (next_x, next_y) = if t >= 1.0 {
                    slides.remove(&item.key);
                    (track.target_x, track.target_y)
                } else {
                    let eased = cubic_ease_out(t);
                    let dx = (track.target_x.saturating_sub(track.start_x)) as f32;
                    let dy = (track.target_y.saturating_sub(track.start_y)) as f32;
                    (
                        (track.start_x as f32 + dx * eased).round() as i32,
                        (track.start_y as f32 + dy * eased).round() as i32,
                    )
                };
                moves.push((item.key, next_x, next_y));
                stepped_keys.push(item.key);
            }
        }

        // Periodically poll desktop content density every AUTO_MOVE_POLL_INTERVAL_MS.
        let poll_due = match *last_poll_ms {
            None => true,
            Some(prev) => now_ms.saturating_sub(prev) >= AUTO_MOVE_POLL_INTERVAL_MS,
        };

        if !poll_due {
            return moves;
        }
        *last_poll_ms = Some(now_ms);

        // Track planned destination rects so sibling overlays avoid relocating onto the same slot.
        let mut planned_rects: Vec<(AutoMoveItemKey, RectI32)> = items
            .iter()
            .map(|item| {
                let rect = match slides.get(&item.key) {
                    Some(track) => RectI32::new(
                        track.target_x,
                        track.target_y,
                        track.target_x.saturating_add(item.current_rect.width()),
                        track.target_y.saturating_add(item.current_rect.height()),
                    ),
                    None => item.current_rect,
                };
                (item.key, rect)
            })
            .collect();

        for (idx, item) in items.iter().enumerate() {
            if stepped_keys.contains(&item.key) || slides.contains_key(&item.key) {
                continue;
            }
            if is_cursor_in_hover_guard(item.current_rect, cursor_screen) {
                continue;
            }
            if item.current_rect.width() <= 0 || item.current_rect.height() <= 0 {
                continue;
            }

            let current_density = sampler(item.current_rect);
            if !current_density.is_finite() || current_density <= AUTO_MOVE_DENSITY_THRESHOLD {
                continue;
            }

            let obstacles: Vec<RectI32> = planned_rects
                .iter()
                .filter(|(k, _)| *k != item.key)
                .map(|(_, r)| *r)
                .collect();

            let candidates = generate_eight_candidate_rects(
                item.current_rect,
                item.work_rect,
                item.margin_px,
                &obstacles,
            );
            if candidates.is_empty() {
                continue;
            }

            let sampled_candidates: Vec<(RectI32, f32)> = candidates
                .into_iter()
                .map(|rect| (rect, sampler(rect)))
                .collect();

            if let Some(best) = pick_best_whitespace_candidate(
                item.current_rect,
                current_density,
                &sampled_candidates,
                AUTO_MOVE_DENSITY_THRESHOLD,
            ) {
                if best.left != item.current_rect.left || best.top != item.current_rect.top {
                    slides.insert(
                        item.key,
                        AutoMoveSlideTrack {
                            start_x: item.current_rect.left,
                            start_y: item.current_rect.top,
                            target_x: best.left,
                            target_y: best.top,
                            start_ms: now_ms,
                            duration_ms: AUTO_MOVE_SLIDE_DURATION_MS,
                        },
                    );
                    if let Some(slot) = planned_rects.get_mut(idx) {
                        slot.1 = best;
                    }
                }
            }
        }

        moves
    }
}
