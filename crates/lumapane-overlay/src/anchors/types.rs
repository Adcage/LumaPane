use std::sync::{Arc, Mutex};

use lumapane_core::{
    HwndId, RectI32,
};
use lumapane_win32::{
    is_valid_window,
    Win32Result, BASE_DPI,
};
use tracing::warn;
use windows::Win32::System::Ole::{
    IDropTarget,
    RegisterDragDrop, RevokeDragDrop,
};
use windows::Win32::UI::WindowsAndMessaging::KillTimer;

use crate::d2d::PixelSize;
use crate::layered_hwnd::{
    LayeredSurfaceWindow, LayeredWindowOptions, OverlayMouseButton,
};


use super::drop_target::{AnchorDropHoverState, AnchorDropTarget};
use super::layout::compute_anchor_surface_layout;

pub(super) const MODULE_NAME: &str = "overlay::anchors";
pub(super) const UI_FONT_FAMILY: &str = "Microsoft YaHei UI";

pub(super) const OCCLUSION_GRID_AXIS: i64 = 16;
pub(super) const OCCLUSION_GRID_TOTAL: f32 = 256.0;
pub(super) const ICON_SIZE_PX: u32 = 32;
pub(super) const ICON_STRIDE_BYTES: u32 = ICON_SIZE_PX * 4;
pub(super) const ICON_PREMUL_BYTE_LEN: usize = (ICON_SIZE_PX as usize) * (ICON_SIZE_PX as usize) * 4;

pub(super) const DOCK_EDGE_MARGIN_DIP: f32 = 12.0;
pub(super) const DOCK_STACK_GAP_DIP: f32 = 10.0;
pub(super) const ORB_OUTER_PAD_DIP: f32 = 6.0;
pub(super) const TITLE_PILL_WIDTH_DIP: f32 = 88.0;
pub(super) const TITLE_PILL_HEIGHT_DIP: f32 = 18.0;
pub(super) const TITLE_PILL_GAP_DIP: f32 = 4.0;
pub(super) const MENU_CARD_WIDTH_DIP: f32 = 84.0;
pub(super) const MENU_CARD_GAP_DIP: f32 = 5.0;
pub(super) const MENU_CARD_PAD_DIP: f32 = 4.0;
pub(super) const MENU_ROW_HEIGHT_DIP: f32 = 22.0;
pub(super) const MENU_ROW_GAP_DIP: f32 = 2.0;

pub(super) const ANCHOR_WINDOW_OPTIONS: LayeredWindowOptions = LayeredWindowOptions {
    class_suffix: "FloatingAnchor",
    click_through: false,
    topmost: true,
    exclude_from_capture: false,
};

/// Minimum covered grid ratio (`50%`) required to spawn an occlusion anchor for a window.
pub const ANCHOR_OCCLUSION_THRESHOLD: f32 = 0.50;

/// Drag movement threshold (`5.0` DIP) distinguishing a click wakeup from manual drag repositioning.
pub const ANCHOR_DRAG_THRESHOLD_DIP: f32 = 5.0;

/// Drag-and-drop hover duration (`300ms`) before automatically waking the anchored target window.
pub const ANCHOR_DRAG_WAKE_DELAY_MS: u64 = 300;

/// Win32 timer identifier armed on an anchor `HWND` during OLE `IDropTarget::DragEnter`.
pub const TIMER_ID_DRAG_HOVER_WAKE: usize = 0xA300;

/// Command emitted by [`AnchorOverlayManager`] for higher-level PiP or kernel coordination.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AnchorCommand {
    /// Requests restoring a minimized Picture-in-Picture session for the given target window.
    RestorePip(HwndId),
}

/// Clickable quick-action option inside an anchor's inline right-click menu (`AnchorMouseAction::Menu`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AnchorMenuOption {
    /// Brings the background window to the foreground (`"唤出"`).
    Wake,
    /// Minimizes the background window into the taskbar without activating (`"最小化"`).
    Minimize,
    /// Posts `WM_CLOSE` to the background window (`"关闭"`).
    Close,
}

impl AnchorMenuOption {
    pub(super) const ALL: [Self; 3] = [Self::Wake, Self::Minimize, Self::Close];

    pub(super) const fn index(self) -> usize {
        match self {
            Self::Wake => 0,
            Self::Minimize => 1,
            Self::Close => 2,
        }
    }

    pub(super) const fn label(self) -> &'static str {
        match self {
            Self::Wake => "唤出",
            Self::Minimize => "最小化",
            Self::Close => "关闭",
        }
    }
}

/// Computed 3D Z-order visual hierarchy and badge metadata for an active desktop anchor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct AnchorVisualSpec {
    /// Zero-based occlusion Z-order rank (`0` = most recently used / highest Z-order occluded window).
    pub rank: usize,
    /// Rounded anchor icon orb diameter in device-independent pixels (`48` down to `34` DIP, or `44` DIP uniform).
    pub orb_size_dip: u32,
    /// Master layered-window opacity (`255` down to `128`, or `255` uniform).
    pub master_alpha: u8,
    /// Whether the glowing MRU `#1` (`#3B82F6`) outer accent ring is active on this anchor.
    pub has_mru_ring: bool,
    /// Whether the single-line truncated window title pill is displayed beneath the orb.
    pub shows_title: bool,
    /// Whether the Picture-in-Picture corner badge is displayed on the orb.
    pub has_pip_badge: bool,
}

/// Computes the occlusion coverage ratio (`0.0..=1.0`) of `target_rect` by `covering_rects`
/// using a `16 x 16` (`256`-point) uniform cell-center grid with overflow-safe `i64` arithmetic.
#[must_use]
pub fn compute_occlusion_ratio(target_rect: RectI32, covering_rects: &[RectI32]) -> f32 {
    if target_rect.right <= target_rect.left
        || target_rect.bottom <= target_rect.top
        || covering_rects.is_empty()
    {
        return 0.0;
    }

    let width = i64::from(target_rect.right) - i64::from(target_rect.left);
    let height = i64::from(target_rect.bottom) - i64::from(target_rect.top);
    if width <= 0 || height <= 0 {
        return 0.0;
    }

    let left = i64::from(target_rect.left);
    let top = i64::from(target_rect.top);
    let min_i32 = i64::from(i32::MIN);
    let max_i32 = i64::from(i32::MAX);

    let mut covered: u32 = 0;
    for gy in 0..OCCLUSION_GRID_AXIS {
        let py = (top + ((2 * gy + 1) * height) / 32).clamp(min_i32, max_i32) as i32;
        for gx in 0..OCCLUSION_GRID_AXIS {
            let px = (left + ((2 * gx + 1) * width) / 32).clamp(min_i32, max_i32) as i32;
            if covering_rects.iter().any(|cov| cov.contains_point(px, py)) {
                covered += 1;
            }
        }
    }

    (covered as f32) / OCCLUSION_GRID_TOTAL
}


#[derive(Debug, Clone, Copy)]
pub(super) struct DragSession {
    pub(super) press_screen_x: i32,
    pub(super) press_screen_y: i32,
    pub(super) grab_client_x: i32,
    pub(super) grab_client_y: i32,
    pub(super) dragging: bool,
    pub(super) latest_pos: Option<(i32, i32)>,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct AnchorSurfaceLayout {
    pub(super) size: PixelSize,
    pub(super) orb_center_x: f32,
    pub(super) orb_center_y: f32,
    pub(super) orb_radius: f32,
    pub(super) orb_client_rect: RectI32,
    pub(super) title_pill_rect: Option<RectI32>,
    pub(super) menu_card_rect: Option<RectI32>,
    pub(super) menu_item_rects: Option<[RectI32; 3]>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct AnchorRenderCacheKey {
    pub(super) size: PixelSize,
    pub(super) dpi: u32,
    pub(super) orb_size_dip: u32,
    pub(super) has_mru_ring: bool,
    pub(super) hovered_ring: bool,
    pub(super) shows_title: bool,
    pub(super) title_text: String,
    pub(super) has_pip_badge: bool,
    pub(super) menu_open: bool,
    pub(super) hovered_menu_idx: Option<usize>,
    pub(super) has_icon_pixels: bool,
}

pub(super) struct AnchorDrawParams<'a> {
    pub(super) dpi: u32,
    pub(super) layout: &'a AnchorSurfaceLayout,
    pub(super) spec: AnchorVisualSpec,
    pub(super) hovered_ring: bool,
    pub(super) title_text: &'a str,
    pub(super) icon_pixels: Option<&'a [u8]>,
    pub(super) hovered_menu_idx: Option<usize>,
    pub(super) badge_format: Option<&'a windows::Win32::Graphics::DirectWrite::IDWriteTextFormat>,
    pub(super) title_format: Option<&'a windows::Win32::Graphics::DirectWrite::IDWriteTextFormat>,
    pub(super) menu_format: Option<&'a windows::Win32::Graphics::DirectWrite::IDWriteTextFormat>,
}

pub(super) struct AnchorEntry {
    pub(super) window: LayeredSurfaceWindow,
    pub(super) drop_target: Option<IDropTarget>,
    pub(super) ole_registered: bool,
    pub(super) hover_state: Arc<Mutex<AnchorDropHoverState>>,
    pub(super) visual_spec: AnchorVisualSpec,
    pub(super) layout: AnchorSurfaceLayout,
    pub(super) screen_rect: RectI32,
    pub(super) dpi: u32,
    pub(super) hovered: bool,
    pub(super) menu_open: bool,
    pub(super) hovered_menu_idx: Option<usize>,
    pub(super) drag_session: Option<DragSession>,
    pub(super) pressed_button: Option<(OverlayMouseButton, i32, i32)>,
    pub(super) last_render_key: Option<AnchorRenderCacheKey>,
    pub(super) last_master_alpha: Option<u8>,
    pub(super) redraw_count: u64,
}

impl AnchorEntry {
    pub(super) fn create(
        target_hwnd: HwndId,
        is_pip_minimized: bool,
        exclude_from_capture: bool,
    ) -> Win32Result<Self> {
        let window = LayeredSurfaceWindow::create(LayeredWindowOptions {
            exclude_from_capture,
            ..ANCHOR_WINDOW_OPTIONS
        })?;
        let hover_state = Arc::new(Mutex::new(AnchorDropHoverState {
            is_pip_minimized,
            ..Default::default()
        }));

        let drop_impl = AnchorDropTarget {
            anchor_hwnd: window.hwnd(),
            target_hwnd,
            hover_state: Arc::clone(&hover_state),
        };
        let drop_iface: IDropTarget = drop_impl.into();

        let (drop_target, ole_registered) =
            match unsafe { RegisterDragDrop(window.hwnd(), &drop_iface) } {
                Ok(()) => (Some(drop_iface), true),
                Err(err) => {
                    warn!(
                        module = MODULE_NAME,
                        action = "register_drag_drop_failed",
                        anchor_hwnd = window.hwnd_id().as_i64(),
                        target_hwnd = target_hwnd.as_i64(),
                        hresult = err.code().0,
                        "RegisterDragDrop failed on floating anchor HWND"
                    );
                    (None, false)
                }
            };

        let placeholder_spec = AnchorVisualSpec {
            rank: 0,
            orb_size_dip: 48,
            master_alpha: 255,
            has_mru_ring: false,
            shows_title: false,
            has_pip_badge: false,
        };
        let placeholder_layout = compute_anchor_surface_layout(BASE_DPI, placeholder_spec, false);

        Ok(Self {
            window,
            drop_target,
            ole_registered,
            hover_state,
            visual_spec: placeholder_spec,
            layout: placeholder_layout,
            screen_rect: RectI32::default(),
            dpi: BASE_DPI,
            hovered: false,
            menu_open: false,
            hovered_menu_idx: None,
            drag_session: None,
            pressed_button: None,
            last_render_key: None,
            last_master_alpha: None,
            redraw_count: 0,
        })
    }

    pub(super) fn revoke_ole_and_timers(&mut self) {
        if is_valid_window(self.window.hwnd_id()) {
            unsafe {
                let _ = KillTimer(self.window.hwnd(), TIMER_ID_DRAG_HOVER_WAKE);
            }
            if self.ole_registered {
                unsafe {
                    let _ = RevokeDragDrop(self.window.hwnd());
                }
                self.ole_registered = false;
            }
        } else {
            self.ole_registered = false;
        }
        self.drop_target = None;
    }
}

impl Drop for AnchorEntry {
    fn drop(&mut self) {
        // Must revoke OLE IDropTarget BEFORE `self.window` drops and calls DestroyWindow.
        self.revoke_ole_and_timers();
    }
}

#[derive(Debug, Clone)]
pub(super) struct CandidateWindowInfo {
    pub(super) hwnd: HwndId,
    pub(super) exe_name: String,
    pub(super) exe_path: String,
    pub(super) title: String,
    pub(super) bounds: Option<RectI32>,
    pub(super) is_minimized: bool,
}

pub(super) enum PendingAnchorGesture {
    Wake(HwndId),
    Minimize(HwndId),
    Close(HwndId),
}

