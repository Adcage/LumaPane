//! Dual-layer True Acrylic backdrop manager (`LumaPane.AcrylicBackdrop`).
//!
//! Coordinates host-window uniform translucency strictly through
//! [`lumapane_win32::WindowStateRegistry::set_acrylic_mode`] while positioning an owned,
//! click-through, non-layered `LumaPane.AcrylicBackdrop` composition window immediately
//! behind the target window (`Target -> AcrylicBackdrop -> TopmostBorder`).
//!
//! Primary rendering engine (`Windows.UI.Composition` HostBackdropBrush):
//! - Uses `Compositor::CreateHostBackdropBrush()` bound to a `WS_EX_NOREDIRECTIONBITMAP`
//!   non-activating popup via `ICompositorDesktopInterop::CreateDesktopWindowTarget`.
//! - Chains D2D1 `GaussianBlur` (`0..=48 px` real live adjustable radius, hard border mode to
//!   eliminate edge bleed) + `Saturation` vibrancy boost + a clean `CompositionColorBrush`
//!   glass tint layer inside a `ContainerVisual`.
//! - Keeps 60fps zero-copy GPU behind-window blur active continuously even while unfocused,
//!   with zero focus theft and zero system acrylic noise mud.
//!
//! Fallback engine:
//! - On systems where `Windows.UI.Composition` `HostBackdropBrush` is unavailable, gracefully
//!   falls back to `DwmExtendFrameIntoClientArea(-1)` + `SetWindowCompositionAttribute`
//!   (selecting `ACCENT_DISABLED` at `0 px`, `ACCENT_ENABLE_BLURBEHIND` for light blur, or
//!   `ACCENT_ENABLE_ACRYLICBLURBEHIND` for heavier blur).

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::size_of;
use std::ptr;
use std::sync::OnceLock;

use lumapane_core::{
    AcrylicTone, AppConfig, HwndId, RectI32, ACRYLIC_BLUR_RADIUS_MAX_PX,
    ACRYLIC_BLUR_RADIUS_MIN_PX, ACRYLIC_OPACITY_MAX_PERCENT, ACRYLIC_OPACITY_MIN_PERCENT,
};
use lumapane_win32::{
    get_dpi_for_hwnd, get_extended_frame_bounds, hwnd_from_id, id_from_hwnd, is_valid_window,
    is_window_cloaked, is_window_minimized, is_window_visible, is_windows_11_or_newer,
    query_window_corner_kind, scale_dip_to_px, Win32Error, Win32Result, WindowCornerKind,
    WindowStateRegistry,
};
use tracing::{debug, info, trace, warn};
use windows::core::{h, implement, s, w, Error as WinError, GUID, HSTRING, Interface, PCWSTR};
use windows::Foundation::Numerics::Vector2;
use windows::Foundation::{IPropertyValue, PropertyValue};
use windows::Graphics::Effects::{
    IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectSource_Impl, IGraphicsEffect_Impl,
};
use windows::System::{DispatcherQueue, DispatcherQueueController};
use windows::UI::Color as UiColor;
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::{
    CompositionBackdropBrush, CompositionBrush, CompositionEffectSourceParameter, Compositor,
    ContainerVisual, SpriteVisual,
};
use windows::Win32::Foundation::{
    GetLastError, BOOL, ERROR_CLASS_ALREADY_EXISTS, E_INVALIDARG, HINSTANCE, HMODULE, HWND,
    LPARAM, LRESULT, RECT, WPARAM,
};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_COLOR_F, D2D1_GRADIENT_STOP, D2D_POINT_2F, D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{
    CLSID_D2D1GaussianBlur, CLSID_D2D1Saturation, ID2D1DCRenderTarget, D2D1_EXTEND_MODE_CLAMP,
    D2D1_GAMMA_2_2, D2D1_GAUSSIANBLUR_OPTIMIZATION_BALANCED,
    D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION, D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES,
    D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES, D2D1_ROUNDED_RECT, D2D1_SATURATION_PROP_SATURATION,
};
use windows::Win32::Graphics::Dwm::{
    DwmEnableBlurBehindWindow, DwmExtendFrameIntoClientArea, DwmSetWindowAttribute,
    DWMSBT_TRANSIENTWINDOW, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_HOSTBACKDROPBRUSH,
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND, DWMWCP_ROUND, DWMWCP_ROUNDSMALL,
    DWM_BB_ENABLE, DWM_BLURBEHIND, DWM_SYSTEMBACKDROP_TYPE, DWM_WINDOW_CORNER_PREFERENCE,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, FillRect, GetStockObject, BLACK_BRUSH, HBRUSH, HDC, HRGN, PAINTSTRUCT,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::Win32::System::WinRT::Graphics::Direct2D::{
    IGraphicsEffectD2D1Interop, IGraphicsEffectD2D1Interop_Impl, GRAPHICS_EFFECT_PROPERTY_MAPPING,
    GRAPHICS_EFFECT_PROPERTY_MAPPING_DIRECT,
};
use windows::Win32::System::WinRT::{
    CreateDispatcherQueueController, DispatcherQueueOptions, DQTAT_COM_NONE, DQTYPE_THREAD_CURRENT,
};
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect, GetWindow, GetWindowLongPtrW,
    IsWindow, IsWindowVisible, LoadCursorW, RegisterClassW, SetWindowPos, GWL_EXSTYLE,
    GW_HWNDPREV, HTTRANSPARENT, HWND_NOTOPMOST, HWND_TOP, HWND_TOPMOST, IDC_ARROW, MA_NOACTIVATE,
    SET_WINDOW_POS_FLAGS, SWP_HIDEWINDOW, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
    SWP_SHOWWINDOW, WM_ACTIVATE, WM_ERASEBKGND, WM_MOUSEACTIVATE, WM_NCACTIVATE, WM_NCHITTEST,
    WM_PAINT, WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

use crate::d2d::{D2dContext, PixelSize};
use crate::layered_hwnd::{LayeredSurfaceWindow, LayeredWindowOptions};

const MODULE_NAME: &str = "overlay::acrylic";
const ACRYLIC_BACKDROP_CLASS_NAME: &str = "LumaPane.AcrylicBackdrop";
const LIQUID_RIM_WINDOW_OPTIONS: LayeredWindowOptions = LayeredWindowOptions {
    class_suffix: "AcrylicLiquidRim",
    click_through: true,
    topmost: false,
    exclude_from_capture: false,
};

const WCA_ACCENT_POLICY: u32 = 19;
const ACCENT_DISABLED: u32 = 0;
const ACCENT_ENABLE_BLURBEHIND: u32 = 3;
const ACCENT_ENABLE_ACRYLICBLURBEHIND: u32 = 4;
const ACCENT_ENABLE_HOSTBACKDROP: u32 = 5;

// D2D1_BORDER_MODE_HARD (1): prevents dark/transparent edge bleed along window perimeter.
const D2D1_BORDER_MODE_HARD_VALUE: u32 = 1;

// `HostBackdropBrush` on Windows 11 already includes DWM's native ~22-26px pre-blur.
// - 0 px: hide backdrop blur visual completely -> 100% sharp clear tinted glass.
// - 1..=20 px: ramp native HostBackdropBrush opacity smoothly (0..100% with perceptual gamma 0.85)
//   and vibrancy saturation so light-to-medium radii (e.g. default 14px) look luminous and airy.
// - 21..=48 px: stack strong incremental D2D1GaussianBlur ((radius - 20) * 1.4) on top of
//   HostBackdropBrush so 32px..48px visibly deepen beyond the native DWM frost into creamy glass.
const NATIVE_HOST_BACKDROP_BASE_RADIUS_PX: u8 = 20;
const EXTRA_BLUR_RADIUS_TO_D2D_SIGMA_SCALE: f32 = 1.4;

#[implement(IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectD2D1Interop)]
struct D2dGaussianBlurEffect {
    name: RefCell<HSTRING>,
    blur_sigma: f32,
    source: IGraphicsEffectSource,
}

impl D2dGaussianBlurEffect {
    fn into_effect(blur_sigma: f32, source: IGraphicsEffectSource) -> IGraphicsEffect {
        Self {
            name: RefCell::new(h!("Blur").clone()),
            blur_sigma: blur_sigma.max(0.0),
            source,
        }
        .into()
    }
}

impl IGraphicsEffectSource_Impl for D2dGaussianBlurEffect_Impl {}

impl IGraphicsEffect_Impl for D2dGaussianBlurEffect_Impl {
    fn Name(&self) -> windows::core::Result<HSTRING> {
        Ok(self.name.borrow().clone())
    }

    fn SetName(&self, name: &HSTRING) -> windows::core::Result<()> {
        *self.name.borrow_mut() = name.clone();
        Ok(())
    }
}

impl IGraphicsEffectD2D1Interop_Impl for D2dGaussianBlurEffect_Impl {
    fn GetEffectId(&self) -> windows::core::Result<GUID> {
        Ok(CLSID_D2D1GaussianBlur)
    }

    fn GetNamedPropertyMapping(
        &self,
        name: &PCWSTR,
        index: *mut u32,
        mapping: *mut GRAPHICS_EFFECT_PROPERTY_MAPPING,
    ) -> windows::core::Result<()> {
        let prop_name = unsafe { name.to_string() }.unwrap_or_default();
        if prop_name == "BlurAmount" {
            unsafe {
                if !index.is_null() {
                    *index = D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION.0 as u32;
                }
                if !mapping.is_null() {
                    *mapping = GRAPHICS_EFFECT_PROPERTY_MAPPING_DIRECT;
                }
            }
            Ok(())
        } else {
            Err(WinError::from_hresult(E_INVALIDARG))
        }
    }

    fn GetPropertyCount(&self) -> windows::core::Result<u32> {
        Ok(3)
    }

    fn GetProperty(&self, index: u32) -> windows::core::Result<IPropertyValue> {
        let insp = match index {
            0 => PropertyValue::CreateSingle(self.blur_sigma)?,
            1 => PropertyValue::CreateUInt32(D2D1_GAUSSIANBLUR_OPTIMIZATION_BALANCED.0 as u32)?,
            2 => PropertyValue::CreateUInt32(D2D1_BORDER_MODE_HARD_VALUE)?,
            _ => return Err(WinError::from_hresult(E_INVALIDARG)),
        };
        insp.cast()
    }

    fn GetSource(&self, index: u32) -> windows::core::Result<IGraphicsEffectSource> {
        if index == 0 {
            Ok(self.source.clone())
        } else {
            Err(WinError::from_hresult(E_INVALIDARG))
        }
    }

    fn GetSourceCount(&self) -> windows::core::Result<u32> {
        Ok(1)
    }
}

#[implement(IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectD2D1Interop)]
struct D2dSaturationEffect {
    name: RefCell<HSTRING>,
    saturation: f32,
    source: IGraphicsEffectSource,
}

impl D2dSaturationEffect {
    fn into_effect(saturation: f32, source: IGraphicsEffectSource) -> IGraphicsEffect {
        Self {
            name: RefCell::new(h!("Sat").clone()),
            saturation: saturation.clamp(0.0, 2.0),
            source,
        }
        .into()
    }
}

impl IGraphicsEffectSource_Impl for D2dSaturationEffect_Impl {}

impl IGraphicsEffect_Impl for D2dSaturationEffect_Impl {
    fn Name(&self) -> windows::core::Result<HSTRING> {
        Ok(self.name.borrow().clone())
    }

    fn SetName(&self, name: &HSTRING) -> windows::core::Result<()> {
        *self.name.borrow_mut() = name.clone();
        Ok(())
    }
}

impl IGraphicsEffectD2D1Interop_Impl for D2dSaturationEffect_Impl {
    fn GetEffectId(&self) -> windows::core::Result<GUID> {
        Ok(CLSID_D2D1Saturation)
    }

    fn GetNamedPropertyMapping(
        &self,
        name: &PCWSTR,
        index: *mut u32,
        mapping: *mut GRAPHICS_EFFECT_PROPERTY_MAPPING,
    ) -> windows::core::Result<()> {
        let prop_name = unsafe { name.to_string() }.unwrap_or_default();
        if prop_name == "Saturation" {
            unsafe {
                if !index.is_null() {
                    *index = D2D1_SATURATION_PROP_SATURATION.0 as u32;
                }
                if !mapping.is_null() {
                    *mapping = GRAPHICS_EFFECT_PROPERTY_MAPPING_DIRECT;
                }
            }
            Ok(())
        } else {
            Err(WinError::from_hresult(E_INVALIDARG))
        }
    }

    fn GetPropertyCount(&self) -> windows::core::Result<u32> {
        Ok(1)
    }

    fn GetProperty(&self, index: u32) -> windows::core::Result<IPropertyValue> {
        if index == 0 {
            PropertyValue::CreateSingle(self.saturation)?.cast()
        } else {
            Err(WinError::from_hresult(E_INVALIDARG))
        }
    }

    fn GetSource(&self, index: u32) -> windows::core::Result<IGraphicsEffectSource> {
        if index == 0 {
            Ok(self.source.clone())
        } else {
            Err(WinError::from_hresult(E_INVALIDARG))
        }
    }

    fn GetSourceCount(&self) -> windows::core::Result<u32> {
        Ok(1)
    }
}

struct ThreadCompositionRuntime {
    _dispatcher_controller: Option<DispatcherQueueController>,
    compositor: Compositor,
}

thread_local! {
    static THREAD_COMPOSITION_RUNTIME: RefCell<Option<Result<ThreadCompositionRuntime, String>>> =
        const { RefCell::new(None) };
}

fn with_thread_compositor<T>(f: impl FnOnce(&Compositor) -> Result<T, String>) -> Result<T, String> {
    THREAD_COMPOSITION_RUNTIME.with(|cell| {
        let mut slot = cell.borrow_mut();
        if slot.is_none() {
            *slot = Some(init_thread_composition_runtime());
        }
        match slot.as_ref() {
            Some(Ok(rt)) => f(&rt.compositor),
            Some(Err(err)) => Err(err.clone()),
            None => Err("Composition runtime uninitialized".to_string()),
        }
    })
}

fn init_thread_composition_runtime() -> Result<ThreadCompositionRuntime, String> {
    let controller = if DispatcherQueue::GetForCurrentThread().is_ok() {
        None
    } else {
        let options = DispatcherQueueOptions {
            dwSize: size_of::<DispatcherQueueOptions>() as u32,
            threadType: DQTYPE_THREAD_CURRENT,
            apartmentType: DQTAT_COM_NONE,
        };
        let created = unsafe { CreateDispatcherQueueController(options) }
            .map_err(|err| format!("CreateDispatcherQueueController failed: {err}"))?;
        Some(created)
    };

    let compositor =
        Compositor::new().map_err(|err| format!("Windows.UI.Composition::Compositor::new: {err}"))?;
    Ok(ThreadCompositionRuntime {
        _dispatcher_controller: controller,
        compositor,
    })
}

struct CompositionBackdropPipeline {
    target: DesktopWindowTarget,
    root_visual: ContainerVisual,
    blur_visual: SpriteVisual,
    tint_visual: SpriteVisual,
    host_backdrop: CompositionBackdropBrush,
}

impl CompositionBackdropPipeline {
    fn attach(hwnd: HWND, initial_size: PixelSize) -> Result<Self, String> {
        with_thread_compositor(|compositor| {
            let desktop_interop: ICompositorDesktopInterop = compositor
                .cast()
                .map_err(|err| format!("cast ICompositorDesktopInterop: {err}"))?;
            let target = unsafe { desktop_interop.CreateDesktopWindowTarget(hwnd, false) }
                .map_err(|err| format!("CreateDesktopWindowTarget: {err}"))?;
            let host_backdrop = compositor
                .CreateHostBackdropBrush()
                .map_err(|err| format!("CreateHostBackdropBrush: {err}"))?;

            let root_visual = compositor
                .CreateContainerVisual()
                .map_err(|err| format!("CreateContainerVisual: {err}"))?;
            root_visual
                .SetSize(Vector2::new(
                    initial_size.width as f32,
                    initial_size.height as f32,
                ))
                .map_err(|err| format!("root_visual.SetSize: {err}"))?;

            let blur_visual = compositor
                .CreateSpriteVisual()
                .map_err(|err| format!("CreateSpriteVisual(blur): {err}"))?;
            blur_visual
                .SetRelativeSizeAdjustment(Vector2::new(1.0, 1.0))
                .map_err(|err| format!("blur_visual.SetRelativeSizeAdjustment: {err}"))?;

            let tint_visual = compositor
                .CreateSpriteVisual()
                .map_err(|err| format!("CreateSpriteVisual(tint): {err}"))?;
            tint_visual
                .SetRelativeSizeAdjustment(Vector2::new(1.0, 1.0))
                .map_err(|err| format!("tint_visual.SetRelativeSizeAdjustment: {err}"))?;

            let children = root_visual
                .Children()
                .map_err(|err| format!("root_visual.Children: {err}"))?;
            children
                .InsertAtTop(&blur_visual)
                .map_err(|err| format!("InsertAtTop(blur_visual): {err}"))?;
            children
                .InsertAtTop(&tint_visual)
                .map_err(|err| format!("InsertAtTop(tint_visual): {err}"))?;

            target
                .SetRoot(&root_visual)
                .map_err(|err| format!("DesktopWindowTarget.SetRoot: {err}"))?;

            Ok(Self {
                target,
                root_visual,
                blur_visual,
                tint_visual,
                host_backdrop,
            })
        })
    }

    fn set_size(&self, size: PixelSize) -> Result<(), String> {
        self.root_visual
            .SetSize(Vector2::new(size.width as f32, size.height as f32))
            .map_err(|err| format!("root_visual.SetSize: {err}"))
    }

    fn apply_visual(&self, tone: AcrylicTone, blur_radius_px: u8) -> Result<(), String> {
        let clamped_radius = blur_radius_px.clamp(
            ACRYLIC_BLUR_RADIUS_MIN_PX,
            ACRYLIC_BLUR_RADIUS_MAX_PX,
        );
        with_thread_compositor(|compositor| {
            if clamped_radius == 0 {
                self.blur_visual
                    .SetIsVisible(false)
                    .map_err(|err| format!("blur_visual.SetIsVisible(false): {err}"))?;
                self.blur_visual
                    .SetOpacity(0.0)
                    .map_err(|err| format!("blur_visual.SetOpacity(0.0): {err}"))?;
            } else {
                let source_param: IGraphicsEffectSource =
                    CompositionEffectSourceParameter::Create(h!("Backdrop"))
                        .map_err(|err| format!("CompositionEffectSourceParameter::Create: {err}"))?
                        .cast()
                        .map_err(|err| format!("cast source_param: {err}"))?;

                let effect_root: IGraphicsEffect =
                    if clamped_radius <= NATIVE_HOST_BACKDROP_BASE_RADIUS_PX {
                        // HostBackdropBrush already carries DWM's native light frost blur; only
                        // apply vibrancy saturation and ramp visual opacity smoothly from 1..12px.
                        D2dSaturationEffect::into_effect(
                            acrylic_tone_saturation(tone),
                            source_param,
                        )
                    } else {
                        let extra_px =
                            f32::from(clamped_radius - NATIVE_HOST_BACKDROP_BASE_RADIUS_PX);
                        let sigma = extra_px * EXTRA_BLUR_RADIUS_TO_D2D_SIGMA_SCALE;
                        let blur_effect = D2dGaussianBlurEffect::into_effect(sigma, source_param);
                        let blur_source: IGraphicsEffectSource = blur_effect
                            .cast()
                            .map_err(|err| format!("cast blur_effect: {err}"))?;
                        D2dSaturationEffect::into_effect(
                            acrylic_tone_saturation(tone),
                            blur_source,
                        )
                    };

                let factory = compositor
                    .CreateEffectFactory(&effect_root)
                    .map_err(|err| format!("CreateEffectFactory: {err}"))?;
                let effect_brush = factory
                    .CreateBrush()
                    .map_err(|err| format!("effect_factory.CreateBrush: {err}"))?;
                effect_brush
                    .SetSourceParameter(h!("Backdrop"), &self.host_backdrop)
                    .map_err(|err| format!("SetSourceParameter(Backdrop): {err}"))?;
                let blur_brush: CompositionBrush = effect_brush
                    .cast()
                    .map_err(|err| format!("cast effect_brush to CompositionBrush: {err}"))?;

                let blur_opacity = if tone == AcrylicTone::LiquidGlass {
                    if clamped_radius < NATIVE_HOST_BACKDROP_BASE_RADIUS_PX {
                        // Dewy liquid-glass curve: stays crystal-clear & luminous across light/mid
                        // radii (e.g. ~51% at 14px) instead of turning cloudy.
                        let ratio = f32::from(clamped_radius)
                            / f32::from(NATIVE_HOST_BACKDROP_BASE_RADIUS_PX);
                        ratio.powf(1.05) * 0.74
                    } else {
                        let extra_ratio =
                            f32::from(clamped_radius - NATIVE_HOST_BACKDROP_BASE_RADIUS_PX)
                                / f32::from(
                                    ACRYLIC_BLUR_RADIUS_MAX_PX
                                        - NATIVE_HOST_BACKDROP_BASE_RADIUS_PX,
                                );
                        (0.74 + extra_ratio * 0.26).min(1.0)
                    }
                } else if clamped_radius < NATIVE_HOST_BACKDROP_BASE_RADIUS_PX {
                    let ratio =
                        f32::from(clamped_radius) / f32::from(NATIVE_HOST_BACKDROP_BASE_RADIUS_PX);
                    ratio.powf(0.85)
                } else {
                    1.0
                };
                self.blur_visual
                    .SetBrush(&blur_brush)
                    .map_err(|err| format!("blur_visual.SetBrush: {err}"))?;
                self.blur_visual
                    .SetOpacity(blur_opacity)
                    .map_err(|err| format!("blur_visual.SetOpacity: {err}"))?;
                self.blur_visual
                    .SetIsVisible(true)
                    .map_err(|err| format!("blur_visual.SetIsVisible(true): {err}"))?;
            }

            let tint_brush = compositor
                .CreateColorBrushWithColor(acrylic_tone_composition_color(tone, clamped_radius))
                .map_err(|err| format!("CreateColorBrushWithColor: {err}"))?;
            self.tint_visual
                .SetBrush(&tint_brush)
                .map_err(|err| format!("tint_visual.SetBrush: {err}"))?;

            Ok(())
        })
    }
}

impl Drop for CompositionBackdropPipeline {
    fn drop(&mut self) {
        let _ = self.target.Close();
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct AccentPolicy {
    accent_state: u32,
    accent_flags: u32,
    gradient_color: u32,
    animation_id: u32,
}

#[repr(C)]
struct WindowCompositionAttribData {
    attrib: u32,
    pv_data: *mut c_void,
    cb_data: usize,
}

type SetWindowCompositionAttributeFn =
    unsafe extern "system" fn(HWND, *mut WindowCompositionAttribData) -> BOOL;

fn resolve_set_window_composition_attribute() -> Option<SetWindowCompositionAttributeFn> {
    static FN_CACHE: OnceLock<Option<SetWindowCompositionAttributeFn>> = OnceLock::new();
    *FN_CACHE.get_or_init(|| unsafe {
        let user32 = GetModuleHandleW(w!("user32.dll")).ok()?;
        let proc = GetProcAddress(user32, s!("SetWindowCompositionAttribute"))?;
        Some(std::mem::transmute::<
            unsafe extern "system" fn() -> isize,
            SetWindowCompositionAttributeFn,
        >(proc))
    })
}

/// Owned non-layered, click-through, non-activating Win32 window hosting either
/// `Windows.UI.Composition` `HostBackdropBrush` (primary) or SWCA fallback blur.
struct AcrylicNativeWindow {
    hwnd: HWND,
    composition: Option<CompositionBackdropPipeline>,
    visible: bool,
    last_bounds: Option<RectI32>,
}

impl AcrylicNativeWindow {
    fn create(initially_topmost: bool, initial_size: PixelSize) -> Win32Result<Self> {
        let class_wide: Vec<u16> = ACRYLIC_BACKDROP_CLASS_NAME
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let hinstance = query_module_hinstance()?;
        register_acrylic_window_class(hinstance, &class_wide)?;

        // Try Windows.UI.Composition HostBackdropBrush first (supports real 0..48px Gaussian blur
        // + vibrancy saturation boost with WS_EX_NOREDIRECTIONBITMAP).
        if let Ok(win) = Self::create_composition_backed(
            hinstance,
            &class_wide,
            initially_topmost,
            initial_size,
        ) {
            return Ok(win);
        }

        // Fallback to classic non-layered glass frame + SWCA acrylic when Composition is unavailable.
        Self::create_swca_fallback(hinstance, &class_wide, initially_topmost)
    }

    fn create_composition_backed(
        hinstance: HINSTANCE,
        class_wide: &[u16],
        initially_topmost: bool,
        initial_size: PixelSize,
    ) -> Result<Self, String> {
        let mut ex_style =
            WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT;
        if initially_topmost {
            ex_style |= WS_EX_TOPMOST;
        }

        let empty_title = [0u16];
        let hwnd = unsafe {
            CreateWindowExW(
                ex_style,
                PCWSTR(class_wide.as_ptr()),
                PCWSTR(empty_title.as_ptr()),
                WS_POPUP,
                0,
                0,
                initial_size.width as i32,
                initial_size.height as i32,
                HWND::default(),
                None,
                hinstance,
                None,
            )
        }
        .map_err(|err| format!("CreateWindowExW(AcrylicBackdrop/Composition): {err}"))?;

        // Non-UWP Win32 HWNDs MUST opt in via DWMWA_USE_HOSTBACKDROPBRUSH (Win11+) or
        // ACCENT_ENABLE_HOSTBACKDROP (Win10); otherwise Compositor::CreateHostBackdropBrush()
        // renders opaque/empty instead of sampling the desktop behind the window.
        if !enable_win32_host_backdrop_opt_in(hwnd) {
            let _ = unsafe { DestroyWindow(hwnd) };
            warn!(
                module = MODULE_NAME,
                action = "acrylic_host_backdrop_opt_in_unavailable",
                "Neither DWMWA_USE_HOSTBACKDROPBRUSH nor ACCENT_ENABLE_HOSTBACKDROP succeeded; falling back to SWCA"
            );
            return Err("HostBackdropBrush DWM opt-in unsupported".to_string());
        }

        match CompositionBackdropPipeline::attach(hwnd, initial_size) {
            Ok(composition) => Ok(Self {
                hwnd,
                composition: Some(composition),
                visible: false,
                last_bounds: None,
            }),
            Err(err) => {
                let _ = unsafe { DestroyWindow(hwnd) };
                warn!(
                    module = MODULE_NAME,
                    action = "acrylic_composition_attach_fallback",
                    error = %err,
                    "Windows.UI.Composition HostBackdropBrush unavailable; falling back to SWCA"
                );
                Err(err)
            }
        }
    }

    fn create_swca_fallback(
        hinstance: HINSTANCE,
        class_wide: &[u16],
        initially_topmost: bool,
    ) -> Win32Result<Self> {
        let mut ex_style = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT;
        if initially_topmost {
            ex_style |= WS_EX_TOPMOST;
        }

        let empty_title = [0u16];
        let hwnd = unsafe {
            CreateWindowExW(
                ex_style,
                PCWSTR(class_wide.as_ptr()),
                PCWSTR(empty_title.as_ptr()),
                WS_POPUP,
                0,
                0,
                1,
                1,
                HWND::default(),
                None,
                hinstance,
                None,
            )
        }
        .map_err(|source| Win32Error::WinApi {
            context: "CreateWindowExW(AcrylicBackdrop/SWCA)",
            source,
        })?;

        let full_glass_margins = MARGINS {
            cxLeftWidth: -1,
            cxRightWidth: -1,
            cyTopHeight: -1,
            cyBottomHeight: -1,
        };
        if let Err(err) = unsafe { DwmExtendFrameIntoClientArea(hwnd, &full_glass_margins) } {
            warn!(
                module = MODULE_NAME,
                action = "extend_acrylic_glass_frame_failed",
                backdrop_hwnd = id_from_hwnd(hwnd).as_i64(),
                error = %err,
                "DwmExtendFrameIntoClientArea(-1) failed on AcrylicBackdrop fallback"
            );
        }

        Ok(Self {
            hwnd,
            composition: None,
            visible: false,
            last_bounds: None,
        })
    }

    #[must_use]
    fn hwnd_id(&self) -> HwndId {
        id_from_hwnd(self.hwnd)
    }

    #[must_use]
    fn raw(&self) -> HWND {
        self.hwnd
    }

    #[must_use]
    fn is_visible(&self) -> bool {
        self.visible
    }

    #[must_use]
    fn is_composition_backed(&self) -> bool {
        self.composition.is_some()
    }

    fn hide(&mut self) -> Win32Result<()> {
        if !self.visible {
            return Ok(());
        }
        unsafe {
            SetWindowPos(
                self.hwnd,
                HWND::default(),
                0,
                0,
                0,
                0,
                SWP_HIDEWINDOW | SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER,
            )
        }
        .map_err(|source| Win32Error::WinApi {
            context: "SetWindowPos(AcrylicBackdrop::hide)",
            source,
        })?;
        self.visible = false;
        Ok(())
    }

    fn show_behind_target(&mut self, target_raw: HWND, bounds: RectI32) -> Win32Result<()> {
        let mut flags = SWP_NOACTIVATE;
        if !self.visible {
            flags |= SWP_SHOWWINDOW;
        }
        let geometry_unchanged = self.visible && self.last_bounds == Some(bounds);
        if geometry_unchanged {
            flags |= SWP_NOMOVE | SWP_NOSIZE;
        }

        unsafe {
            SetWindowPos(
                self.hwnd,
                target_raw,
                bounds.left,
                bounds.top,
                bounds.width(),
                bounds.height(),
                flags,
            )
        }
        .map_err(|source| Win32Error::WinApi {
            context: "SetWindowPos(AcrylicBackdrop::show_behind_target)",
            source,
        })?;

        self.visible = true;
        self.last_bounds = Some(bounds);
        Ok(())
    }
}

impl Drop for AcrylicNativeWindow {
    fn drop(&mut self) {
        // Drop DesktopWindowTarget before DestroyWindow so DComp releases HWND ownership cleanly.
        self.composition = None;
        if !self.hwnd.0.is_null() && unsafe { IsWindow(self.hwnd) }.as_bool() {
            let _ = unsafe { DestroyWindow(self.hwnd) };
        }
        self.hwnd = HWND::default();
        self.visible = false;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct LiquidRimCacheKey {
    size: PixelSize,
    corner_kind: WindowCornerKind,
    dpi: u32,
}

struct AcrylicEntry {
    window: AcrylicNativeWindow,
    liquid_rim: Option<LayeredSurfaceWindow>,
    liquid_rim_cache: Option<LiquidRimCacheKey>,
    liquid_rim_redraw_count: u64,
    applied_size: Option<PixelSize>,
    applied_tone: Option<AcrylicTone>,
    applied_blur_radius: Option<u8>,
    applied_corner_kind: Option<WindowCornerKind>,
    composition_visual_ok: bool,
    swca_applied: bool,
    redraw_count: u64,
}

/// Manages per-window `LumaPane.AcrylicBackdrop` live GPU Gaussian-blur acrylic surfaces
/// positioned immediately behind each acrylic-enabled target window.
#[derive(Default)]
pub struct AcrylicBackdropManager {
    entries: HashMap<HwndId, AcrylicEntry>,
    acrylic_opacity_override: Option<u8>,
    acrylic_blur_radius_override: Option<u8>,
}

impl AcrylicBackdropManager {
    /// Creates an empty [`AcrylicBackdropManager`] with no allocated Win32 surfaces.
    #[must_use]
    pub fn new() -> Self {
        Self {
            entries: HashMap::new(),
            acrylic_opacity_override: None,
            acrylic_blur_radius_override: None,
        }
    }

    /// Enables or disables dual-layer True Acrylic on `target_hwnd`.
    ///
    /// Host window opacity is coordinated solely through [`WindowStateRegistry::set_acrylic_mode`]
    /// so `ARCH001` WAL recovery invariants remain intact.
    pub fn set_acrylic(
        &mut self,
        d2d: &mut D2dContext,
        target_hwnd: HwndId,
        enabled: bool,
        config: &AppConfig,
        registry: &mut WindowStateRegistry,
    ) -> Win32Result<bool> {
        let _ = d2d;
        if !is_valid_window(target_hwnd) {
            self.remove_window(target_hwnd, registry);
            return Err(Win32Error::InvalidWindow(target_hwnd));
        }

        if !enabled {
            let had_entry = self.entries.remove(&target_hwnd).is_some();
            let res = registry.set_acrylic_mode(
                target_hwnd,
                false,
                self.effective_opacity_percent(config),
            )?;
            if had_entry {
                info!(
                    module = MODULE_NAME,
                    action = "disable_acrylic_backdrop",
                    target_hwnd = target_hwnd.as_i64(),
                    "Disabled dual-layer True Acrylic backdrop"
                );
            }
            return Ok(res);
        }

        let eff_opacity = self.effective_opacity_percent(config);
        registry.set_acrylic_mode(target_hwnd, true, eff_opacity)?;

        if let Err(err) = self.sync_entry_surface(Some(d2d), target_hwnd, config, registry) {
            self.entries.remove(&target_hwnd);
            let _ = registry.set_acrylic_mode(target_hwnd, false, eff_opacity);
            return Err(err);
        }

        info!(
            module = MODULE_NAME,
            action = "enable_acrylic_backdrop",
            target_hwnd = target_hwnd.as_i64(),
            tone = ?config.filters.acrylic_tone,
            blur_radius_px = self.effective_blur_radius_px(config),
            opacity_percent = eff_opacity,
            composition_backed = self
                .is_composition_acrylic_active_for(target_hwnd)
                .unwrap_or(false),
            "Enabled dual-layer True Acrylic backdrop"
        );
        Ok(true)
    }

    /// Synchronizes geometry, Composition/DWM blur radius & tone, corner preference, and
    /// behind-target Z-order for `target_hwnd` if Acrylic is currently active on it.
    pub fn sync_window(
        &mut self,
        d2d: &mut D2dContext,
        target_hwnd: HwndId,
        config: &AppConfig,
        registry: &WindowStateRegistry,
    ) -> Win32Result<()> {
        if !self.entries.contains_key(&target_hwnd) {
            return Ok(());
        }
        if !is_valid_window(target_hwnd) {
            self.entries.remove(&target_hwnd);
            return Ok(());
        }
        self.sync_entry_surface(Some(d2d), target_hwnd, config, registry)
    }

    /// Ensures `LumaPane.AcrylicBackdrop` sits immediately behind `target_hwnd` in Win32 Z-order
    /// (and, for `LiquidGlass`, `LumaPane.AcrylicLiquidRim` sits immediately above `target_hwnd`).
    pub fn sync_z_order_behind_target(&self, target_hwnd: HwndId) {
        let Some(entry) = self.entries.get(&target_hwnd) else {
            return;
        };
        if !entry.window.is_visible() || !is_valid_window(target_hwnd) {
            return;
        }
        let backdrop_raw = entry.window.raw();
        let target_raw = hwnd_from_id(target_hwnd);
        if align_topmost_band_with_target(backdrop_raw, target_raw).is_ok() {
            let _ = unsafe {
                SetWindowPos(
                    backdrop_raw,
                    target_raw,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                )
            };
        }
        if let Some(ref rim) = entry.liquid_rim {
            if rim.is_visible() {
                let rim_raw = rim.hwnd();
                let target_is_topmost =
                    ((unsafe { GetWindowLongPtrW(target_raw, GWL_EXSTYLE) } as u32)
                        & WS_EX_TOPMOST.0)
                        != 0;
                if align_topmost_band_with_target(rim_raw, target_raw).is_ok() {
                    place_rim_above_target(rim_raw, target_raw, target_is_topmost);
                }
            }
        }
    }

    /// Clears any transient live overrides and refreshes all active Acrylic backdrops
    /// after `AppConfig` updates.
    pub fn on_config_updated(
        &mut self,
        d2d: &mut D2dContext,
        config: &AppConfig,
        registry: &mut WindowStateRegistry,
    ) -> Win32Result<()> {
        self.acrylic_opacity_override = None;
        self.acrylic_blur_radius_override = None;
        let targets: Vec<HwndId> = self.entries.keys().copied().collect();
        for target_hwnd in targets {
            if !is_valid_window(target_hwnd) || !registry.is_acrylic_mode(target_hwnd) {
                self.entries.remove(&target_hwnd);
                continue;
            }
            if let Err(err) = self.sync_entry_surface(Some(d2d), target_hwnd, config, registry) {
                warn!(
                    module = MODULE_NAME,
                    action = "acrylic_on_config_updated",
                    target_hwnd = target_hwnd.as_i64(),
                    error = %err,
                    "Failed to refresh Acrylic backdrop on config update"
                );
            }
        }
        Ok(())
    }

    /// Sets a live Acrylic host opacity override (`35..=95%`) during toolbar slider dragging and
    /// immediately updates active Acrylic target windows through [`WindowStateRegistry`].
    pub fn set_opacity_override(
        &mut self,
        opacity_percent: Option<u8>,
        registry: &mut WindowStateRegistry,
    ) -> Win32Result<()> {
        let clamped = opacity_percent
            .map(|p| p.clamp(ACRYLIC_OPACITY_MIN_PERCENT, ACRYLIC_OPACITY_MAX_PERCENT));
        self.acrylic_opacity_override = clamped;

        if let Some(pct) = clamped {
            let targets: Vec<HwndId> = self.entries.keys().copied().collect();
            for target_hwnd in targets {
                if is_valid_window(target_hwnd) {
                    let _ = registry.update_acrylic_opacity_if_applied(target_hwnd, pct);
                }
            }
        }
        Ok(())
    }

    /// Returns the active live Acrylic opacity override, if set.
    #[must_use]
    pub fn opacity_override(&self) -> Option<u8> {
        self.acrylic_opacity_override
    }

    /// Sets a live Acrylic behind-window blur radius override (`0..=48 px`) during toolbar slider
    /// dragging and immediately refreshes all active Acrylic backdrops.
    pub fn set_blur_radius_override(
        &mut self,
        blur_radius_px: Option<u8>,
        config: &AppConfig,
        registry: &WindowStateRegistry,
    ) -> Win32Result<()> {
        let clamped = blur_radius_px
            .map(|r| r.clamp(ACRYLIC_BLUR_RADIUS_MIN_PX, ACRYLIC_BLUR_RADIUS_MAX_PX));
        self.acrylic_blur_radius_override = clamped;

        if clamped.is_some() {
            let targets: Vec<HwndId> = self.entries.keys().copied().collect();
            for target_hwnd in targets {
                if is_valid_window(target_hwnd) {
                    let _ = self.sync_entry_surface(None, target_hwnd, config, registry);
                }
            }
        }
        Ok(())
    }

    /// Returns the active live Acrylic blur radius override, if set.
    #[must_use]
    pub fn blur_radius_override(&self) -> Option<u8> {
        self.acrylic_blur_radius_override
    }

    /// Returns `true` when `target_hwnd` currently has an active Acrylic backdrop entry.
    #[must_use]
    pub fn is_active(&self, target_hwnd: HwndId) -> bool {
        self.entries.contains_key(&target_hwnd)
    }

    /// Returns the number of active Acrylic backdrop windows.
    #[must_use]
    pub fn active_count(&self) -> usize {
        self.entries.len()
    }

    /// Returns all target `HWND`s currently backed by an active Acrylic backdrop.
    #[must_use]
    pub fn active_target_hwnds(&self) -> Vec<HwndId> {
        self.entries.keys().copied().collect()
    }

    /// Returns the owned `LumaPane.AcrylicBackdrop` [`HwndId`] for `target_hwnd`, if created.
    #[must_use]
    pub fn backdrop_hwnd_for(&self, target_hwnd: HwndId) -> Option<HwndId> {
        self.entries
            .get(&target_hwnd)
            .map(|entry| entry.window.hwnd_id())
    }

    /// Returns the owned `LumaPane.AcrylicLiquidRim` [`HwndId`] for `target_hwnd` when
    /// `AcrylicTone::LiquidGlass` is active, or `None` for other tones.
    #[must_use]
    pub fn liquid_rim_hwnd_for(&self, target_hwnd: HwndId) -> Option<HwndId> {
        self.entries
            .get(&target_hwnd)
            .and_then(|entry| entry.liquid_rim.as_ref().map(LayeredSurfaceWindow::hwnd_id))
    }

    /// Returns the cumulative number of Direct2D redraws performed for the `LiquidGlass` specular
    /// bevel rim on `target_hwnd`.
    #[must_use]
    pub fn liquid_rim_redraw_count_for(&self, target_hwnd: HwndId) -> Option<u64> {
        self.entries
            .get(&target_hwnd)
            .map(|entry| entry.liquid_rim_redraw_count)
    }

    /// Returns the cumulative number of backdrop style/radius/size refreshes performed for `target_hwnd`.
    #[must_use]
    pub fn redraw_count_for(&self, target_hwnd: HwndId) -> Option<u64> {
        self.entries
            .get(&target_hwnd)
            .map(|entry| entry.redraw_count)
    }

    /// Returns whether `Windows.UI.Composition` `HostBackdropBrush` and its `GaussianBlur` +
    /// `Saturation` effect brush succeeded for `target_hwnd`.
    #[must_use]
    pub fn is_composition_acrylic_active_for(&self, target_hwnd: HwndId) -> Option<bool> {
        self.entries
            .get(&target_hwnd)
            .map(|entry| entry.window.is_composition_backed() && entry.composition_visual_ok)
    }

    /// Returns whether the fallback `SetWindowCompositionAttribute` path succeeded for `target_hwnd`.
    #[must_use]
    pub fn is_swca_acrylic_active_for(&self, target_hwnd: HwndId) -> Option<bool> {
        self.entries
            .get(&target_hwnd)
            .map(|entry| entry.swca_applied)
    }

    /// Removes any Acrylic backdrop for `target_hwnd` and restores host state if still valid.
    pub fn remove_window(&mut self, target_hwnd: HwndId, registry: &mut WindowStateRegistry) {
        let removed = self.entries.remove(&target_hwnd);
        if is_valid_window(target_hwnd) && registry.is_acrylic_mode(target_hwnd) {
            let _ = registry.set_acrylic_mode(target_hwnd, false, ACRYLIC_OPACITY_MAX_PERCENT);
        }
        if let Some(entry) = removed {
            debug!(
                module = MODULE_NAME,
                action = "remove_acrylic_backdrop",
                target_hwnd = target_hwnd.as_i64(),
                backdrop_hwnd = entry.window.hwnd_id().as_i64(),
                "Removed and destroyed Acrylic backdrop window"
            );
        }
    }

    /// Destroys all active Acrylic backdrop windows and restores live target host opacity.
    pub fn shutdown_all(&mut self, registry: &mut WindowStateRegistry) {
        let targets: Vec<HwndId> = self.entries.keys().copied().collect();
        for target_hwnd in targets {
            self.remove_window(target_hwnd, registry);
        }
        self.acrylic_opacity_override = None;
        self.acrylic_blur_radius_override = None;
    }

    fn effective_opacity_percent(&self, config: &AppConfig) -> u8 {
        self.acrylic_opacity_override
            .unwrap_or(config.filters.acrylic_opacity_percent)
            .clamp(ACRYLIC_OPACITY_MIN_PERCENT, ACRYLIC_OPACITY_MAX_PERCENT)
    }

    fn effective_blur_radius_px(&self, config: &AppConfig) -> u8 {
        self.acrylic_blur_radius_override
            .unwrap_or(config.filters.acrylic_blur_radius)
            .clamp(ACRYLIC_BLUR_RADIUS_MIN_PX, ACRYLIC_BLUR_RADIUS_MAX_PX)
    }

    fn sync_entry_surface(
        &mut self,
        d2d: Option<&mut D2dContext>,
        target_hwnd: HwndId,
        config: &AppConfig,
        registry: &WindowStateRegistry,
    ) -> Win32Result<()> {
        let pip_hidden = registry
            .entry(target_hwnd)
            .is_some_and(|e| e.pip_hidden_active);
        if pip_hidden
            || !is_window_visible(target_hwnd)
            || is_window_minimized(target_hwnd)
            || is_window_cloaked(target_hwnd)
        {
            if let Some(entry) = self.entries.get_mut(&target_hwnd) {
                let _ = entry.window.hide();
                if let Some(ref mut rim) = entry.liquid_rim {
                    let _ = rim.hide();
                }
            }
            return Ok(());
        }

        let bounds = match get_extended_frame_bounds(target_hwnd) {
            Ok(rect) => rect,
            Err(Win32Error::InvalidWindow(_)) => {
                self.entries.remove(&target_hwnd);
                return Ok(());
            }
            Err(err) => return Err(err),
        };
        if bounds.width() <= 0 || bounds.height() <= 0 {
            if let Some(entry) = self.entries.get_mut(&target_hwnd) {
                let _ = entry.window.hide();
                if let Some(ref mut rim) = entry.liquid_rim {
                    let _ = rim.hide();
                }
            }
            return Ok(());
        }

        let size = PixelSize {
            width: bounds.width() as u32,
            height: bounds.height() as u32,
        }
        .validate()?;

        let corner_kind = query_window_corner_kind(target_hwnd, true);
        let dpi = get_dpi_for_hwnd(target_hwnd);
        let tone = config.filters.acrylic_tone;
        let blur_radius_px = self.effective_blur_radius_px(config);
        let target_raw = hwnd_from_id(target_hwnd);
        let target_is_topmost =
            ((unsafe { GetWindowLongPtrW(target_raw, GWL_EXSTYLE) } as u32) & WS_EX_TOPMOST.0) != 0;

        let needs_create = match self.entries.get(&target_hwnd) {
            Some(existing) => !is_valid_window(existing.window.hwnd_id()),
            None => true,
        };
        if needs_create {
            let _ = self.entries.remove(&target_hwnd);
            let window = AcrylicNativeWindow::create(target_is_topmost, size)?;
            debug!(
                module = MODULE_NAME,
                action = "create_acrylic_backdrop",
                target_hwnd = target_hwnd.as_i64(),
                backdrop_hwnd = window.hwnd_id().as_i64(),
                composition_backed = window.is_composition_backed(),
                "Created LumaPane.AcrylicBackdrop surface"
            );
            self.entries.insert(
                target_hwnd,
                AcrylicEntry {
                    window,
                    liquid_rim: None,
                    liquid_rim_cache: None,
                    liquid_rim_redraw_count: 0,
                    applied_size: None,
                    applied_tone: None,
                    applied_blur_radius: None,
                    applied_corner_kind: None,
                    composition_visual_ok: false,
                    swca_applied: false,
                    redraw_count: 0,
                },
            );
        }

        if let Some(entry) = self.entries.get_mut(&target_hwnd) {
            let backdrop_raw = entry.window.raw();
            let mut updated_visual = false;

            if entry.applied_corner_kind != Some(corner_kind) {
                apply_dwm_corner_preference(backdrop_raw, corner_kind);
                entry.applied_corner_kind = Some(corner_kind);
                updated_visual = true;
            }

            if entry.applied_size != Some(size) {
                if let Some(ref comp) = entry.window.composition {
                    if let Err(err) = comp.set_size(size) {
                        warn!(
                            module = MODULE_NAME,
                            action = "acrylic_composition_resize_failed",
                            target_hwnd = target_hwnd.as_i64(),
                            error = %err,
                            "Failed to resize Composition acrylic visual"
                        );
                    }
                }
                entry.applied_size = Some(size);
                updated_visual = true;
            }

            if entry.applied_tone != Some(tone)
                || entry.applied_blur_radius != Some(blur_radius_px)
            {
                if let Some(ref comp) = entry.window.composition {
                    match comp.apply_visual(tone, blur_radius_px) {
                        Ok(()) => {
                            entry.composition_visual_ok = true;
                        }
                        Err(err) => {
                            entry.composition_visual_ok = false;
                            warn!(
                                module = MODULE_NAME,
                                action = "acrylic_composition_visual_failed",
                                target_hwnd = target_hwnd.as_i64(),
                                error = %err,
                                "Failed to update Composition HostBackdropBrush blur/tint"
                            );
                        }
                    }
                } else {
                    entry.swca_applied =
                        apply_swca_acrylic_fallback(backdrop_raw, tone, blur_radius_px);
                }
                entry.applied_tone = Some(tone);
                entry.applied_blur_radius = Some(blur_radius_px);
                updated_visual = true;
            }

            align_topmost_band_with_target(backdrop_raw, target_raw)?;
            entry.window.show_behind_target(target_raw, bounds)?;

            // Synchronize the optional Direct2D Liquid Glass specular Fresnel bevel + sheen layer
            // positioned immediately above the target window (click-through, zero focus theft).
            if tone == AcrylicTone::LiquidGlass {
                let rim_needs_create = match entry.liquid_rim.as_ref() {
                    Some(existing) => !is_valid_window(existing.hwnd_id()),
                    None => true,
                };
                if rim_needs_create {
                    entry.liquid_rim = None;
                    entry.liquid_rim_cache = None;
                    let rim_opts = LayeredWindowOptions {
                        topmost: target_is_topmost,
                        ..LIQUID_RIM_WINDOW_OPTIONS
                    };
                    match LayeredSurfaceWindow::create(rim_opts) {
                        Ok(rim) => {
                            debug!(
                                module = MODULE_NAME,
                                action = "create_acrylic_liquid_rim",
                                target_hwnd = target_hwnd.as_i64(),
                                rim_hwnd = rim.hwnd_id().as_i64(),
                                "Created LumaPane.AcrylicLiquidRim specular bevel overlay"
                            );
                            entry.liquid_rim = Some(rim);
                        }
                        Err(err) => {
                            warn!(
                                module = MODULE_NAME,
                                action = "create_acrylic_liquid_rim_failed",
                                target_hwnd = target_hwnd.as_i64(),
                                error = %err,
                                "Failed to create LiquidGlass specular rim overlay; continuing with backdrop only"
                            );
                        }
                    }
                }

                if let Some(ref mut rim) = entry.liquid_rim {
                    let rim_raw = rim.hwnd();
                    let _ = align_topmost_band_with_target(rim_raw, target_raw);

                    let rim_key = LiquidRimCacheKey {
                        size,
                        corner_kind,
                        dpi,
                    };
                    if entry.liquid_rim_cache != Some(rim_key) {
                        if let Some(d2d_ctx) = d2d {
                            if let Err(err) = rim.render_and_commit(
                                d2d_ctx,
                                bounds.left,
                                bounds.top,
                                size,
                                255,
                                None,
                                true,
                                |rt, _, sz| render_liquid_glass_rim(rt, sz, corner_kind, dpi),
                            ) {
                                warn!(
                                    module = MODULE_NAME,
                                    action = "render_acrylic_liquid_rim_failed",
                                    target_hwnd = target_hwnd.as_i64(),
                                    error = %err,
                                    "Failed to render LiquidGlass specular rim"
                                );
                            } else {
                                entry.liquid_rim_cache = Some(rim_key);
                                entry.liquid_rim_redraw_count =
                                    entry.liquid_rim_redraw_count.saturating_add(1);
                                place_rim_above_target(rim_raw, target_raw, target_is_topmost);
                            }
                        }
                    } else {
                        let _ = rim.move_without_redraw(bounds.left, bounds.top, None, true);
                        place_rim_above_target(rim_raw, target_raw, target_is_topmost);
                    }
                }
            } else if entry.liquid_rim.is_some() {
                entry.liquid_rim = None;
                entry.liquid_rim_cache = None;
            }

            if updated_visual {
                entry.redraw_count = entry.redraw_count.saturating_add(1);
                trace!(
                    module = MODULE_NAME,
                    action = "sync_acrylic_backdrop",
                    target_hwnd = target_hwnd.as_i64(),
                    backdrop_hwnd = entry.window.hwnd_id().as_i64(),
                    width = size.width,
                    height = size.height,
                    ?tone,
                    blur_radius_px,
                    composition_backed = entry.window.is_composition_backed(),
                    redraw_count = entry.redraw_count,
                    "Updated LumaPane.AcrylicBackdrop composition surface"
                );
            }
        }

        Ok(())
    }
}

fn query_module_hinstance() -> Win32Result<HINSTANCE> {
    let module: HMODULE =
        unsafe { GetModuleHandleW(PCWSTR::null()) }.map_err(|source| Win32Error::WinApi {
            context: "GetModuleHandleW(AcrylicBackdrop)",
            source,
        })?;
    Ok(HINSTANCE(module.0))
}

fn register_acrylic_window_class(hinstance: HINSTANCE, class_wide: &[u16]) -> Win32Result<()> {
    let cursor = unsafe { LoadCursorW(HINSTANCE::default(), IDC_ARROW) }.unwrap_or_default();
    let black_brush = HBRUSH(unsafe { GetStockObject(BLACK_BRUSH) }.0);
    let wc = WNDCLASSW {
        lpfnWndProc: Some(acrylic_backdrop_wnd_proc),
        hInstance: hinstance,
        hCursor: cursor,
        hbrBackground: black_brush,
        lpszClassName: PCWSTR(class_wide.as_ptr()),
        ..Default::default()
    };

    let atom = unsafe { RegisterClassW(&wc) };
    if atom == 0 {
        let err = unsafe { GetLastError() };
        if err != ERROR_CLASS_ALREADY_EXISTS {
            return Err(Win32Error::WinApi {
                context: "RegisterClassW(LumaPane.AcrylicBackdrop)",
                source: WinError::from(err),
            });
        }
    }
    Ok(())
}

unsafe extern "system" fn acrylic_backdrop_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_ACTIVATE | WM_NCACTIVATE => LRESULT(0),
        WM_ERASEBKGND => {
            let hdc = HDC(wparam.0 as *mut c_void);
            if !hdc.is_invalid() && !hdc.0.is_null() {
                let mut rc = RECT::default();
                if unsafe { GetClientRect(hwnd, &mut rc) }.is_ok() {
                    let black_brush = HBRUSH(unsafe { GetStockObject(BLACK_BRUSH) }.0);
                    let _ = unsafe { FillRect(hdc, &rc, black_brush) };
                }
            }
            LRESULT(1)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
            if !hdc.is_invalid() && !hdc.0.is_null() {
                let black_brush = HBRUSH(unsafe { GetStockObject(BLACK_BRUSH) }.0);
                let _ = unsafe { FillRect(hdc, &ps.rcPaint, black_brush) };
            }
            let _ = unsafe { EndPaint(hwnd, &ps) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn align_topmost_band_with_target(backdrop_hwnd: HWND, target_hwnd: HWND) -> Win32Result<()> {
    let target_ex = unsafe { GetWindowLongPtrW(target_hwnd, GWL_EXSTYLE) } as u32;
    let target_topmost = (target_ex & WS_EX_TOPMOST.0) != 0;

    let backdrop_ex = unsafe { GetWindowLongPtrW(backdrop_hwnd, GWL_EXSTYLE) } as u32;
    let backdrop_topmost = (backdrop_ex & WS_EX_TOPMOST.0) != 0;

    if target_topmost != backdrop_topmost {
        let band = if target_topmost {
            HWND_TOPMOST
        } else {
            HWND_NOTOPMOST
        };
        unsafe {
            SetWindowPos(
                backdrop_hwnd,
                band,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            )
        }
        .map_err(|source| Win32Error::WinApi {
            context: "SetWindowPos(AcrylicBackdrop::align_topmost_band)",
            source,
        })?;
    }
    Ok(())
}

/// Vibrancy saturation boost applied after `GaussianBlur` so blurred wallpaper/windows glow cleanly
/// like luminous glass instead of washing into flat gray mud.
#[must_use]
fn acrylic_tone_saturation(tone: AcrylicTone) -> f32 {
    match tone {
        AcrylicTone::FrostedLight => 1.48,
        AcrylicTone::LiquidGlass => 1.72,
        AcrylicTone::AuroraBlue => 1.55,
        AcrylicTone::FrostedDark => 1.24,
        AcrylicTone::WarmAmber => 1.48,
    }
}

/// Luminous, light-transmitting `Windows.UI.Composition` glass tint color overlay for each [`AcrylicTone`].
///
/// Kept intentionally low-alpha because the target window sits on top of this backdrop; heavy
/// opaque tint would block behind-window light and make white applications look muddy.
#[must_use]
fn acrylic_tone_composition_color(tone: AcrylicTone, blur_radius_px: u8) -> UiColor {
    let clear_glass = blur_radius_px == 0;
    match tone {
        AcrylicTone::FrostedLight => UiColor {
            A: if clear_glass { 0x0A } else { 0x14 },
            R: 0xFC,
            G: 0xFE,
            B: 0xFF,
        },
        AcrylicTone::LiquidGlass => UiColor {
            A: if clear_glass { 0x06 } else { 0x0C },
            R: 0xF4,
            G: 0xFA,
            B: 0xFF,
        },
        AcrylicTone::AuroraBlue => UiColor {
            A: if clear_glass { 0x14 } else { 0x26 },
            R: 0xA8,
            G: 0xDC,
            B: 0xFF,
        },
        AcrylicTone::FrostedDark => UiColor {
            A: if clear_glass { 0x26 } else { 0x48 },
            R: 0x14,
            G: 0x1A,
            B: 0x26,
        },
        AcrylicTone::WarmAmber => UiColor {
            A: if clear_glass { 0x14 } else { 0x24 },
            R: 0xFF,
            G: 0xDF,
            B: 0xA8,
        },
    }
}

fn enable_win32_host_backdrop_opt_in(hwnd: HWND) -> bool {
    if hwnd.0.is_null() {
        return false;
    }

    if is_windows_11_or_newer() {
        let enable = BOOL(1);
        if unsafe {
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_HOSTBACKDROPBRUSH,
                ptr::from_ref(&enable).cast::<c_void>(),
                size_of::<BOOL>() as u32,
            )
        }
        .is_ok()
        {
            return true;
        }
    }

    if let Some(set_wca) = resolve_set_window_composition_attribute() {
        let mut policy = AccentPolicy {
            accent_state: ACCENT_ENABLE_HOSTBACKDROP,
            accent_flags: 0,
            gradient_color: 0,
            animation_id: 0,
        };
        let mut data = WindowCompositionAttribData {
            attrib: WCA_ACCENT_POLICY,
            pv_data: ptr::from_mut(&mut policy).cast::<c_void>(),
            cb_data: size_of::<AccentPolicy>(),
        };
        if unsafe { set_wca(hwnd, &mut data) }.as_bool() {
            return true;
        }
    }

    false
}

#[must_use]
const fn abgr(r: u8, g: u8, b: u8, a: u8) -> u32 {
    let clamped_a = if a == 0 { 1 } else { a };
    ((clamped_a as u32) << 24) | ((b as u32) << 16) | ((g as u32) << 8) | (r as u32)
}

#[must_use]
fn acrylic_tone_gradient_abgr(tone: AcrylicTone) -> u32 {
    match tone {
        AcrylicTone::FrostedLight => abgr(0xF8, 0xFB, 0xFF, 0x24),
        AcrylicTone::LiquidGlass => abgr(0xF4, 0xFA, 0xFF, 0x16),
        AcrylicTone::AuroraBlue => abgr(0xC8, 0xE6, 0xFF, 0x30),
        AcrylicTone::FrostedDark => abgr(0x14, 0x1A, 0x26, 0x58),
        AcrylicTone::WarmAmber => abgr(0xFF, 0xE6, 0xBC, 0x30),
    }
}

fn apply_swca_acrylic_fallback(overlay_hwnd: HWND, tone: AcrylicTone, blur_radius_px: u8) -> bool {
    if overlay_hwnd.0.is_null() {
        return false;
    }

    if let Some(set_wca) = resolve_set_window_composition_attribute() {
        let (accent_state, accent_flags) = if blur_radius_px == 0 {
            (ACCENT_DISABLED, 0)
        } else if blur_radius_px <= 16 {
            (ACCENT_ENABLE_BLURBEHIND, 2)
        } else {
            (ACCENT_ENABLE_ACRYLICBLURBEHIND, 0)
        };
        let mut policy = AccentPolicy {
            accent_state,
            accent_flags,
            gradient_color: acrylic_tone_gradient_abgr(tone),
            animation_id: 0,
        };
        let mut data = WindowCompositionAttribData {
            attrib: WCA_ACCENT_POLICY,
            pv_data: ptr::from_mut(&mut policy).cast::<c_void>(),
            cb_data: size_of::<AccentPolicy>(),
        };
        if unsafe { set_wca(overlay_hwnd, &mut data) }.as_bool() {
            return true;
        }
    }

    let mut applied_win11 = false;
    if is_windows_11_or_newer() {
        let backdrop: DWM_SYSTEMBACKDROP_TYPE = DWMSBT_TRANSIENTWINDOW;
        if unsafe {
            DwmSetWindowAttribute(
                overlay_hwnd,
                DWMWA_SYSTEMBACKDROP_TYPE,
                ptr::from_ref(&backdrop).cast::<c_void>(),
                size_of::<DWM_SYSTEMBACKDROP_TYPE>() as u32,
            )
        }
        .is_ok()
        {
            applied_win11 = true;
        }
    }

    if !applied_win11 {
        let blur = DWM_BLURBEHIND {
            dwFlags: DWM_BB_ENABLE,
            fEnable: BOOL(1),
            hRgnBlur: HRGN::default(),
            fTransitionOnMaximized: BOOL(0),
        };
        let _ = unsafe { DwmEnableBlurBehindWindow(overlay_hwnd, &blur) };
    }
    false
}

fn apply_dwm_corner_preference(overlay_hwnd: HWND, corner_kind: WindowCornerKind) {
    if overlay_hwnd.0.is_null() || !is_windows_11_or_newer() {
        return;
    }
    let pref: DWM_WINDOW_CORNER_PREFERENCE = match corner_kind {
        WindowCornerKind::RoundDefault => DWMWCP_ROUND,
        WindowCornerKind::RoundSmall => DWMWCP_ROUNDSMALL,
        WindowCornerKind::Square => DWMWCP_DONOTROUND,
    };
    let _ = unsafe {
        DwmSetWindowAttribute(
            overlay_hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            ptr::from_ref(&pref).cast::<c_void>(),
            size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
        )
    };
}

/// Places `rim_raw` immediately above `target_raw` in the same Z-band, gracefully falling back to
/// the band top (`HWND_TOPMOST` / `HWND_TOP`) if UIPI blocks anchoring behind an elevated window.
fn place_rim_above_target(rim_raw: HWND, target_raw: HWND, target_is_topmost: bool) {
    let (insert_after, z_flag) =
        resolve_above_target_z_insert_after(rim_raw, target_raw, target_is_topmost);
    if z_flag == SWP_NOZORDER {
        return;
    }
    let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
    if unsafe { SetWindowPos(rim_raw, insert_after, 0, 0, 0, 0, flags) }.is_err() {
        let fallback = if target_is_topmost {
            HWND_TOPMOST
        } else {
            HWND_TOP
        };
        let _ = unsafe { SetWindowPos(rim_raw, fallback, 0, 0, 0, 0, flags) };
    }
}

/// Resolves the Win32 `hWndInsertAfter` anchor placing `overlay_hwnd` immediately above
/// `target_raw` within the same topmost/non-topmost Z-band without covering unrelated higher windows.
fn resolve_above_target_z_insert_after(
    overlay_hwnd: HWND,
    target_raw: HWND,
    target_is_topmost: bool,
) -> (HWND, SET_WINDOW_POS_FLAGS) {
    let band_top = if target_is_topmost {
        HWND_TOPMOST
    } else {
        HWND_TOP
    };

    // Fast steady-state check: already immediately above target with no visible window in between.
    let mut check_cursor = target_raw;
    for _ in 0..16 {
        let prev = unsafe { GetWindow(check_cursor, GW_HWNDPREV) }.unwrap_or_default();
        if prev.0.is_null() {
            break;
        }
        if prev == overlay_hwnd {
            return (HWND::default(), SWP_NOZORDER);
        }
        let prev_ex = unsafe { GetWindowLongPtrW(prev, GWL_EXSTYLE) } as u32;
        let prev_is_topmost = (prev_ex & WS_EX_TOPMOST.0) != 0;
        if (!target_is_topmost && prev_is_topmost) || unsafe { IsWindowVisible(prev) }.as_bool() {
            break;
        }
        check_cursor = prev;
    }

    let mut anchor_cursor = target_raw;
    for _ in 0..256 {
        let prev = unsafe { GetWindow(anchor_cursor, GW_HWNDPREV) }.unwrap_or_default();
        if prev.0.is_null() {
            return (band_top, SET_WINDOW_POS_FLAGS(0));
        }
        if prev == overlay_hwnd {
            anchor_cursor = prev;
            continue;
        }
        let prev_ex = unsafe { GetWindowLongPtrW(prev, GWL_EXSTYLE) } as u32;
        let prev_is_topmost = (prev_ex & WS_EX_TOPMOST.0) != 0;
        if target_is_topmost {
            if prev_is_topmost {
                return (prev, SET_WINDOW_POS_FLAGS(0));
            }
        } else if prev_is_topmost {
            return (HWND_TOP, SET_WINDOW_POS_FLAGS(0));
        } else {
            return (prev, SET_WINDOW_POS_FLAGS(0));
        }
        anchor_cursor = prev;
    }

    (band_top, SET_WINDOW_POS_FLAGS(0))
}

#[inline]
const fn d2d_rgba(r: u8, g: u8, b: u8, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: r as f32 / 255.0,
        g: g as f32 / 255.0,
        b: b as f32 / 255.0,
        a,
    }
}

#[inline]
const fn d2d_pt(x: f32, y: f32) -> D2D_POINT_2F {
    D2D_POINT_2F { x, y }
}

fn inset_rounded_rect(w: f32, h: f32, inset: f32, outer_radius: f32) -> D2D1_ROUNDED_RECT {
    let left = inset.min(w * 0.45);
    let top = inset.min(h * 0.45);
    let right = (w - inset).max(left + 1.0);
    let bottom = (h - inset).max(top + 1.0);
    let r = (outer_radius - inset).max(0.0).min((right - left) * 0.45).min((bottom - top) * 0.45);
    D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left,
            top,
            right,
            bottom,
        },
        radiusX: r,
        radiusY: r,
    }
}

/// Renders the 5-layer Direct2D Liquid Glass optical specular rim & top sheen into `rt`:
/// 1. Delicate top-crown wet sheen + bottom bounce reflection (clear center for full readability).
/// 2. Soft inner glass meniscus thickness bevel glow.
/// 3. Subtle cool-cyan / warm-rose chromatic dispersion prism edge accents.
/// 4. Crisp 5-stop diagonal Fresnel specular bevel rim.
/// 5. Curved corner radial specular catchlight blooms hugging the top-left & bottom-right arcs.
fn render_liquid_glass_rim(
    rt: &ID2D1DCRenderTarget,
    size: PixelSize,
    corner_kind: WindowCornerKind,
    dpi: u32,
) -> Win32Result<()> {
    let w = size.width as f32;
    let h = size.height as f32;
    if w < 8.0 || h < 8.0 {
        return Ok(());
    }

    let dpi_scale = (dpi as f32 / 96.0).clamp(1.0, 3.0);
    let outer_radius = match corner_kind {
        WindowCornerKind::RoundDefault => scale_dip_to_px(8.0, dpi) as f32,
        WindowCornerKind::RoundSmall => scale_dip_to_px(4.0, dpi) as f32,
        WindowCornerKind::Square => 0.0,
    }
    .min(w * 0.45)
    .min(h * 0.45);

    // 1. Top crown wet glass sheen & faint bottom-right bounce (center stays 100% transparent).
    let sheen_stops = [
        D2D1_GRADIENT_STOP {
            position: 0.0,
            color: d2d_rgba(255, 255, 255, 0.22),
        },
        D2D1_GRADIENT_STOP {
            position: 0.14,
            color: d2d_rgba(218, 246, 255, 0.07),
        },
        D2D1_GRADIENT_STOP {
            position: 0.30,
            color: d2d_rgba(255, 255, 255, 0.0),
        },
        D2D1_GRADIENT_STOP {
            position: 0.84,
            color: d2d_rgba(255, 255, 255, 0.0),
        },
        D2D1_GRADIENT_STOP {
            position: 1.0,
            color: d2d_rgba(255, 226, 242, 0.11),
        },
    ];
    let sheen_collection = unsafe {
        rt.CreateGradientStopCollection(&sheen_stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
    }
    .map_err(|source| Win32Error::WinApi {
        context: "CreateGradientStopCollection(LiquidSheen)",
        source,
    })?;
    let sheen_props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
        startPoint: d2d_pt(w * 0.18, 0.0),
        endPoint: d2d_pt(w * 0.82, h),
    };
    let sheen_brush = unsafe { rt.CreateLinearGradientBrush(&sheen_props, None, &sheen_collection) }
        .map_err(|source| Win32Error::WinApi {
            context: "CreateLinearGradientBrush(LiquidSheen)",
            source,
        })?;
    let sheen_rr = inset_rounded_rect(w, h, 1.0 * dpi_scale, outer_radius);
    unsafe {
        rt.FillRoundedRectangle(&sheen_rr, &sheen_brush);
    }

    // 2. Inner glass thickness meniscus bevel glow (soft 3D curved rim volume).
    let meniscus_stops = [
        D2D1_GRADIENT_STOP {
            position: 0.0,
            color: d2d_rgba(255, 255, 255, 0.42),
        },
        D2D1_GRADIENT_STOP {
            position: 0.24,
            color: d2d_rgba(168, 236, 255, 0.20),
        },
        D2D1_GRADIENT_STOP {
            position: 0.50,
            color: d2d_rgba(255, 255, 255, 0.04),
        },
        D2D1_GRADIENT_STOP {
            position: 0.76,
            color: d2d_rgba(255, 198, 224, 0.22),
        },
        D2D1_GRADIENT_STOP {
            position: 1.0,
            color: d2d_rgba(255, 255, 255, 0.36),
        },
    ];
    let meniscus_collection = unsafe {
        rt.CreateGradientStopCollection(&meniscus_stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
    }
    .map_err(|source| Win32Error::WinApi {
        context: "CreateGradientStopCollection(LiquidMeniscus)",
        source,
    })?;
    let diag_props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
        startPoint: d2d_pt(0.0, 0.0),
        endPoint: d2d_pt(w, h),
    };
    let meniscus_brush =
        unsafe { rt.CreateLinearGradientBrush(&diag_props, None, &meniscus_collection) }.map_err(
            |source| Win32Error::WinApi {
                context: "CreateLinearGradientBrush(LiquidMeniscus)",
                source,
            },
        )?;
    let meniscus_rr = inset_rounded_rect(w, h, 3.2 * dpi_scale, outer_radius);
    unsafe {
        rt.DrawRoundedRectangle(&meniscus_rr, &meniscus_brush, 4.8 * dpi_scale, None);
    }

    // 3. Subtle chromatic dispersion prism edge accents (cool cyan top-left, warm rose bottom-right).
    let cyan_prism_stops = [
        D2D1_GRADIENT_STOP {
            position: 0.0,
            color: d2d_rgba(96, 228, 255, 0.54),
        },
        D2D1_GRADIENT_STOP {
            position: 0.42,
            color: d2d_rgba(148, 214, 255, 0.16),
        },
        D2D1_GRADIENT_STOP {
            position: 1.0,
            color: d2d_rgba(148, 214, 255, 0.0),
        },
    ];
    let cyan_prism_col = unsafe {
        rt.CreateGradientStopCollection(&cyan_prism_stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
    }
    .map_err(|source| Win32Error::WinApi {
        context: "CreateGradientStopCollection(LiquidCyanPrism)",
        source,
    })?;
    let cyan_prism_props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
        startPoint: d2d_pt(0.0, 0.0),
        endPoint: d2d_pt(w * 0.65, h * 0.65),
    };
    let cyan_prism_brush =
        unsafe { rt.CreateLinearGradientBrush(&cyan_prism_props, None, &cyan_prism_col) }.map_err(
            |source| Win32Error::WinApi {
                context: "CreateLinearGradientBrush(LiquidCyanPrism)",
                source,
            },
        )?;

    let rose_prism_stops = [
        D2D1_GRADIENT_STOP {
            position: 0.0,
            color: d2d_rgba(255, 184, 152, 0.48),
        },
        D2D1_GRADIENT_STOP {
            position: 0.42,
            color: d2d_rgba(246, 158, 222, 0.18),
        },
        D2D1_GRADIENT_STOP {
            position: 1.0,
            color: d2d_rgba(246, 158, 222, 0.0),
        },
    ];
    let rose_prism_col = unsafe {
        rt.CreateGradientStopCollection(&rose_prism_stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
    }
    .map_err(|source| Win32Error::WinApi {
        context: "CreateGradientStopCollection(LiquidRosePrism)",
        source,
    })?;
    let rose_prism_props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
        startPoint: d2d_pt(w, h),
        endPoint: d2d_pt(w * 0.35, h * 0.35),
    };
    let rose_prism_brush =
        unsafe { rt.CreateLinearGradientBrush(&rose_prism_props, None, &rose_prism_col) }.map_err(
            |source| Win32Error::WinApi {
                context: "CreateLinearGradientBrush(LiquidRosePrism)",
                source,
            },
        )?;
    let prism_rr = inset_rounded_rect(w, h, 2.0 * dpi_scale, outer_radius);
    unsafe {
        rt.DrawRoundedRectangle(&prism_rr, &cyan_prism_brush, 1.45 * dpi_scale, None);
        rt.DrawRoundedRectangle(&prism_rr, &rose_prism_brush, 1.45 * dpi_scale, None);
    }

    // 4. Crisp 5-stop diagonal Fresnel outer specular bevel rim.
    let rim_stops = [
        D2D1_GRADIENT_STOP {
            position: 0.0,
            color: d2d_rgba(255, 255, 255, 0.96),
        },
        D2D1_GRADIENT_STOP {
            position: 0.22,
            color: d2d_rgba(220, 246, 255, 0.50),
        },
        D2D1_GRADIENT_STOP {
            position: 0.50,
            color: d2d_rgba(255, 255, 255, 0.18),
        },
        D2D1_GRADIENT_STOP {
            position: 0.78,
            color: d2d_rgba(255, 234, 222, 0.52),
        },
        D2D1_GRADIENT_STOP {
            position: 1.0,
            color: d2d_rgba(255, 255, 255, 0.92),
        },
    ];
    let rim_col = unsafe {
        rt.CreateGradientStopCollection(&rim_stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
    }
    .map_err(|source| Win32Error::WinApi {
        context: "CreateGradientStopCollection(LiquidFresnelRim)",
        source,
    })?;
    let rim_brush = unsafe { rt.CreateLinearGradientBrush(&diag_props, None, &rim_col) }.map_err(
        |source| Win32Error::WinApi {
            context: "CreateLinearGradientBrush(LiquidFresnelRim)",
            source,
        },
    )?;
    let outer_rr = inset_rounded_rect(w, h, 0.85 * dpi_scale, outer_radius);
    unsafe {
        rt.DrawRoundedRectangle(&outer_rr, &rim_brush, 1.65 * dpi_scale, None);
    }

    // 5. Curved corner specular catchlight blooms stroked strictly along the outer rounded bezel.
    let glint_radius = w.min(h).mul_add(0.34, 0.0).clamp(36.0 * dpi_scale, 220.0 * dpi_scale);
    let corner_anchor = outer_radius.max(4.0 * dpi_scale);
    let tl_glint_stops = [
        D2D1_GRADIENT_STOP {
            position: 0.0,
            color: d2d_rgba(255, 255, 255, 0.95),
        },
        D2D1_GRADIENT_STOP {
            position: 0.45,
            color: d2d_rgba(224, 248, 255, 0.32),
        },
        D2D1_GRADIENT_STOP {
            position: 1.0,
            color: d2d_rgba(255, 255, 255, 0.0),
        },
    ];
    let tl_glint_col = unsafe {
        rt.CreateGradientStopCollection(&tl_glint_stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
    }
    .map_err(|source| Win32Error::WinApi {
        context: "CreateGradientStopCollection(LiquidTlGlint)",
        source,
    })?;
    let tl_glint_props = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
        center: d2d_pt(corner_anchor, corner_anchor),
        gradientOriginOffset: d2d_pt(0.0, 0.0),
        radiusX: glint_radius,
        radiusY: glint_radius,
    };
    let tl_glint_brush =
        unsafe { rt.CreateRadialGradientBrush(&tl_glint_props, None, &tl_glint_col) }.map_err(
            |source| Win32Error::WinApi {
                context: "CreateRadialGradientBrush(LiquidTlGlint)",
                source,
            },
        )?;

    let br_glint_stops = [
        D2D1_GRADIENT_STOP {
            position: 0.0,
            color: d2d_rgba(255, 246, 238, 0.88),
        },
        D2D1_GRADIENT_STOP {
            position: 0.45,
            color: d2d_rgba(255, 218, 234, 0.28),
        },
        D2D1_GRADIENT_STOP {
            position: 1.0,
            color: d2d_rgba(255, 246, 238, 0.0),
        },
    ];
    let br_glint_col = unsafe {
        rt.CreateGradientStopCollection(&br_glint_stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
    }
    .map_err(|source| Win32Error::WinApi {
        context: "CreateGradientStopCollection(LiquidBrGlint)",
        source,
    })?;
    let br_glint_props = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
        center: d2d_pt(w - corner_anchor, h - corner_anchor),
        gradientOriginOffset: d2d_pt(0.0, 0.0),
        radiusX: glint_radius * 0.88,
        radiusY: glint_radius * 0.88,
    };
    let br_glint_brush =
        unsafe { rt.CreateRadialGradientBrush(&br_glint_props, None, &br_glint_col) }.map_err(
            |source| Win32Error::WinApi {
                context: "CreateRadialGradientBrush(LiquidBrGlint)",
                source,
            },
        )?;

    unsafe {
        rt.DrawRoundedRectangle(&outer_rr, &tl_glint_brush, 1.9 * dpi_scale, None);
        rt.DrawRoundedRectangle(&outer_rr, &br_glint_brush, 1.8 * dpi_scale, None);
    }

    Ok(())
}
