//! Desktop floating window anchors (`LumaPane.FloatingAnchor`) with `16x16` Z-order occlusion
//! detection, 3D visual hierarchy, multi-button mouse gestures, docking/drag repositioning, and
//! OLE `IDropTarget` 300ms drag-hover window wakeup.
//!
//! Enforces strict non-activating overlay invariants (`WS_EX_LAYERED | WS_EX_TOOLWINDOW |
//! WS_EX_NOACTIVATE | WS_EX_TOPMOST`, `WM_MOUSEACTIVATE -> MA_NOACTIVATE`, and
//! `WDA_EXCLUDEFROMCAPTURE`) without ever modifying external target windows' `GWL_EXSTYLE`.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use lumapane_core::{
    AnchorDockPreference, AnchorMouseAction, AnchorTitleDisplayMode, AppConfig, CompiledAppRules,
    HwndId, RectI32,
};
use lumapane_win32::{
    enumerate_visible_top_level_windows, extract_window_or_exe_icon_premultiplied_bgra32,
    get_dpi_for_hwnd, get_extended_frame_bounds, get_monitor_bounds_for_hwnd,
    get_virtual_screen_bounds, get_window_class_name, get_window_process_info, get_window_title,
    hwnd_from_id, is_shell_or_system_blacklisted_class, is_valid_window, is_window_cloaked,
    is_window_minimized, is_window_visible, scale_dip_to_px, scale_dip_to_px_f32, Win32Error,
    Win32Result, BASE_DPI,
};
use std::ops::Deref;
use std::ptr::NonNull;
use tracing::{debug, trace, warn};
use windows::core::{
    ComObject, ComObjectInner, ComObjectInterface, IInspectable, IInspectable_Vtbl, IUnknown,
    IUnknownImpl, Interface, InterfaceRef, GUID, HRESULT,
};
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, POINTL, RPC_E_CHANGED_MODE, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT, D2D_POINT_2F, D2D_RECT_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DCRenderTarget, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
    D2D1_BITMAP_PROPERTIES, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE, D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_CENTER,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::System::Com::IDataObject;
use windows::Win32::System::Ole::{
    IDropTarget, IDropTarget_Impl, IDropTarget_Vtbl, OleInitialize, OleUninitialize,
    RegisterDragDrop, RevokeDragDrop, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK,
    DROPEFFECT_NONE,
};
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, GetForegroundWindow, GetWindowThreadProcessId, KillTimer, PostMessageW,
    SetForegroundWindow, SetTimer, SetWindowPos, ShowWindow, HWND_TOP, SWP_NOMOVE, SWP_NOSIZE,
    SW_MINIMIZE, SW_RESTORE, WM_CLOSE,
};

use crate::d2d::{d2d_color_rgba, D2dContext, PixelSize};
use crate::layered_hwnd::{
    LayeredInputEvent, LayeredSurfaceWindow, LayeredWindowOptions, OverlayMouseButton,
};

const MODULE_NAME: &str = "overlay::anchors";
const UI_FONT_FAMILY: &str = "Microsoft YaHei UI";

const OCCLUSION_GRID_AXIS: i64 = 16;
const OCCLUSION_GRID_TOTAL: f32 = 256.0;
const ICON_SIZE_PX: u32 = 32;
const ICON_STRIDE_BYTES: u32 = ICON_SIZE_PX * 4;
const ICON_PREMUL_BYTE_LEN: usize = (ICON_SIZE_PX as usize) * (ICON_SIZE_PX as usize) * 4;

const DOCK_EDGE_MARGIN_DIP: f32 = 12.0;
const DOCK_STACK_GAP_DIP: f32 = 10.0;
const ORB_OUTER_PAD_DIP: f32 = 6.0;
const TITLE_PILL_WIDTH_DIP: f32 = 88.0;
const TITLE_PILL_HEIGHT_DIP: f32 = 18.0;
const TITLE_PILL_GAP_DIP: f32 = 4.0;
const MENU_CARD_WIDTH_DIP: f32 = 84.0;
const MENU_CARD_GAP_DIP: f32 = 5.0;
const MENU_CARD_PAD_DIP: f32 = 4.0;
const MENU_ROW_HEIGHT_DIP: f32 = 22.0;
const MENU_ROW_GAP_DIP: f32 = 2.0;

const ANCHOR_WINDOW_OPTIONS: LayeredWindowOptions = LayeredWindowOptions {
    class_suffix: "FloatingAnchor",
    click_through: false,
    topmost: true,
    exclude_from_capture: true,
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
    const ALL: [Self; 3] = [Self::Wake, Self::Minimize, Self::Close];

    const fn index(self) -> usize {
        match self {
            Self::Wake => 0,
            Self::Minimize => 1,
            Self::Close => 2,
        }
    }

    const fn label(self) -> &'static str {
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

/// RAII guard balancing `OleInitialize(None)` (`S_OK` / `S_FALSE`) with `OleUninitialize()`.
struct OleStaGuard {
    should_uninit: bool,
}

impl OleStaGuard {
    fn init() -> Self {
        match unsafe { OleInitialize(None) } {
            Ok(()) => Self {
                should_uninit: true,
            },
            Err(err) if err.code() == RPC_E_CHANGED_MODE => {
                warn!(
                    module = MODULE_NAME,
                    action = "ole_init_mta_thread",
                    "Current thread is initialized as MTA (RPC_E_CHANGED_MODE); OLE drag-drop registration will gracefully degrade"
                );
                Self {
                    should_uninit: false,
                }
            }
            Err(err) => {
                warn!(
                    module = MODULE_NAME,
                    action = "ole_init_failed",
                    hresult = err.code().0,
                    "OleInitialize returned an error; continuing without OLE drag-drop wakeup"
                );
                Self {
                    should_uninit: false,
                }
            }
        }
    }
}

impl Drop for OleStaGuard {
    fn drop(&mut self) {
        if self.should_uninit {
            unsafe {
                OleUninitialize();
            }
        }
    }
}

#[derive(Default)]
struct AnchorDropHoverState {
    hover_active: bool,
    hover_started_instant: Option<Instant>,
    hover_started_ms: Option<u64>,
    woken_during_hover: bool,
    pending_drop_wake: bool,
    is_pip_minimized: bool,
}

struct AnchorDropTarget {
    anchor_hwnd: HWND,
    target_hwnd: HwndId,
    hover_state: Arc<Mutex<AnchorDropHoverState>>,
}

#[repr(C)]
#[allow(non_camel_case_types)]
struct AnchorDropTarget_Impl {
    identity: &'static IInspectable_Vtbl,
    vtables: (&'static IDropTarget_Vtbl,),
    this: AnchorDropTarget,
    count: windows::core::imp::WeakRefCount,
}

impl AnchorDropTarget_Impl {
    const VTABLES: (IDropTarget_Vtbl,) = (IDropTarget_Vtbl::new::<Self, -1>(),);
    const IDENTITY: IInspectable_Vtbl = IInspectable_Vtbl::new::<Self, IDropTarget, 0>();
}

impl Deref for AnchorDropTarget_Impl {
    type Target = AnchorDropTarget;

    #[inline(always)]
    fn deref(&self) -> &Self::Target {
        &self.this
    }
}

impl ComObjectInner for AnchorDropTarget {
    type Outer = AnchorDropTarget_Impl;

    fn into_object(self) -> ComObject<Self> {
        let boxed = Box::new(AnchorDropTarget_Impl {
            identity: &AnchorDropTarget_Impl::IDENTITY,
            vtables: (&AnchorDropTarget_Impl::VTABLES.0,),
            this: self,
            count: windows::core::imp::WeakRefCount::new(),
        });
        unsafe {
            let ptr = Box::into_raw(boxed);
            ComObject::from_raw(NonNull::new_unchecked(ptr))
        }
    }
}

impl IUnknownImpl for AnchorDropTarget_Impl {
    type Impl = AnchorDropTarget;

    #[inline(always)]
    fn get_impl(&self) -> &Self::Impl {
        &self.this
    }

    #[inline(always)]
    fn get_impl_mut(&mut self) -> &mut Self::Impl {
        &mut self.this
    }

    #[inline(always)]
    fn is_reference_count_one(&self) -> bool {
        self.count.is_one()
    }

    #[inline(always)]
    fn into_inner(self) -> Self::Impl {
        self.this
    }

    unsafe fn QueryInterface(&self, iid: *const GUID, interface: *mut *mut c_void) -> HRESULT {
        if iid.is_null() || interface.is_null() {
            return windows::core::imp::E_POINTER;
        }

        let iid_ref = &*iid;
        let interface_ptr: *mut c_void = if iid_ref == &<IUnknown as Interface>::IID
            || iid_ref == &<IInspectable as Interface>::IID
            || iid_ref == &<windows::core::imp::IAgileObject as Interface>::IID
        {
            (&raw const self.identity).cast_mut().cast::<c_void>()
        } else if IDropTarget_Vtbl::matches(iid_ref) {
            (&raw const self.vtables.0).cast_mut().cast::<c_void>()
        } else {
            std::ptr::null_mut()
        };

        if !interface_ptr.is_null() {
            *interface = interface_ptr;
            self.count.add_ref();
            return HRESULT(0);
        }

        let weak_ptr = self.count.query(
            iid_ref,
            (&raw const self.identity).cast_mut().cast::<c_void>(),
        );
        *interface = weak_ptr;
        if weak_ptr.is_null() {
            windows::core::imp::E_NOINTERFACE
        } else {
            HRESULT(0)
        }
    }

    #[inline(always)]
    fn AddRef(&self) -> u32 {
        self.count.add_ref()
    }

    #[inline(always)]
    unsafe fn Release(self_: *mut Self) -> u32 {
        let remaining = (*self_).count.release();
        if remaining == 0 {
            let _ = Box::from_raw(self_);
        }
        remaining
    }

    unsafe fn GetTrustLevel(&self, value: *mut i32) -> HRESULT {
        if value.is_null() {
            return windows::core::imp::E_POINTER;
        }
        *value = 0;
        HRESULT(0)
    }

    unsafe fn from_inner_ref(inner: &Self::Impl) -> &Self {
        &*((inner as *const Self::Impl)
            .cast::<*const c_void>()
            .sub(2)
            .cast::<Self>())
    }

    fn to_object(&self) -> ComObject<Self::Impl> {
        self.count.add_ref();
        unsafe { ComObject::from_raw(NonNull::new_unchecked((self as *const Self).cast_mut())) }
    }

    const INNER_OFFSET_IN_POINTERS: usize = 2;
}

impl ComObjectInterface<IUnknown> for AnchorDropTarget_Impl {
    #[inline(always)]
    fn as_interface_ref(&self) -> InterfaceRef<'_, IUnknown> {
        unsafe { std::mem::transmute(&self.identity) }
    }
}

impl ComObjectInterface<IInspectable> for AnchorDropTarget_Impl {
    #[inline(always)]
    fn as_interface_ref(&self) -> InterfaceRef<'_, IInspectable> {
        unsafe { std::mem::transmute(&self.identity) }
    }
}

impl ComObjectInterface<IDropTarget> for AnchorDropTarget_Impl {
    #[inline(always)]
    fn as_interface_ref(&self) -> InterfaceRef<'_, IDropTarget> {
        unsafe { std::mem::transmute(&self.vtables.0) }
    }
}

impl From<AnchorDropTarget> for IDropTarget {
    #[inline(always)]
    fn from(this: AnchorDropTarget) -> Self {
        ComObject::new(this).into_interface()
    }
}

impl IDropTarget_Impl for AnchorDropTarget_Impl {
    fn DragEnter(
        &self,
        _pdataobj: Option<&IDataObject>,
        _grfkeystate: MODIFIERKEYS_FLAGS,
        _pt: &POINTL,
        pdweffect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        if !pdweffect.is_null() {
            unsafe {
                *pdweffect = DROPEFFECT_COPY | DROPEFFECT_LINK;
            }
        }

        if let Ok(mut state) = self.hover_state.lock() {
            state.hover_active = true;
            state.hover_started_instant = Some(Instant::now());
            state.hover_started_ms = None;
            state.woken_during_hover = false;
            state.pending_drop_wake = false;
        }

        unsafe {
            let _ = SetTimer(
                self.anchor_hwnd,
                TIMER_ID_DRAG_HOVER_WAKE,
                ANCHOR_DRAG_WAKE_DELAY_MS as u32,
                None,
            );
        }

        Ok(())
    }

    fn DragOver(
        &self,
        _grfkeystate: MODIFIERKEYS_FLAGS,
        _pt: &POINTL,
        pdweffect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        if !pdweffect.is_null() {
            unsafe {
                *pdweffect = DROPEFFECT_COPY | DROPEFFECT_LINK;
            }
        }
        Ok(())
    }

    fn DragLeave(&self) -> windows::core::Result<()> {
        if let Ok(mut state) = self.hover_state.lock() {
            state.hover_active = false;
            state.hover_started_instant = None;
            state.hover_started_ms = None;
        }

        unsafe {
            let _ = KillTimer(self.anchor_hwnd, TIMER_ID_DRAG_HOVER_WAKE);
        }

        Ok(())
    }

    fn Drop(
        &self,
        _pdataobj: Option<&IDataObject>,
        _grfkeystate: MODIFIERKEYS_FLAGS,
        _pt: &POINTL,
        pdweffect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        if !pdweffect.is_null() {
            unsafe {
                *pdweffect = DROPEFFECT_NONE;
            }
        }

        unsafe {
            let _ = KillTimer(self.anchor_hwnd, TIMER_ID_DRAG_HOVER_WAKE);
        }

        let mut wake_immediately = false;
        if let Ok(mut state) = self.hover_state.lock() {
            state.hover_active = false;
            state.hover_started_instant = None;
            state.hover_started_ms = None;
            if !state.woken_during_hover {
                state.woken_during_hover = true;
                state.pending_drop_wake = true;
                wake_immediately = !state.is_pip_minimized;
            }
        }

        if wake_immediately {
            let _ = activate_target_window(self.target_hwnd);
        }

        Ok(())
    }
}

#[derive(Debug, Clone, Copy)]
struct DragSession {
    press_screen_x: i32,
    press_screen_y: i32,
    grab_client_x: i32,
    grab_client_y: i32,
    dragging: bool,
    latest_pos: Option<(i32, i32)>,
}

#[derive(Debug, Clone, Copy)]
struct AnchorSurfaceLayout {
    size: PixelSize,
    orb_center_x: f32,
    orb_center_y: f32,
    orb_radius: f32,
    orb_client_rect: RectI32,
    title_pill_rect: Option<RectI32>,
    menu_card_rect: Option<RectI32>,
    menu_item_rects: Option<[RectI32; 3]>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct AnchorRenderCacheKey {
    size: PixelSize,
    dpi: u32,
    orb_size_dip: u32,
    has_mru_ring: bool,
    hovered_ring: bool,
    shows_title: bool,
    title_text: String,
    has_pip_badge: bool,
    menu_open: bool,
    hovered_menu_idx: Option<usize>,
    has_icon_pixels: bool,
}

struct AnchorDrawParams<'a> {
    dpi: u32,
    layout: &'a AnchorSurfaceLayout,
    spec: AnchorVisualSpec,
    hovered_ring: bool,
    title_text: &'a str,
    icon_pixels: Option<&'a [u8]>,
    hovered_menu_idx: Option<usize>,
    badge_format: Option<&'a windows::Win32::Graphics::DirectWrite::IDWriteTextFormat>,
    title_format: Option<&'a windows::Win32::Graphics::DirectWrite::IDWriteTextFormat>,
    menu_format: Option<&'a windows::Win32::Graphics::DirectWrite::IDWriteTextFormat>,
}

struct AnchorEntry {
    window: LayeredSurfaceWindow,
    drop_target: Option<IDropTarget>,
    ole_registered: bool,
    hover_state: Arc<Mutex<AnchorDropHoverState>>,
    visual_spec: AnchorVisualSpec,
    layout: AnchorSurfaceLayout,
    screen_rect: RectI32,
    dpi: u32,
    hovered: bool,
    menu_open: bool,
    hovered_menu_idx: Option<usize>,
    drag_session: Option<DragSession>,
    pressed_button: Option<(OverlayMouseButton, i32, i32)>,
    last_render_key: Option<AnchorRenderCacheKey>,
    last_master_alpha: Option<u8>,
    redraw_count: u64,
}

impl AnchorEntry {
    fn create(target_hwnd: HwndId, is_pip_minimized: bool) -> Win32Result<Self> {
        let window = LayeredSurfaceWindow::create(ANCHOR_WINDOW_OPTIONS)?;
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

    fn revoke_ole_and_timers(&mut self) {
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
struct CandidateWindowInfo {
    hwnd: HwndId,
    exe_name: String,
    exe_path: String,
    title: String,
    bounds: Option<RectI32>,
    is_minimized: bool,
}

enum PendingAnchorGesture {
    Wake(HwndId),
    Minimize(HwndId),
    Close(HwndId),
}

/// Manages non-activating desktop floating anchors (`LumaPane.FloatingAnchor`).
pub struct AnchorOverlayManager {
    // `entries` is declared before `_ole_guard` (and explicitly cleared in `Drop`) so all
    // `RevokeDragDrop` calls complete strictly before `OleUninitialize()`.
    entries: HashMap<HwndId, AnchorEntry>,
    manual_anchors: HashSet<HwndId>,
    pip_badge_anchors: HashSet<HwndId>,
    pip_minimized_anchors: HashSet<HwndId>,
    custom_positions: HashMap<HwndId, (i32, i32)>,
    exe_icon_cache: HashMap<String, Option<Arc<[u8]>>>,
    hwnd_icon_cache: HashMap<HwndId, Option<Arc<[u8]>>>,
    global_suspended: bool,
    _ole_guard: OleStaGuard,
}

impl Default for AnchorOverlayManager {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for AnchorOverlayManager {
    fn drop(&mut self) {
        self.shutdown_all();
    }
}

impl AnchorOverlayManager {
    /// Creates an empty floating anchor manager and initializes STA OLE drag-drop support.
    #[must_use]
    pub fn new() -> Self {
        let ole_guard = OleStaGuard::init();
        Self {
            entries: HashMap::new(),
            manual_anchors: HashSet::new(),
            pip_badge_anchors: HashSet::new(),
            pip_minimized_anchors: HashSet::new(),
            custom_positions: HashMap::new(),
            exe_icon_cache: HashMap::new(),
            hwnd_icon_cache: HashMap::new(),
            global_suspended: false,
            _ole_guard: ole_guard,
        }
    }

    /// Toggles manual anchor pinning for `hwnd`, returning `true` when manually anchored.
    pub fn toggle_manual_anchor(&mut self, hwnd: HwndId) -> bool {
        if self.manual_anchors.remove(&hwnd) {
            false
        } else {
            self.manual_anchors.insert(hwnd);
            true
        }
    }

    /// Returns `true` if `hwnd` currently has manual anchor pinning enabled.
    #[must_use]
    pub fn is_manually_anchored(&self, hwnd: HwndId) -> bool {
        self.manual_anchors.contains(&hwnd)
    }

    /// Updates Picture-in-Picture badge and minimized-into-anchor status for `hwnd`.
    pub fn set_pip_anchor_state(
        &mut self,
        hwnd: HwndId,
        has_pip_badge: bool,
        is_pip_minimized: bool,
    ) {
        if has_pip_badge {
            self.pip_badge_anchors.insert(hwnd);
        } else {
            self.pip_badge_anchors.remove(&hwnd);
        }

        if is_pip_minimized {
            self.pip_minimized_anchors.insert(hwnd);
        } else {
            self.pip_minimized_anchors.remove(&hwnd);
        }

        if let Some(entry) = self.entries.get(&hwnd) {
            if let Ok(mut state) = entry.hover_state.lock() {
                state.is_pip_minimized = is_pip_minimized;
            }
        }
    }

    /// Toggles temporary global anchor visibility for `BatchMacroAction::ToggleAnchors`,
    /// returning `true` when anchors are active (not suspended) and `false` when suspended.
    pub fn toggle_global_anchors_macro(&mut self) -> bool {
        self.global_suspended = !self.global_suspended;
        if self.global_suspended {
            self.entries.clear();
        }
        !self.global_suspended
    }

    /// Returns `true` when global anchors are temporarily suspended via [`Self::toggle_global_anchors_macro`].
    #[must_use]
    pub fn is_globally_suspended(&self) -> bool {
        self.global_suspended
    }

    /// Recomputes Z-order occlusion, 3D visual hierarchy, screen docking, and Direct2D rendering.
    pub fn refresh_layout(
        &mut self,
        d2d: &mut D2dContext,
        z_ordered_windows: Option<&[HwndId]>,
        excluded_pid: Option<u32>,
        config: &AppConfig,
        rules: &CompiledAppRules,
    ) -> Win32Result<()> {
        if self.global_suspended {
            self.entries.clear();
            return Ok(());
        }

        let candidates = self.collect_eligible_candidates(z_ordered_windows, excluded_pid, rules);
        let mut exe_counts: HashMap<String, usize> = HashMap::new();
        for cand in &candidates {
            if !cand.exe_name.is_empty() {
                *exe_counts.entry(cand.exe_name.clone()).or_insert(0) += 1;
            }
        }

        let max_anchors = usize::from(config.anchors.max_count.clamp(1, 24));
        let mut higher_rects: Vec<RectI32> = Vec::with_capacity(candidates.len());
        let mut qualified: Vec<CandidateWindowInfo> = Vec::new();

        for cand in &candidates {
            let is_pip_min = self.pip_minimized_anchors.contains(&cand.hwnd);
            let is_manual = self.manual_anchors.contains(&cand.hwnd);
            let mode_enabled = config.anchors.auto_enabled || is_manual || is_pip_min;

            let is_occluded_enough = if is_pip_min {
                true
            } else if !cand.is_minimized {
                cand.bounds.is_some_and(|rect| {
                    compute_occlusion_ratio(rect, &higher_rects) >= ANCHOR_OCCLUSION_THRESHOLD
                })
            } else {
                false
            };

            if mode_enabled && is_occluded_enough && qualified.len() < max_anchors {
                qualified.push(cand.clone());
            }

            if !cand.is_minimized {
                if let Some(rect) = cand.bounds {
                    higher_rects.push(rect);
                }
            }
        }

        let active_set: HashSet<HwndId> = qualified.iter().map(|c| c.hwnd).collect();
        self.entries.retain(|hwnd, _| active_set.contains(hwnd));

        let total = qualified.len();
        let denom = (total.saturating_sub(1)).max(1) as f32;
        let mut placed_rects: Vec<RectI32> = Vec::with_capacity(total);

        for (rank, cand) in qualified.iter().enumerate() {
            let t = if total > 1 {
                (rank as f32) / denom
            } else {
                0.0
            };
            let orb_size_dip = if config.anchors.scale_by_z_order {
                (48.0 - 14.0 * t).round() as u32
            } else {
                44
            };
            let master_alpha = if config.anchors.fade_by_z_order {
                ((1.0 - 0.5 * t).clamp(0.5, 1.0) * 255.0).round() as u8
            } else {
                255
            };
            let has_mru_ring = config.anchors.highlight_ring_mru && rank == 0;

            let same_exe_count = if cand.exe_name.is_empty() {
                1
            } else {
                exe_counts.get(&cand.exe_name).copied().unwrap_or(1)
            };
            let has_title_text = !cand.title.trim().is_empty();
            let shows_title = match config.anchors.title_display_mode {
                AnchorTitleDisplayMode::Always => has_title_text,
                AnchorTitleDisplayMode::Never => false,
                AnchorTitleDisplayMode::MultiWindowOnly => has_title_text && same_exe_count >= 2,
            };
            let has_pip_badge = self.pip_badge_anchors.contains(&cand.hwnd)
                || self.pip_minimized_anchors.contains(&cand.hwnd);

            let spec = AnchorVisualSpec {
                rank,
                orb_size_dip,
                master_alpha,
                has_mru_ring,
                shows_title,
                has_pip_badge,
            };

            let icon_pixels = self.resolve_cached_icon_bgra32(cand.hwnd, &cand.exe_path);
            let dpi = get_dpi_for_hwnd(cand.hwnd);
            let is_pip_min = self.pip_minimized_anchors.contains(&cand.hwnd);

            let custom_pos = self.custom_positions.get(&cand.hwnd).copied();
            let entry = match self.entries.entry(cand.hwnd) {
                Entry::Occupied(occ) => occ.into_mut(),
                Entry::Vacant(vac) => vac.insert(AnchorEntry::create(cand.hwnd, is_pip_min)?),
            };
            if let Ok(mut hover_guard) = entry.hover_state.lock() {
                hover_guard.is_pip_minimized = is_pip_min;
            }

            let layout = compute_anchor_surface_layout(dpi, spec, entry.menu_open);
            let work_rect = get_monitor_bounds_for_hwnd(cand.hwnd)
                .map(|m| m.work_rect)
                .unwrap_or_else(|_| get_virtual_screen_bounds());

            let surface_w = layout.size.width as i32;
            let surface_h = layout.size.height as i32;

            let (screen_x, screen_y) = if let Some((cx, cy)) = custom_pos {
                let bounds_for_clamp = resolve_clamp_bounds_for_point(
                    cx.saturating_add(surface_w / 2),
                    cy.saturating_add(surface_h / 2),
                    work_rect,
                );
                clamp_rect_top_left(cx, cy, surface_w, surface_h, bounds_for_clamp)
            } else {
                compute_docked_anchor_position(
                    cand.bounds,
                    work_rect,
                    dpi,
                    surface_w,
                    surface_h,
                    config.anchors.dock_preference,
                    &placed_rects,
                )
            };

            let screen_rect = RectI32::new(
                screen_x,
                screen_y,
                screen_x.saturating_add(surface_w),
                screen_y.saturating_add(surface_h),
            );
            placed_rects.push(screen_rect);

            let effective_title = if spec.shows_title {
                cand.title.trim()
            } else {
                ""
            };
            let hovered_ring = entry.hovered && !spec.has_mru_ring;
            let render_key = AnchorRenderCacheKey {
                size: layout.size,
                dpi,
                orb_size_dip: spec.orb_size_dip,
                has_mru_ring: spec.has_mru_ring,
                hovered_ring,
                shows_title: spec.shows_title,
                title_text: effective_title.to_string(),
                has_pip_badge: spec.has_pip_badge,
                menu_open: entry.menu_open,
                hovered_menu_idx: if entry.menu_open {
                    entry.hovered_menu_idx
                } else {
                    None
                },
                has_icon_pixels: icon_pixels.is_some(),
            };

            let needs_redraw = entry.last_render_key.as_ref() != Some(&render_key)
                || entry.last_master_alpha != Some(spec.master_alpha);

            if needs_redraw {
                let badge_format = if spec.has_pip_badge {
                    let badge_font_px = scale_dip_to_px_f32(8.5, dpi).max(7.5);
                    Some(d2d.create_text_format(UI_FONT_FAMILY, badge_font_px, true)?)
                } else {
                    None
                };
                let title_format = if spec.shows_title && !effective_title.is_empty() {
                    let title_font_px = scale_dip_to_px_f32(10.5, dpi).max(9.0);
                    Some(d2d.create_single_line_ellipsis_format(
                        UI_FONT_FAMILY,
                        title_font_px,
                        false,
                    )?)
                } else {
                    None
                };
                let menu_format = if entry.menu_open {
                    let menu_font_px = scale_dip_to_px_f32(11.0, dpi).max(9.5);
                    Some(d2d.create_text_format(UI_FONT_FAMILY, menu_font_px, false)?)
                } else {
                    None
                };

                let draw_params = AnchorDrawParams {
                    dpi,
                    layout: &layout,
                    spec,
                    hovered_ring,
                    title_text: effective_title,
                    icon_pixels: icon_pixels.as_deref(),
                    hovered_menu_idx: entry.hovered_menu_idx,
                    badge_format: badge_format.as_ref(),
                    title_format: title_format.as_ref(),
                    menu_format: menu_format.as_ref(),
                };
                entry.window.render_and_commit(
                    d2d,
                    screen_x,
                    screen_y,
                    layout.size,
                    spec.master_alpha,
                    None,
                    true,
                    |rt, _dw, _sz| draw_anchor_frame(rt, &draw_params),
                )?;
                entry.last_render_key = Some(render_key);
                entry.last_master_alpha = Some(spec.master_alpha);
                entry.redraw_count = entry.redraw_count.saturating_add(1);
            } else if entry.window.position_px() != (screen_x, screen_y)
                || !entry.window.is_visible()
            {
                entry
                    .window
                    .move_without_redraw(screen_x, screen_y, None, true)?;
            }

            entry.visual_spec = spec;
            entry.layout = layout;
            entry.screen_rect = screen_rect;
            entry.dpi = dpi;
        }

        Ok(())
    }

    /// Processes mouse gestures, manual dragging, and 300ms OLE drag-hover wakeup timers,
    /// then refreshes active anchor layout.
    pub fn tick(
        &mut self,
        d2d: &mut D2dContext,
        now_ms: u64,
        z_ordered_windows: Option<&[HwndId]>,
        excluded_pid: Option<u32>,
        config: &AppConfig,
        rules: &CompiledAppRules,
    ) -> Win32Result<Vec<AnchorCommand>> {
        let mut commands = Vec::new();
        let mut gestures: Vec<PendingAnchorGesture> = Vec::new();
        let mut drag_moves: Vec<(HwndId, i32, i32)> = Vec::new();

        let active_targets: Vec<HwndId> = self.entries.keys().copied().collect();

        for target_hwnd in active_targets {
            let Some(entry) = self.entries.get_mut(&target_hwnd) else {
                continue;
            };

            let events = entry.window.drain_input_events();
            let batch_origin = entry.window.position_px();
            let drag_threshold_px =
                scale_dip_to_px_f32(ANCHOR_DRAG_THRESHOLD_DIP, entry.dpi).max(2.0);
            let drag_threshold_sq = drag_threshold_px * drag_threshold_px;
            let mut saw_hover_timer = false;

            for event in events {
                match event {
                    LayeredInputEvent::MouseMove { x, y } => {
                        let mut active_drag = false;
                        if let Some(drag) = entry.drag_session.as_mut() {
                            let cursor_screen_x = batch_origin.0.saturating_add(x);
                            let cursor_screen_y = batch_origin.1.saturating_add(y);
                            let dx = (cursor_screen_x - drag.press_screen_x) as f32;
                            let dy = (cursor_screen_y - drag.press_screen_y) as f32;
                            if drag.dragging || (dx * dx + dy * dy) >= drag_threshold_sq {
                                if !drag.dragging {
                                    entry.window.begin_mouse_capture();
                                }
                                drag.dragging = true;
                                drag.latest_pos = Some((
                                    cursor_screen_x.saturating_sub(drag.grab_client_x),
                                    cursor_screen_y.saturating_sub(drag.grab_client_y),
                                ));
                            }
                            active_drag = drag.dragging;
                        }

                        if !active_drag && entry.drag_session.is_none() {
                            entry.hovered = true;
                            if entry.menu_open {
                                entry.hovered_menu_idx = hit_test_menu_item(&entry.layout, x, y)
                                    .map(AnchorMenuOption::index);
                            }
                        }
                    }
                    LayeredInputEvent::MouseLeave => {
                        entry.hovered = false;
                        entry.hovered_menu_idx = None;
                    }
                    LayeredInputEvent::MouseDown { button, x, y } => {
                        entry.pressed_button = Some((button, x, y));
                        if button == OverlayMouseButton::Left {
                            let on_menu_item = entry.menu_open
                                && hit_test_menu_item(&entry.layout, x, y).is_some();
                            if !on_menu_item {
                                entry.drag_session = Some(DragSession {
                                    press_screen_x: batch_origin.0.saturating_add(x),
                                    press_screen_y: batch_origin.1.saturating_add(y),
                                    grab_client_x: x,
                                    grab_client_y: y,
                                    dragging: false,
                                    latest_pos: None,
                                });
                            }
                        }
                    }
                    LayeredInputEvent::MouseUp { button, x, y } => {
                        if button == OverlayMouseButton::Left {
                            entry.window.end_mouse_capture();
                            if let Some(drag) = entry.drag_session.take() {
                                if drag.dragging {
                                    let cursor_screen_x = batch_origin.0.saturating_add(x);
                                    let cursor_screen_y = batch_origin.1.saturating_add(y);
                                    let final_pos = drag.latest_pos.unwrap_or((
                                        cursor_screen_x.saturating_sub(drag.grab_client_x),
                                        cursor_screen_y.saturating_sub(drag.grab_client_y),
                                    ));
                                    drag_moves.push((target_hwnd, final_pos.0, final_pos.1));
                                    entry.pressed_button = None;
                                    continue;
                                }
                            }

                            if entry.menu_open {
                                if let Some(option) = hit_test_menu_item(&entry.layout, x, y) {
                                    entry.menu_open = false;
                                    entry.hovered_menu_idx = None;
                                    match option {
                                        AnchorMenuOption::Wake => {
                                            gestures.push(PendingAnchorGesture::Wake(target_hwnd));
                                        }
                                        AnchorMenuOption::Minimize => {
                                            gestures
                                                .push(PendingAnchorGesture::Minimize(target_hwnd));
                                        }
                                        AnchorMenuOption::Close => {
                                            gestures.push(PendingAnchorGesture::Close(target_hwnd));
                                        }
                                    }
                                    entry.pressed_button = None;
                                    continue;
                                }
                            }

                            if matches!(
                                entry.pressed_button,
                                Some((OverlayMouseButton::Left, _, _))
                            ) {
                                entry.menu_open = false;
                                gestures.push(PendingAnchorGesture::Wake(target_hwnd));
                            }
                        } else if button == OverlayMouseButton::Right {
                            if matches!(
                                entry.pressed_button,
                                Some((OverlayMouseButton::Right, _, _))
                            ) {
                                dispatch_configured_mouse_action(
                                    config.anchors.right_click_action,
                                    target_hwnd,
                                    entry,
                                    &mut gestures,
                                );
                            }
                        } else if button == OverlayMouseButton::Middle
                            && matches!(
                                entry.pressed_button,
                                Some((OverlayMouseButton::Middle, _, _))
                            )
                        {
                            dispatch_configured_mouse_action(
                                config.anchors.middle_click_action,
                                target_hwnd,
                                entry,
                                &mut gestures,
                            );
                        }
                        entry.pressed_button = None;
                    }
                    LayeredInputEvent::MouseWheel { .. } => {}
                    LayeredInputEvent::Timer { timer_id } => {
                        if timer_id == TIMER_ID_DRAG_HOVER_WAKE {
                            saw_hover_timer = true;
                        }
                    }
                    LayeredInputEvent::CaptureLost => {
                        entry.window.end_mouse_capture();
                        if let Some(drag) = entry.drag_session.take() {
                            if drag.dragging {
                                if let Some((nx, ny)) = drag.latest_pos {
                                    drag_moves.push((target_hwnd, nx, ny));
                                }
                                entry.pressed_button = None;
                            }
                        }
                    }
                    LayeredInputEvent::HotKey { .. } => {}
                }
            }

            // Apply live in-flight drag movement smoothly via 0-pixel redraw.
            if let Some(drag) = entry.drag_session.as_mut() {
                if drag.dragging {
                    if let Some((nx, ny)) = drag.latest_pos.take() {
                        drag_moves.push((target_hwnd, nx, ny));
                    }
                }
            }

            // Evaluate OLE 300ms drag-hover wakeup or immediate Drop wakeup.
            let mut ole_wake = false;
            if let Ok(mut state) = entry.hover_state.lock() {
                if state.pending_drop_wake {
                    state.pending_drop_wake = false;
                    ole_wake = true;
                } else if state.hover_active && !state.woken_during_hover {
                    let start_ms = *state.hover_started_ms.get_or_insert(now_ms);
                    let sim_elapsed = now_ms.saturating_sub(start_ms) >= ANCHOR_DRAG_WAKE_DELAY_MS;
                    let wall_elapsed = state.hover_started_instant.is_some_and(|t0| {
                        t0.elapsed() >= Duration::from_millis(ANCHOR_DRAG_WAKE_DELAY_MS)
                    });

                    if saw_hover_timer || sim_elapsed || wall_elapsed {
                        state.hover_active = false;
                        state.hover_started_instant = None;
                        state.hover_started_ms = None;
                        state.woken_during_hover = true;
                        ole_wake = true;
                    }
                }
            }

            if ole_wake {
                unsafe {
                    let _ = KillTimer(entry.window.hwnd(), TIMER_ID_DRAG_HOVER_WAKE);
                }
                gestures.push(PendingAnchorGesture::Wake(target_hwnd));
            }
        }

        for (target_hwnd, raw_x, raw_y) in drag_moves {
            let _ = self.set_anchor_position(target_hwnd, raw_x, raw_y);
        }

        let mut promoted_foreground: Vec<HwndId> = Vec::new();
        for gesture in gestures {
            match gesture {
                PendingAnchorGesture::Wake(target_hwnd) => {
                    self.entries.remove(&target_hwnd);
                    if self.pip_minimized_anchors.remove(&target_hwnd) {
                        commands.push(AnchorCommand::RestorePip(target_hwnd));
                    } else if activate_target_window(target_hwnd) {
                        promoted_foreground.push(target_hwnd);
                    }
                }
                PendingAnchorGesture::Minimize(target_hwnd) => {
                    self.entries.remove(&target_hwnd);
                    if is_valid_window(target_hwnd) {
                        unsafe {
                            let _ = ShowWindow(hwnd_from_id(target_hwnd), SW_MINIMIZE);
                        }
                        debug!(
                            module = MODULE_NAME,
                            action = "anchor_minimize_window",
                            target_hwnd = target_hwnd.as_i64(),
                            "Minimized background window directly via floating anchor"
                        );
                    }
                }
                PendingAnchorGesture::Close(target_hwnd) => {
                    if is_valid_window(target_hwnd) {
                        unsafe {
                            let _ = PostMessageW(
                                hwnd_from_id(target_hwnd),
                                WM_CLOSE,
                                WPARAM(0),
                                LPARAM(0),
                            );
                        }
                        debug!(
                            module = MODULE_NAME,
                            action = "anchor_post_close",
                            target_hwnd = target_hwnd.as_i64(),
                            "Posted WM_CLOSE to background window via floating anchor"
                        );
                    }
                }
            }
        }

        if let Some(explicit_slice) = z_ordered_windows {
            if promoted_foreground.is_empty() {
                self.refresh_layout(d2d, Some(explicit_slice), excluded_pid, config, rules)?;
            } else {
                let mut reordered: Vec<HwndId> = Vec::with_capacity(explicit_slice.len());
                for &woken in promoted_foreground.iter().rev() {
                    if explicit_slice.contains(&woken) && !reordered.contains(&woken) {
                        reordered.push(woken);
                    }
                }
                for &hwnd in explicit_slice {
                    if !reordered.contains(&hwnd) {
                        reordered.push(hwnd);
                    }
                }
                self.refresh_layout(d2d, Some(&reordered), excluded_pid, config, rules)?;
            }
        } else {
            self.refresh_layout(d2d, None, excluded_pid, config, rules)?;
        }

        Ok(commands)
    }

    /// Cleans up anchor windows, custom positions, manual/PiP state, and cached icons for a destroyed window.
    pub fn on_window_destroyed(&mut self, hwnd: HwndId) {
        self.entries.remove(&hwnd);
        self.manual_anchors.remove(&hwnd);
        self.pip_badge_anchors.remove(&hwnd);
        self.pip_minimized_anchors.remove(&hwnd);
        self.custom_positions.remove(&hwnd);
        self.hwnd_icon_cache.remove(&hwnd);
    }

    /// Returns the number of currently active floating anchor windows.
    #[must_use]
    pub fn active_anchor_count(&self) -> usize {
        self.entries.len()
    }

    /// Returns all target window handles currently represented by active floating anchor windows.
    #[must_use]
    pub fn active_target_hwnds(&self) -> Vec<HwndId> {
        self.entries.keys().copied().collect()
    }

    /// Returns `true` if `target_hwnd`'s active anchor is being dragged or has its inline menu open.
    #[must_use]
    pub fn is_user_interacting(&self, target_hwnd: HwndId) -> bool {
        self.entries
            .get(&target_hwnd)
            .is_some_and(|e| e.drag_session.is_some() || e.menu_open)
    }

    /// Returns the owned `LumaPane.FloatingAnchor` overlay `HwndId` for `target_hwnd`, if active.
    #[must_use]
    pub fn anchor_hwnd_for(&self, target_hwnd: HwndId) -> Option<HwndId> {
        self.entries.get(&target_hwnd).map(|e| e.window.hwnd_id())
    }

    /// Returns the screen-space bounding rectangle of `target_hwnd`'s active anchor in physical pixels.
    #[must_use]
    pub fn anchor_screen_rect(&self, target_hwnd: HwndId) -> Option<RectI32> {
        self.entries.get(&target_hwnd).map(|e| e.screen_rect)
    }

    /// Returns the computed 3D visual hierarchy and badge specification for `target_hwnd`'s active anchor.
    #[must_use]
    pub fn anchor_visual_spec(&self, target_hwnd: HwndId) -> Option<AnchorVisualSpec> {
        self.entries.get(&target_hwnd).map(|e| e.visual_spec)
    }

    /// Returns the registered COM `IDropTarget` bound to `target_hwnd`'s active anchor window.
    #[must_use]
    pub fn anchor_drop_target(&self, target_hwnd: HwndId) -> Option<IDropTarget> {
        self.entries
            .get(&target_hwnd)
            .and_then(|e| e.drop_target.clone())
    }

    /// Returns the cumulative Direct2D bitmap redraw count for `target_hwnd`'s active anchor.
    #[must_use]
    pub fn anchor_redraw_count(&self, target_hwnd: HwndId) -> Option<u64> {
        self.entries.get(&target_hwnd).map(|e| e.redraw_count)
    }

    /// Returns `true` if the inline quick-action menu (`AnchorMouseAction::Menu`) is currently open on `target_hwnd`'s anchor.
    #[must_use]
    pub fn is_anchor_menu_open(&self, target_hwnd: HwndId) -> bool {
        self.entries.get(&target_hwnd).is_some_and(|e| e.menu_open)
    }

    /// Returns the client-area hit rectangle of an inline menu row when the quick-action menu is open.
    #[must_use]
    pub fn anchor_menu_item_rect(
        &self,
        target_hwnd: HwndId,
        option: AnchorMenuOption,
    ) -> Option<RectI32> {
        let entry = self.entries.get(&target_hwnd)?;
        if !entry.menu_open {
            return None;
        }
        entry
            .layout
            .menu_item_rects
            .map(|rects| rects[option.index()])
    }

    /// Moves `target_hwnd`'s active anchor to `(x, y)` (clamped within desktop bounds) via 0-pixel redraw.
    pub fn set_anchor_position(&mut self, target_hwnd: HwndId, x: i32, y: i32) -> Win32Result<()> {
        if !is_valid_window(target_hwnd) {
            return Err(Win32Error::InvalidWindow(target_hwnd));
        }

        let work_rect = get_monitor_bounds_for_hwnd(target_hwnd)
            .map(|m| m.work_rect)
            .unwrap_or_else(|_| get_virtual_screen_bounds());

        let entry = self
            .entries
            .get_mut(&target_hwnd)
            .ok_or(Win32Error::InvalidWindow(target_hwnd))?;

        let surface_w = entry.layout.size.width as i32;
        let surface_h = entry.layout.size.height as i32;
        let clamp_bounds = resolve_clamp_bounds_for_point(
            x.saturating_add(surface_w / 2),
            y.saturating_add(surface_h / 2),
            work_rect,
        );
        let (clamped_x, clamped_y) = clamp_rect_top_left(x, y, surface_w, surface_h, clamp_bounds);

        entry
            .window
            .move_without_redraw(clamped_x, clamped_y, None, true)?;
        entry.screen_rect = RectI32::new(
            clamped_x,
            clamped_y,
            clamped_x.saturating_add(surface_w),
            clamped_y.saturating_add(surface_h),
        );
        self.custom_positions
            .insert(target_hwnd, (clamped_x, clamped_y));

        trace!(
            module = MODULE_NAME,
            action = "set_anchor_position",
            target_hwnd = target_hwnd.as_i64(),
            x = clamped_x,
            y = clamped_y,
            "Moved floating anchor via 0-pixel SetWindowPos"
        );
        Ok(())
    }

    /// Revokes OLE drop targets and destroys all active floating anchor windows.
    pub fn shutdown_all(&mut self) {
        self.entries.clear();
        self.manual_anchors.clear();
        self.pip_badge_anchors.clear();
        self.pip_minimized_anchors.clear();
        self.custom_positions.clear();
        self.exe_icon_cache.clear();
        self.hwnd_icon_cache.clear();
    }

    fn collect_eligible_candidates(
        &self,
        z_ordered_windows: Option<&[HwndId]>,
        excluded_pid: Option<u32>,
        rules: &CompiledAppRules,
    ) -> Vec<CandidateWindowInfo> {
        let mut ordered_hwnds: Vec<HwndId> = match z_ordered_windows {
            Some(slice) => slice.to_vec(),
            None => {
                let mut list = enumerate_visible_top_level_windows(excluded_pid);
                for &pip_hwnd in &self.pip_minimized_anchors {
                    if !list.contains(&pip_hwnd) {
                        list.push(pip_hwnd);
                    }
                }
                list
            }
        };

        let mut seen = HashSet::with_capacity(ordered_hwnds.len());
        ordered_hwnds.retain(|hwnd| seen.insert(*hwnd));

        let mut out = Vec::with_capacity(ordered_hwnds.len());
        for hwnd in ordered_hwnds {
            if !is_valid_window(hwnd) || is_window_cloaked(hwnd) {
                continue;
            }

            let is_pip_min = self.pip_minimized_anchors.contains(&hwnd);
            if !is_pip_min && !is_window_visible(hwnd) {
                continue;
            }

            let class_name = get_window_class_name(hwnd);
            if class_name.is_empty() || is_shell_or_system_blacklisted_class(&class_name) {
                continue;
            }

            let proc_info = get_window_process_info(hwnd);
            if let Some(ex_pid) = excluded_pid {
                if proc_info.as_ref().is_some_and(|p| p.pid == ex_pid) {
                    continue;
                }
            }

            let (exe_name, exe_path) = match proc_info {
                Some(info) => (info.exe_name, info.exe_path),
                None => (String::new(), String::new()),
            };

            if !rules.is_process_allowed(&exe_name) {
                continue;
            }

            let is_minimized = is_window_minimized(hwnd);
            let bounds = if is_minimized {
                None
            } else {
                get_extended_frame_bounds(hwnd)
                    .ok()
                    .filter(|r| r.width() > 0 && r.height() > 0)
            };

            if !is_pip_min && !is_minimized && bounds.is_none() {
                continue;
            }

            let title = get_window_title(hwnd);
            out.push(CandidateWindowInfo {
                hwnd,
                exe_name,
                exe_path,
                title,
                bounds,
                is_minimized,
            });
        }

        out
    }

    fn resolve_cached_icon_bgra32(&mut self, hwnd: HwndId, exe_path: &str) -> Option<Arc<[u8]>> {
        const MAX_EXE_ICON_CACHE_ENTRIES: usize = 128;
        const MAX_HWND_ICON_CACHE_ENTRIES: usize = 128;

        if !exe_path.is_empty() {
            let key = exe_path.to_lowercase();
            if let Some(cached) = self.exe_icon_cache.get(&key) {
                return cached.clone();
            }
            if self.exe_icon_cache.len() >= MAX_EXE_ICON_CACHE_ENTRIES {
                self.exe_icon_cache.clear();
            }
            let extracted = extract_window_or_exe_icon_premultiplied_bgra32(hwnd, exe_path)
                .filter(|bytes| bytes.len() == ICON_PREMUL_BYTE_LEN)
                .map(Arc::<[u8]>::from);
            self.exe_icon_cache.insert(key, extracted.clone());
            return extracted;
        }

        if let Some(cached) = self.hwnd_icon_cache.get(&hwnd) {
            return cached.clone();
        }
        if self.hwnd_icon_cache.len() >= MAX_HWND_ICON_CACHE_ENTRIES {
            self.hwnd_icon_cache
                .retain(|cached_hwnd, _| is_valid_window(*cached_hwnd));
            if self.hwnd_icon_cache.len() >= MAX_HWND_ICON_CACHE_ENTRIES {
                self.hwnd_icon_cache.clear();
            }
        }
        let extracted = extract_window_or_exe_icon_premultiplied_bgra32(hwnd, "")
            .filter(|bytes| bytes.len() == ICON_PREMUL_BYTE_LEN)
            .map(Arc::<[u8]>::from);
        self.hwnd_icon_cache.insert(hwnd, extracted.clone());
        extracted
    }
}

fn dispatch_configured_mouse_action(
    action: AnchorMouseAction,
    target_hwnd: HwndId,
    entry: &mut AnchorEntry,
    gestures: &mut Vec<PendingAnchorGesture>,
) {
    match action {
        AnchorMouseAction::Minimize => {
            entry.menu_open = false;
            gestures.push(PendingAnchorGesture::Minimize(target_hwnd));
        }
        AnchorMouseAction::Close => {
            entry.menu_open = false;
            gestures.push(PendingAnchorGesture::Close(target_hwnd));
        }
        AnchorMouseAction::Menu => {
            entry.menu_open = !entry.menu_open;
            if !entry.menu_open {
                entry.hovered_menu_idx = None;
            }
        }
        AnchorMouseAction::None => {}
    }
}

struct ThreadInputAttachGuard {
    pairs: [(u32, u32, bool); 2],
}

impl ThreadInputAttachGuard {
    fn attach_for_activation(current_tid: u32, fg_tid: u32, target_tid: u32) -> Self {
        let mut pairs = [(0, 0, false); 2];

        if fg_tid != 0 && fg_tid != current_tid {
            let attached = unsafe { AttachThreadInput(current_tid, fg_tid, BOOL(1)).as_bool() };
            pairs[0] = (current_tid, fg_tid, attached);
        }

        if target_tid != 0 && target_tid != current_tid && target_tid != fg_tid {
            let attached = unsafe { AttachThreadInput(target_tid, current_tid, BOOL(1)).as_bool() };
            pairs[1] = (target_tid, current_tid, attached);
        }

        Self { pairs }
    }
}

impl Drop for ThreadInputAttachGuard {
    fn drop(&mut self) {
        for &(id_attach, id_to, active) in self.pairs.iter().rev() {
            if active {
                unsafe {
                    let _ = AttachThreadInput(id_attach, id_to, BOOL(0));
                }
            }
        }
    }
}

/// Reliably restores (if minimized) and raises `target_hwnd` to the foreground without touching `GWL_EXSTYLE`.
fn activate_target_window(target_hwnd: HwndId) -> bool {
    if !is_valid_window(target_hwnd) {
        return false;
    }

    let raw_target = hwnd_from_id(target_hwnd);
    if is_window_minimized(target_hwnd) {
        unsafe {
            let _ = ShowWindow(raw_target, SW_RESTORE);
        }
    }

    let current_tid = unsafe { GetCurrentThreadId() };
    let fg_hwnd = unsafe { GetForegroundWindow() };
    let fg_tid = if !fg_hwnd.0.is_null() {
        unsafe { GetWindowThreadProcessId(fg_hwnd, None) }
    } else {
        0
    };
    let target_tid = unsafe { GetWindowThreadProcessId(raw_target, None) };

    let _attach_guard =
        ThreadInputAttachGuard::attach_for_activation(current_tid, fg_tid, target_tid);

    unsafe {
        let _ = SetWindowPos(raw_target, HWND_TOP, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
        let _ = BringWindowToTop(raw_target);
        let _ = SetForegroundWindow(raw_target);
    }

    debug!(
        module = MODULE_NAME,
        action = "activate_target_window",
        target_hwnd = target_hwnd.as_i64(),
        "Woke anchored target window to foreground"
    );
    true
}

fn compute_anchor_surface_layout(
    dpi: u32,
    spec: AnchorVisualSpec,
    menu_open: bool,
) -> AnchorSurfaceLayout {
    let pad_px = scale_dip_to_px(ORB_OUTER_PAD_DIP, dpi).max(4);
    let orb_px = scale_dip_to_px(spec.orb_size_dip as f32, dpi).max(24);
    let orb_box = orb_px.saturating_add(pad_px.saturating_mul(2));

    let title_w = if spec.shows_title {
        scale_dip_to_px(TITLE_PILL_WIDTH_DIP, dpi).max(orb_box)
    } else {
        0
    };
    let menu_w = if menu_open {
        scale_dip_to_px(MENU_CARD_WIDTH_DIP, dpi).max(orb_box)
    } else {
        0
    };

    let surface_w = orb_box.max(title_w).max(menu_w).max(1);
    let orb_left = (surface_w - orb_box) / 2;
    let orb_client_rect = RectI32::new(orb_left, 0, orb_left + orb_box, orb_box);

    let orb_radius = (orb_px as f32) * 0.5;
    let orb_center_x = (orb_left + pad_px) as f32 + orb_radius;
    let orb_center_y = (pad_px as f32) + orb_radius;

    let mut cursor_y = orb_box;

    let title_pill_rect = if spec.shows_title {
        let gap = scale_dip_to_px(TITLE_PILL_GAP_DIP, dpi).max(2);
        let pill_h = scale_dip_to_px(TITLE_PILL_HEIGHT_DIP, dpi).max(14);
        let pill_left = (surface_w - title_w) / 2;
        let top = cursor_y.saturating_add(gap);
        let bottom = top.saturating_add(pill_h);
        cursor_y = bottom;
        Some(RectI32::new(pill_left, top, pill_left + title_w, bottom))
    } else {
        None
    };

    let (menu_card_rect, menu_item_rects) = if menu_open {
        let gap = scale_dip_to_px(MENU_CARD_GAP_DIP, dpi).max(2);
        let card_pad = scale_dip_to_px(MENU_CARD_PAD_DIP, dpi).max(2);
        let row_h = scale_dip_to_px(MENU_ROW_HEIGHT_DIP, dpi).max(16);
        let row_gap = scale_dip_to_px(MENU_ROW_GAP_DIP, dpi).max(1);
        let card_h = card_pad
            .saturating_mul(2)
            .saturating_add(row_h.saturating_mul(3))
            .saturating_add(row_gap.saturating_mul(2));
        let card_left = (surface_w - menu_w) / 2;
        let card_top = cursor_y.saturating_add(gap);
        let card_bottom = card_top.saturating_add(card_h);
        cursor_y = card_bottom;

        let item_left = card_left.saturating_add(card_pad);
        let item_right = (card_left + menu_w).saturating_sub(card_pad);
        let mut items = [RectI32::default(); 3];
        for (idx, slot) in items.iter_mut().enumerate() {
            let step = (idx as i32) * (row_h + row_gap);
            let item_top = card_top.saturating_add(card_pad).saturating_add(step);
            *slot = RectI32::new(
                item_left,
                item_top,
                item_right,
                item_top.saturating_add(row_h),
            );
        }
        (
            Some(RectI32::new(
                card_left,
                card_top,
                card_left + menu_w,
                card_bottom,
            )),
            Some(items),
        )
    } else {
        (None, None)
    };

    let surface_h = cursor_y.max(1);

    AnchorSurfaceLayout {
        size: PixelSize::new_clamped(surface_w as u32, surface_h as u32),
        orb_center_x,
        orb_center_y,
        orb_radius,
        orb_client_rect,
        title_pill_rect,
        menu_card_rect,
        menu_item_rects,
    }
}

fn hit_test_menu_item(layout: &AnchorSurfaceLayout, x: i32, y: i32) -> Option<AnchorMenuOption> {
    let rects = layout.menu_item_rects?;
    AnchorMenuOption::ALL
        .into_iter()
        .find(|&option| rects[option.index()].contains_point(x, y))
}

fn resolve_clamp_bounds_for_point(cx: i32, cy: i32, primary_work_rect: RectI32) -> RectI32 {
    if primary_work_rect.contains_point(cx, cy) {
        return primary_work_rect;
    }
    let virtual_bounds = get_virtual_screen_bounds();
    if virtual_bounds.width() > 0
        && virtual_bounds.height() > 0
        && virtual_bounds.contains_point(cx, cy)
    {
        virtual_bounds
    } else {
        primary_work_rect
    }
}

fn clamp_rect_top_left(x: i32, y: i32, width: i32, height: i32, bounds: RectI32) -> (i32, i32) {
    if bounds.width() <= 0 || bounds.height() <= 0 {
        return (x, y);
    }
    let max_x = bounds.right.saturating_sub(width).max(bounds.left);
    let max_y = bounds.bottom.saturating_sub(height).max(bounds.top);
    (x.clamp(bounds.left, max_x), y.clamp(bounds.top, max_y))
}

fn compute_docked_anchor_position(
    target_bounds: Option<RectI32>,
    work_rect: RectI32,
    dpi: u32,
    surface_w: i32,
    surface_h: i32,
    preference: AnchorDockPreference,
    placed_rects: &[RectI32],
) -> (i32, i32) {
    let margin_px = scale_dip_to_px(DOCK_EDGE_MARGIN_DIP, dpi);
    let gap_px = scale_dip_to_px(DOCK_STACK_GAP_DIP, dpi).max(1);

    let left_x = work_rect.left.saturating_add(margin_px);
    let right_x = work_rect
        .right
        .saturating_sub(surface_w)
        .saturating_sub(margin_px)
        .max(work_rect.left);

    let min_y = work_rect.top.saturating_add(margin_px);
    let max_y = work_rect
        .bottom
        .saturating_sub(surface_h)
        .saturating_sub(margin_px)
        .max(min_y);

    let ref_rect = target_bounds.unwrap_or(work_rect);
    let target_cx = ref_rect.left.saturating_add(ref_rect.width() / 2);
    let target_cy = ref_rect.top.saturating_add(ref_rect.height() / 2);
    let desired_y = target_cy.saturating_sub(surface_h / 2).clamp(min_y, max_y);

    match preference {
        AnchorDockPreference::Left => {
            let y = resolve_non_overlapping_y(
                left_x,
                desired_y,
                surface_w,
                surface_h,
                min_y,
                max_y,
                gap_px,
                placed_rects,
            );
            (left_x, y)
        }
        AnchorDockPreference::Right => {
            let y = resolve_non_overlapping_y(
                right_x,
                desired_y,
                surface_w,
                surface_h,
                min_y,
                max_y,
                gap_px,
                placed_rects,
            );
            (right_x, y)
        }
        AnchorDockPreference::MinMovement => {
            let left_y = resolve_non_overlapping_y(
                left_x,
                desired_y,
                surface_w,
                surface_h,
                min_y,
                max_y,
                gap_px,
                placed_rects,
            );
            let right_y = resolve_non_overlapping_y(
                right_x,
                desired_y,
                surface_w,
                surface_h,
                min_y,
                max_y,
                gap_px,
                placed_rects,
            );

            let left_cx = i64::from(left_x.saturating_add(surface_w / 2));
            let left_cy = i64::from(left_y.saturating_add(surface_h / 2));
            let right_cx = i64::from(right_x.saturating_add(surface_w / 2));
            let right_cy = i64::from(right_y.saturating_add(surface_h / 2));
            let tcx = i64::from(target_cx);
            let tcy = i64::from(target_cy);

            let dist_left = (left_cx - tcx) * (left_cx - tcx) + (left_cy - tcy) * (left_cy - tcy);
            let dist_right =
                (right_cx - tcx) * (right_cx - tcx) + (right_cy - tcy) * (right_cy - tcy);

            if dist_left <= dist_right {
                (left_x, left_y)
            } else {
                (right_x, right_y)
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn resolve_non_overlapping_y(
    x: i32,
    desired_y: i32,
    surface_w: i32,
    surface_h: i32,
    min_y: i32,
    max_y: i32,
    gap_px: i32,
    placed_rects: &[RectI32],
) -> i32 {
    let conflicts = |cand_y: i32| -> bool {
        let padded_left = x.saturating_sub(gap_px);
        let padded_right = x.saturating_add(surface_w).saturating_add(gap_px);
        let padded_top = cand_y.saturating_sub(gap_px);
        let padded_bottom = cand_y.saturating_add(surface_h).saturating_add(gap_px);
        let padded = RectI32::new(padded_left, padded_top, padded_right, padded_bottom);
        placed_rects
            .iter()
            .any(|other| padded.intersect(other).is_some())
    };

    if !conflicts(desired_y) {
        return desired_y;
    }

    let mut candidate_ys: Vec<i32> = Vec::with_capacity(placed_rects.len() * 2 + 2);
    for other in placed_rects {
        let below = other.bottom.saturating_add(gap_px);
        if below >= min_y && below <= max_y {
            candidate_ys.push(below);
        }
        let above = other.top.saturating_sub(surface_h).saturating_sub(gap_px);
        if above >= min_y && above <= max_y {
            candidate_ys.push(above);
        }
    }
    candidate_ys.push(min_y);
    candidate_ys.push(max_y);

    candidate_ys.sort_by(|&a, &b| {
        let da = (i64::from(a) - i64::from(desired_y)).abs();
        let db = (i64::from(b) - i64::from(desired_y)).abs();
        da.cmp(&db).then_with(|| {
            // Prefer downward stacking on equal distance from desired_y.
            let a_down = a >= desired_y;
            let b_down = b >= desired_y;
            b_down.cmp(&a_down)
        })
    });

    for cand_y in candidate_ys {
        if !conflicts(cand_y) {
            return cand_y;
        }
    }

    desired_y.clamp(min_y, max_y)
}

fn draw_anchor_frame(rt: &ID2D1DCRenderTarget, params: &AnchorDrawParams<'_>) -> Win32Result<()> {
    unsafe {
        rt.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
    }

    let cx = params.layout.orb_center_x;
    let cy = params.layout.orb_center_y;
    let radius = params.layout.orb_radius;

    // 1. Soft ambient drop-shadow ellipse behind the frosted orb.
    let shadow_offset = scale_dip_to_px_f32(1.5, params.dpi);
    let shadow_brush = create_solid_brush(rt, d2d_color_rgba(0, 0, 0, 0.34))?;
    let shadow_ellipse = D2D1_ELLIPSE {
        point: D2D_POINT_2F {
            x: cx,
            y: cy + shadow_offset,
        },
        radiusX: radius + scale_dip_to_px_f32(1.0, params.dpi),
        radiusY: radius + scale_dip_to_px_f32(1.0, params.dpi),
    };
    unsafe {
        rt.FillEllipse(&shadow_ellipse, &shadow_brush);
    }

    // 2. Glowing MRU #1 accent ring (#3B82F6) or subtle hover ring.
    if params.spec.has_mru_ring || params.hovered_ring {
        let glow_alpha = if params.spec.has_mru_ring { 0.32 } else { 0.22 };
        let ring_alpha = if params.spec.has_mru_ring { 0.96 } else { 0.72 };
        let glow_brush = create_solid_brush(rt, d2d_color_rgba(59, 130, 246, glow_alpha))?;
        let ring_brush = create_solid_brush(rt, d2d_color_rgba(59, 130, 246, ring_alpha))?;

        let glow_stroke = scale_dip_to_px_f32(4.0, params.dpi).max(2.0);
        let ring_stroke = scale_dip_to_px_f32(2.0, params.dpi).max(1.5);
        let ring_radius = radius + scale_dip_to_px_f32(2.0, params.dpi);
        let ring_ellipse = D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: cx, y: cy },
            radiusX: ring_radius,
            radiusY: ring_radius,
        };
        unsafe {
            rt.DrawEllipse(&ring_ellipse, &glow_brush, glow_stroke, None);
            rt.DrawEllipse(&ring_ellipse, &ring_brush, ring_stroke, None);
        }
    }

    // 3. Frosted dark-slate glass orb body + subtle specular rim.
    let orb_fill = create_solid_brush(rt, d2d_color_rgba(24, 28, 38, 0.92))?;
    let orb_border = create_solid_brush(rt, d2d_color_rgba(255, 255, 255, 0.20))?;
    let orb_ellipse = D2D1_ELLIPSE {
        point: D2D_POINT_2F { x: cx, y: cy },
        radiusX: radius,
        radiusY: radius,
    };
    unsafe {
        rt.FillEllipse(&orb_ellipse, &orb_fill);
        rt.DrawEllipse(
            &orb_ellipse,
            &orb_border,
            scale_dip_to_px_f32(1.0, params.dpi).max(1.0),
            None,
        );
    }

    // 4. Centered 32x32 premultiplied BGRA application icon (or clean vector fallback glyph).
    let icon_half = (radius * 0.58).max(scale_dip_to_px_f32(9.0, params.dpi));
    let icon_rect = D2D_RECT_F {
        left: (cx - icon_half).round(),
        top: (cy - icon_half).round(),
        right: (cx + icon_half).round(),
        bottom: (cy + icon_half).round(),
    };

    let mut drew_bitmap = false;
    if let Some(pixels) = params.icon_pixels {
        if pixels.len() == ICON_PREMUL_BYTE_LEN {
            let props = D2D1_BITMAP_PROPERTIES {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
            };
            let bitmap_res = unsafe {
                rt.CreateBitmap(
                    D2D_SIZE_U {
                        width: ICON_SIZE_PX,
                        height: ICON_SIZE_PX,
                    },
                    Some(pixels.as_ptr().cast::<c_void>()),
                    ICON_STRIDE_BYTES,
                    &props,
                )
            };
            if let Ok(bitmap) = bitmap_res {
                unsafe {
                    rt.DrawBitmap(
                        &bitmap,
                        Some(&raw const icon_rect),
                        1.0,
                        D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                        None,
                    );
                }
                drew_bitmap = true;
            }
        }
    }

    if !drew_bitmap {
        let glyph_brush = create_solid_brush(rt, d2d_color_rgba(226, 232, 240, 0.92))?;
        let accent_brush = create_solid_brush(rt, d2d_color_rgba(96, 165, 250, 0.95))?;
        let corner = scale_dip_to_px_f32(3.0, params.dpi).max(2.0);
        let frame_rr = D2D1_ROUNDED_RECT {
            rect: icon_rect,
            radiusX: corner,
            radiusY: corner,
        };
        let header_rect = D2D_RECT_F {
            left: icon_rect.left + 2.0,
            top: icon_rect.top + 2.0,
            right: icon_rect.right - 2.0,
            bottom: (icon_rect.top + (icon_rect.bottom - icon_rect.top) * 0.34)
                .min(icon_rect.bottom),
        };
        unsafe {
            rt.DrawRoundedRectangle(&frame_rr, &glyph_brush, 1.5, None);
            rt.FillRectangle(&header_rect, &accent_brush);
        }
    }

    // 5. Optional Picture-in-Picture top-right corner badge ("PiP").
    if params.spec.has_pip_badge {
        let badge_w = scale_dip_to_px_f32(22.0, params.dpi).max(18.0);
        let badge_h = scale_dip_to_px_f32(13.0, params.dpi).max(11.0);
        let orb_right = params.layout.orb_client_rect.right as f32;
        let orb_top = params.layout.orb_client_rect.top as f32;
        let badge_rect = D2D_RECT_F {
            left: (orb_right - badge_w).max(0.0),
            top: orb_top + 1.0,
            right: orb_right,
            bottom: orb_top + 1.0 + badge_h,
        };
        let badge_rr = D2D1_ROUNDED_RECT {
            rect: badge_rect,
            radiusX: badge_h * 0.5,
            radiusY: badge_h * 0.5,
        };
        let badge_fill = create_solid_brush(rt, d2d_color_rgba(37, 99, 235, 0.96))?;
        let badge_rim = create_solid_brush(rt, d2d_color_rgba(255, 255, 255, 0.85))?;
        let badge_text = create_solid_brush(rt, d2d_color_rgba(255, 255, 255, 1.0))?;
        unsafe {
            rt.FillRoundedRectangle(&badge_rr, &badge_fill);
            rt.DrawRoundedRectangle(&badge_rr, &badge_rim, 1.0, None);
        }

        if let Some(fmt) = params.badge_format {
            let _ = unsafe { fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER) };
            let _ = unsafe { fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER) };
            let pip_wide: Vec<u16> = "PiP".encode_utf16().collect();
            unsafe {
                rt.DrawText(
                    &pip_wide,
                    fmt,
                    &badge_rect,
                    &badge_text,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        }
    }

    // 6. Optional multi-window DirectWrite single-line ellipsis title pill beneath the orb.
    if let Some(pill_rect_i32) = params.layout.title_pill_rect {
        let pill_rect = rect_i32_to_d2d(pill_rect_i32);
        let pill_radius = ((pill_rect.bottom - pill_rect.top) * 0.5).max(4.0);
        let pill_rr = D2D1_ROUNDED_RECT {
            rect: pill_rect,
            radiusX: pill_radius,
            radiusY: pill_radius,
        };
        let pill_fill = create_solid_brush(rt, d2d_color_rgba(20, 24, 34, 0.92))?;
        let pill_border = create_solid_brush(rt, d2d_color_rgba(255, 255, 255, 0.16))?;
        let text_brush = create_solid_brush(rt, d2d_color_rgba(241, 245, 249, 0.96))?;
        unsafe {
            rt.FillRoundedRectangle(&pill_rr, &pill_fill);
            rt.DrawRoundedRectangle(&pill_rr, &pill_border, 1.0, None);
        }

        if let Some(fmt) = params.title_format {
            let _ = unsafe { fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER) };
            let _ = unsafe { fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER) };
            let h_pad = scale_dip_to_px_f32(6.0, params.dpi).max(4.0);
            let text_rect = D2D_RECT_F {
                left: (pill_rect.left + h_pad).min(pill_rect.right),
                top: pill_rect.top,
                right: (pill_rect.right - h_pad).max(pill_rect.left),
                bottom: pill_rect.bottom,
            };
            let title_wide: Vec<u16> = params.title_text.encode_utf16().collect();
            unsafe {
                rt.DrawText(
                    &title_wide,
                    fmt,
                    &text_rect,
                    &text_brush,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        }
    }

    // 7. Optional inline 3-row quick-action context menu ("唤出 / 最小化 / 关闭").
    if let (Some(card_i32), Some(items_i32)) =
        (params.layout.menu_card_rect, params.layout.menu_item_rects)
    {
        let card_rect = rect_i32_to_d2d(card_i32);
        let card_corner = scale_dip_to_px_f32(7.0, params.dpi).max(4.0);
        let card_rr = D2D1_ROUNDED_RECT {
            rect: card_rect,
            radiusX: card_corner,
            radiusY: card_corner,
        };
        let card_fill = create_solid_brush(rt, d2d_color_rgba(18, 22, 32, 0.96))?;
        let card_border = create_solid_brush(rt, d2d_color_rgba(255, 255, 255, 0.18))?;
        unsafe {
            rt.FillRoundedRectangle(&card_rr, &card_fill);
            rt.DrawRoundedRectangle(&card_rr, &card_border, 1.0, None);
        }

        if let Some(fmt) = params.menu_format {
            let _ = unsafe { fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER) };
            let _ = unsafe { fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER) };

            let normal_text = create_solid_brush(rt, d2d_color_rgba(241, 245, 249, 0.95))?;
            let close_text = create_solid_brush(rt, d2d_color_rgba(252, 165, 165, 0.98))?;
            let hover_fill = create_solid_brush(rt, d2d_color_rgba(59, 130, 246, 0.28))?;
            let close_hover_fill = create_solid_brush(rt, d2d_color_rgba(239, 68, 68, 0.28))?;
            let row_corner = scale_dip_to_px_f32(4.0, params.dpi).max(3.0);

            for option in AnchorMenuOption::ALL {
                let idx = option.index();
                let row_rect = rect_i32_to_d2d(items_i32[idx]);
                if params.hovered_menu_idx == Some(idx) {
                    let row_rr = D2D1_ROUNDED_RECT {
                        rect: row_rect,
                        radiusX: row_corner,
                        radiusY: row_corner,
                    };
                    let fill_brush = if option == AnchorMenuOption::Close {
                        &close_hover_fill
                    } else {
                        &hover_fill
                    };
                    unsafe {
                        rt.FillRoundedRectangle(&row_rr, fill_brush);
                    }
                }

                let label_wide: Vec<u16> = option.label().encode_utf16().collect();
                let fg_brush = if option == AnchorMenuOption::Close {
                    &close_text
                } else {
                    &normal_text
                };
                unsafe {
                    rt.DrawText(
                        &label_wide,
                        fmt,
                        &row_rect,
                        fg_brush,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
            }
        }
    }

    Ok(())
}

fn create_solid_brush(
    rt: &ID2D1DCRenderTarget,
    color: windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F,
) -> Win32Result<windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush> {
    unsafe { rt.CreateSolidColorBrush(&color, None) }.map_err(|source| Win32Error::WinApi {
        context: "ID2D1RenderTarget::CreateSolidColorBrush",
        source,
    })
}

const fn rect_i32_to_d2d(rect: RectI32) -> D2D_RECT_F {
    D2D_RECT_F {
        left: rect.left as f32,
        top: rect.top as f32,
        right: rect.right as f32,
        bottom: rect.bottom as f32,
    }
}

#[cfg(test)]
mod tests {
    use std::thread;
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

    use super::*;

    #[test]
    fn occlusion_ratio_handles_inverted_rects_and_negative_quadrants() {
        assert_eq!(
            compute_occlusion_ratio(
                RectI32::new(100, 100, 50, 200),
                &[RectI32::new(0, 0, 300, 300)]
            ),
            0.0
        );
        let neg_target = RectI32::new(-1920, -1080, -1600, -760);
        let neg_cover = RectI32::new(-1920, -1080, -1760, -760);
        assert!((compute_occlusion_ratio(neg_target, &[neg_cover]) - 0.50).abs() < f32::EPSILON);
    }

    #[test]
    fn ole_sta_guard_degrades_gracefully_on_mta_thread() {
        let handle = thread::spawn(|| {
            let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            assert!(hr.is_ok());
            let mut mgr = AnchorOverlayManager::new();
            assert_eq!(mgr.active_anchor_count(), 0);
            mgr.shutdown_all();
            drop(mgr);
            unsafe {
                CoUninitialize();
            }
        });
        handle.join().expect("MTA thread must not panic");
    }
}
