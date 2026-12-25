use std::collections::{HashMap, HashSet};

use lumapane_core::HwndId;
use lumapane_win32::{
    get_window_class_name,
    hwnd_from_id, id_from_hwnd, is_valid_window, Win32Error, Win32Result, LUMAPANE_OVERLAY_CLASS_PREFIX,
};
use tracing::trace;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::ID2D1Factory1;
use windows::Win32::UI::WindowsAndMessaging::{
    GetTopWindow, GetWindow, GetWindowLongPtrW, IsWindowVisible, SetWindowPos, GWL_EXSTYLE,
    GW_HWNDNEXT, GW_HWNDPREV, HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, WS_EX_TOPMOST,
};

use crate::d2d::D2dContext;
use crate::layered_hwnd::LayeredSurfaceWindow;


use super::renderer::SpotlightMaskRenderer;
use super::spec::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SurfaceZOrder {
    Topmost,
    AboveTarget(HwndId),
    BehindTarget(HwndId),
}

pub(super) struct PooledSurface {
    pub(super) window: LayeredSurfaceWindow,
    pub(super) last_cache_key: Option<SpotlightRenderCacheKey>,
    pub(super) redraw_count: u64,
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


pub(super) fn commit_pooled_surface(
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

pub(super) fn align_surface_z_band(overlay_hwnd: HwndId, z_order: SurfaceZOrder) -> Win32Result<()> {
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

pub(super) fn is_lumapane_interactive_chrome_class(class_name: &str) -> bool {
    class_name.starts_with(LUMAPANE_OVERLAY_CLASS_PREFIX)
        && !matches!(
            class_name,
            "LumaPane.Spotlight"
                | "LumaPane.AcrylicBackdrop"
                | "LumaPane.FilterOverlay"
                | "LumaPane.TopmostBorder"
        )
}

pub(super) fn resolve_insert_after(overlay_hwnd: HwndId, z_order: SurfaceZOrder) -> Option<HWND> {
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

pub(super) fn is_lumapane_overlay_window(hwnd: HwndId) -> bool {
    get_window_class_name(hwnd).starts_with(LUMAPANE_OVERLAY_CLASS_PREFIX)
}

