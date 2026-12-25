//! Direct3D 11 context, Windows Graphics Capture zero-copy GPU frame pool bridge, and
//! DirectComposition click-through filter overlay surface.
//!
//! Architecture invariants:
//! - Hardware `D3D_DRIVER_TYPE_HARDWARE` initialization with automatic clean fallback to
//!   `D3D_DRIVER_TYPE_WARP` (plus deterministic [`D3d11Context::new_warp_for_test`]);
//! - Single-window `IGraphicsCaptureItemInterop::CreateForWindow` + `CreateFreeThreaded`
//!   2-slot frame pool draining to the newest queued frame and copying VRAM-to-VRAM into a
//!   GPU-resident [`GpuTextureSurface`] cache (zero CPU memory roundtrip on the frame path);
//! - Independent `"LumaPane.FilterOverlay"` DirectComposition window carrying
//!   `WS_EX_NOREDIRECTIONBITMAP | WS_EX_TRANSPARENT | WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE`
//!   and `WDA_EXCLUDEFROMCAPTURE` so WGC never self-captures the overlay and clicks/focus pass
//!   straight through to the underlying target window.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::ptr;
use std::slice;
use std::sync::OnceLock;

use lumapane_core::{CoreError, GpuAdapterInfo, HwndId, RectI32};
use lumapane_win32::{
    hwnd_from_id, id_from_hwnd, is_valid_window, is_window_visible, Win32Error, Win32Result,
};
use tracing::{debug, trace, warn};
use windows::core::{factory, Error as WinError, Interface, PCWSTR};
use windows::Graphics::Capture::{
    Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::{
    GetLastError, BOOL, ERROR_CLASS_ALREADY_EXISTS, E_FAIL, E_POINTER, E_UNEXPECTED, HINSTANCE,
    HMODULE, HWND, LPARAM, LRESULT, WPARAM,
};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE, D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL,
    D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11BlendState, ID3D11Device, ID3D11DeviceContext, ID3D11RenderTargetView,
    ID3D11SamplerState, ID3D11ShaderResourceView, ID3D11Texture2D, D3D11_BIND_RENDER_TARGET,
    D3D11_BIND_SHADER_RESOURCE, D3D11_BLEND_DESC, D3D11_BLEND_INV_SRC_ALPHA, D3D11_BLEND_ONE,
    D3D11_BLEND_OP_ADD, D3D11_BLEND_ZERO, D3D11_BOX, D3D11_COLOR_WRITE_ENABLE_ALL,
    D3D11_COMPARISON_NEVER, D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_FILTER,
    D3D11_FILTER_MIN_MAG_MIP_LINEAR, D3D11_FILTER_MIN_MAG_MIP_POINT, D3D11_MAPPED_SUBRESOURCE,
    D3D11_MAP_READ, D3D11_RENDER_TARGET_BLEND_DESC, D3D11_SAMPLER_DESC, D3D11_SDK_VERSION,
    D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE2D_DESC, D3D11_TEXTURE_ADDRESS_CLAMP, D3D11_USAGE_DEFAULT,
    D3D11_USAGE_STAGING, D3D11_VIEWPORT,
};
use windows::Win32::Graphics::DirectComposition::{
    DCompositionCreateDevice, IDCompositionDevice, IDCompositionTarget, IDCompositionVisual,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_B8G8R8A8_UNORM_SRGB,
    DXGI_FORMAT_B8G8R8X8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIAdapter, IDXGIDevice, IDXGIFactory1, IDXGIFactory2, IDXGIOutput,
    IDXGISwapChain1, DXGI_PRESENT, DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1,
    DXGI_SWAP_CHAIN_FLAG, DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, DXGI_USAGE_RENDER_TARGET_OUTPUT,
};
use windows::Win32::System::Com::CoIncrementMTAUsage;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindow, GetWindowLongPtrW, IsWindowVisible,
    LoadCursorW, RegisterClassW, SetWindowDisplayAffinity, SetWindowPos, GWL_EXSTYLE, GW_HWNDPREV,
    HTTRANSPARENT, HWND_NOTOPMOST, HWND_TOP, HWND_TOPMOST, IDC_ARROW, MA_NOACTIVATE,
    SWP_HIDEWINDOW, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW,
    WDA_EXCLUDEFROMCAPTURE, WDA_NONE, WM_ACTIVATE, WM_ERASEBKGND, WM_MOUSEACTIVATE,
    WM_NCACTIVATE,
    WM_NCHITTEST, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

use crate::d2d::{PixelSize, MAX_DIB_DIMENSION_PX};

const MODULE_NAME: &str = "overlay::d3d_pipeline";

/// Win32 window class name registered by [`FilterOverlaySurface`].
///
/// Prefixed with `"LumaPane."` so [`lumapane_win32::is_eligible_target_window`] always excludes it.
pub const FILTER_OVERLAY_CLASS_NAME: &str = "LumaPane.FilterOverlay";

/// Fallback adapter label used when `DXGI_ADAPTER_DESC::Description` is empty.
pub const DEFAULT_ADAPTER_FALLBACK_NAME: &str = "Direct3D 11 Adapter";

const BYTES_PER_BGRA_PIXEL: usize = 4;
const WGC_FRAME_POOL_BUFFERS: i32 = 2;
const WGC_MAX_DRAIN_PER_POLL: usize = 8;
const SWAPCHAIN_BUFFER_COUNT: u32 = 2;

/// Decodes a NUL-terminated UTF-16 `DXGI_ADAPTER_DESC::Description` slice into a trimmed string,
/// falling back to [`DEFAULT_ADAPTER_FALLBACK_NAME`] when empty or whitespace-only.
#[must_use]
pub fn decode_adapter_description(raw_utf16: &[u16]) -> String {
    let nul_pos = raw_utf16
        .iter()
        .position(|&code_unit| code_unit == 0)
        .unwrap_or(raw_utf16.len());
    let decoded = String::from_utf16_lossy(&raw_utf16[..nul_pos]);
    let trimmed = decoded.trim();
    if trimmed.is_empty() {
        DEFAULT_ADAPTER_FALLBACK_NAME.to_string()
    } else {
        trimmed.to_string()
    }
}

/// Pins the process-wide implicit COM Multi-Threaded Apartment so `CoUninitialize()` on transient
/// worker/kernel threads never unloads WinRT `Windows.Graphics.Capture` DLLs behind `windows-rs`'s
/// static `FactoryCache`, and threads without explicit `CoInitializeEx` can safely query WinRT.
fn ensure_winrt_mta_pinned() {
    static MTA_PINNED: OnceLock<bool> = OnceLock::new();
    let _ = MTA_PINNED.get_or_init(|| unsafe { CoIncrementMTAUsage().is_ok() });
}

/// Safely probes whether Windows Graphics Capture is supported on the current Windows session.
#[must_use]
pub fn query_wgc_is_supported() -> bool {
    ensure_winrt_mta_pinned();
    match catch_unwind(GraphicsCaptureSession::IsSupported) {
        Ok(Ok(supported)) => supported,
        Ok(Err(_)) | Err(_) => false,
    }
}

/// Shared Direct3D 11 device, immediate context, DXGI/WinRT interop handles, reusable pipeline
/// state objects, and [`GpuAdapterInfo`] diagnostics.
#[derive(Debug)]
pub struct D3d11Context {
    device: ID3D11Device,
    device_context: ID3D11DeviceContext,
    dxgi_device: IDXGIDevice,
    dxgi_adapter: IDXGIAdapter,
    dxgi_factory2: IDXGIFactory2,
    winrt_device: IDirect3DDevice,
    linear_clamp_sampler: ID3D11SamplerState,
    point_clamp_sampler: ID3D11SamplerState,
    premultiplied_alpha_blend_state: ID3D11BlendState,
    opaque_blend_state: ID3D11BlendState,
    feature_level: D3D_FEATURE_LEVEL,
    is_warp_fallback: bool,
    adapter_info: GpuAdapterInfo,
}

/// Queries primary DXGI adapter metadata and WGC capability without creating an `ID3D11Device`
/// or loading the GPU user-mode D3D11 driver / HLSL compiler into the resident process working set.
#[must_use]
pub fn probe_primary_gpu_adapter_info() -> Option<GpuAdapterInfo> {
    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }.ok()?;
    let adapter = unsafe { factory.EnumAdapters1(0) }.ok()?;
    let desc = unsafe { adapter.GetDesc1() }.ok()?;
    Some(GpuAdapterInfo {
        name: decode_adapter_description(&desc.Description),
        vendor_id: desc.VendorId,
        device_id: desc.DeviceId,
        dedicated_video_memory_mb: (desc.DedicatedVideoMemory as u64) / (1024 * 1024),
        wgc_supported: query_wgc_is_supported(),
        d3d11_supported: true,
    })
}

impl D3d11Context {
    /// Initializes a Direct3D 11 device with `D3D11_CREATE_DEVICE_BGRA_SUPPORT`, attempting
    /// hardware acceleration (`D3D_DRIVER_TYPE_HARDWARE`) first and falling back cleanly to
    /// `D3D_DRIVER_TYPE_WARP` when hardware initialization is unavailable.
    pub fn new() -> Win32Result<Self> {
        ensure_winrt_mta_pinned();
        match create_d3d11_device_for_driver(D3D_DRIVER_TYPE_HARDWARE) {
            Ok((device, device_context, feature_level)) => {
                Self::from_raw_device(device, device_context, feature_level, false)
            }
            Err(hw_err) => {
                warn!(
                    module = MODULE_NAME,
                    action = "d3d11_hardware_fallback_to_warp",
                    hresult = format!("0x{:08X}", hw_err.code().0 as u32),
                    "Hardware D3D11 device unavailable; falling back to WARP software rasterizer"
                );
                let (device, device_context, feature_level) =
                    create_d3d11_device_for_driver(D3D_DRIVER_TYPE_WARP).map_err(|source| {
                        Win32Error::WinApi {
                            context: "D3D11CreateDevice(WARP)",
                            source,
                        }
                    })?;
                Self::from_raw_device(device, device_context, feature_level, true)
            }
        }
    }

    /// Initializes a deterministic software `D3D_DRIVER_TYPE_WARP` Direct3D 11 context for tests.
    pub fn new_warp_for_test() -> Win32Result<Self> {
        let (device, device_context, feature_level) =
            create_d3d11_device_for_driver(D3D_DRIVER_TYPE_WARP).map_err(|source| {
                Win32Error::WinApi {
                    context: "D3D11CreateDevice(WARP_FOR_TEST)",
                    source,
                }
            })?;
        Self::from_raw_device(device, device_context, feature_level, true)
    }

    fn from_raw_device(
        device: ID3D11Device,
        device_context: ID3D11DeviceContext,
        feature_level: D3D_FEATURE_LEVEL,
        is_warp_fallback: bool,
    ) -> Win32Result<Self> {
        let dxgi_device: IDXGIDevice = device.cast().map_err(|source| Win32Error::WinApi {
            context: "ID3D11Device::cast<IDXGIDevice>",
            source,
        })?;
        let dxgi_adapter: IDXGIAdapter =
            unsafe { dxgi_device.GetAdapter() }.map_err(|source| Win32Error::WinApi {
                context: "IDXGIDevice::GetAdapter",
                source,
            })?;
        let desc = unsafe { dxgi_adapter.GetDesc() }.map_err(|source| Win32Error::WinApi {
            context: "IDXGIAdapter::GetDesc",
            source,
        })?;
        ensure_winrt_mta_pinned();
        let dxgi_factory2: IDXGIFactory2 =
            unsafe { dxgi_adapter.GetParent() }.map_err(|source| Win32Error::WinApi {
                context: "IDXGIAdapter::GetParent<IDXGIFactory2>",
                source,
            })?;
        let winrt_inspectable = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi_device) }
            .map_err(|source| Win32Error::WinApi {
                context: "CreateDirect3D11DeviceFromDXGIDevice",
                source,
            })?;
        let winrt_device: IDirect3DDevice =
            winrt_inspectable
                .cast()
                .map_err(|source| Win32Error::WinApi {
                    context: "IInspectable::cast<IDirect3DDevice>",
                    source,
                })?;

        let linear_clamp_sampler = create_clamp_sampler(&device, D3D11_FILTER_MIN_MAG_MIP_LINEAR)?;
        let point_clamp_sampler = create_clamp_sampler(&device, D3D11_FILTER_MIN_MAG_MIP_POINT)?;
        let premultiplied_alpha_blend_state = create_blend_state(&device, true)?;
        let opaque_blend_state = create_blend_state(&device, false)?;
        let adapter_info = GpuAdapterInfo {
            name: decode_adapter_description(&desc.Description),
            vendor_id: desc.VendorId,
            device_id: desc.DeviceId,
            dedicated_video_memory_mb: (desc.DedicatedVideoMemory as u64) / (1024 * 1024),
            wgc_supported: query_wgc_is_supported(),
            d3d11_supported: true,
        };

        debug!(
            module = MODULE_NAME,
            action = "init_d3d11_context",
            adapter_name = %adapter_info.name,
            vendor_id = adapter_info.vendor_id,
            device_id = adapter_info.device_id,
            vram_mb = adapter_info.dedicated_video_memory_mb,
            wgc_supported = adapter_info.wgc_supported,
            is_warp_fallback,
            feature_level = feature_level.0,
            "Initialized Direct3D 11 device context"
        );

        Ok(Self {
            device,
            device_context,
            dxgi_device,
            dxgi_adapter,
            dxgi_factory2,
            winrt_device,
            linear_clamp_sampler,
            point_clamp_sampler,
            premultiplied_alpha_blend_state,
            opaque_blend_state,
            feature_level,
            is_warp_fallback,
            adapter_info,
        })
    }

    /// Returns the underlying `ID3D11Device`.
    #[must_use]
    pub fn device(&self) -> &ID3D11Device {
        &self.device
    }

    /// Returns the immediate `ID3D11DeviceContext`.
    #[must_use]
    pub fn device_context(&self) -> &ID3D11DeviceContext {
        &self.device_context
    }

    /// Returns the `IDXGIDevice` queried from `ID3D11Device`.
    #[must_use]
    pub fn dxgi_device(&self) -> &IDXGIDevice {
        &self.dxgi_device
    }

    /// Returns the `IDXGIAdapter` owning this D3D11 device.
    #[must_use]
    pub fn dxgi_adapter(&self) -> &IDXGIAdapter {
        &self.dxgi_adapter
    }

    /// Returns the `IDXGIFactory2` used to allocate composition swapchains.
    #[must_use]
    pub fn dxgi_factory2(&self) -> &IDXGIFactory2 {
        &self.dxgi_factory2
    }

    /// Returns the WinRT `IDirect3DDevice` interop wrapper used by WGC frame pools.
    #[must_use]
    pub fn winrt_device(&self) -> &IDirect3DDevice {
        &self.winrt_device
    }

    /// Returns reusable clamp `ID3D11SamplerState` configured with `D3D11_FILTER_MIN_MAG_MIP_LINEAR`.
    #[must_use]
    pub fn linear_clamp_sampler(&self) -> &ID3D11SamplerState {
        &self.linear_clamp_sampler
    }

    /// Returns reusable clamp `ID3D11SamplerState` configured with `D3D11_FILTER_MIN_MAG_MIP_POINT`.
    #[must_use]
    pub fn point_clamp_sampler(&self) -> &ID3D11SamplerState {
        &self.point_clamp_sampler
    }

    /// Returns reusable premultiplied-alpha (`ONE` + `INV_SRC_ALPHA`) `ID3D11BlendState`.
    #[must_use]
    pub fn premultiplied_alpha_blend_state(&self) -> &ID3D11BlendState {
        &self.premultiplied_alpha_blend_state
    }

    /// Returns reusable opaque (blending disabled) `ID3D11BlendState`.
    #[must_use]
    pub fn opaque_blend_state(&self) -> &ID3D11BlendState {
        &self.opaque_blend_state
    }

    /// Returns the negotiated Direct3D feature level (`11_1` or `11_0`).
    #[must_use]
    pub fn feature_level(&self) -> D3D_FEATURE_LEVEL {
        self.feature_level
    }

    /// Returns `true` when this context is backed by `D3D_DRIVER_TYPE_WARP`.
    #[must_use]
    pub fn is_warp_fallback(&self) -> bool {
        self.is_warp_fallback
    }

    /// Returns hardware/WARP graphics adapter diagnostics for Settings UI and capability checks.
    #[must_use]
    pub fn adapter_info(&self) -> &GpuAdapterInfo {
        &self.adapter_info
    }

    /// Allocates an uninitialized offscreen `DXGI_FORMAT_B8G8R8A8_UNORM` [`GpuTextureSurface`]
    /// bound for both shader sampling (`SRV`) and render-target output (`RTV`).
    pub fn create_offscreen_surface(&self, size: PixelSize) -> Win32Result<GpuTextureSurface> {
        GpuTextureSurface::new(self, size)
    }

    /// Uploads tightly-packed 32-bpp BGRA bytes (`width * height * 4`) from CPU memory into a new
    /// GPU-resident `DXGI_FORMAT_B8G8R8A8_UNORM` [`GpuTextureSurface`].
    pub fn create_texture_from_bgra_bytes(
        &self,
        size: PixelSize,
        bgra_bytes: &[u8],
    ) -> Win32Result<GpuTextureSurface> {
        GpuTextureSurface::from_bgra_bytes(self, size, bgra_bytes)
    }

    /// Copies a 32-bpp BGRA `ID3D11Texture2D` into a temporary `D3D11_USAGE_STAGING` texture and
    /// reads back tightly-packed BGRA bytes (`width * height * 4`), stripping any GPU `RowPitch` padding.
    ///
    /// Intended strictly for automated shader/capture verification tests and low-frequency `16x16`
    /// average-luminance probes — never called on the 60fps composition frame path.
    pub fn readback_texture_bgra(&self, texture: &ID3D11Texture2D) -> Win32Result<Vec<u8>> {
        let mut src_desc = D3D11_TEXTURE2D_DESC::default();
        unsafe {
            texture.GetDesc(&mut src_desc);
        }

        let size = PixelSize {
            width: src_desc.Width,
            height: src_desc.Height,
        }
        .validate()?;

        if src_desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM
            && src_desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM_SRGB
            && src_desc.Format != DXGI_FORMAT_B8G8R8X8_UNORM
        {
            return Err(CoreError::Validation {
                field: "d3d11.textureFormat",
                message: format!(
                    "不支持回读非 32 位 BGRA 纹理格式（DXGI_FORMAT={}）",
                    src_desc.Format.0
                ),
            }
            .into());
        }

        let staging_desc = D3D11_TEXTURE2D_DESC {
            Width: size.width,
            Height: size.height,
            MipLevels: 1,
            ArraySize: 1,
            Format: src_desc.Format,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            MiscFlags: 0,
        };

        let mut staging_opt: Option<ID3D11Texture2D> = None;
        unsafe {
            self.device
                .CreateTexture2D(&staging_desc, None, Some(&mut staging_opt))
        }
        .map_err(|source| Win32Error::WinApi {
            context: "ID3D11Device::CreateTexture2D(staging)",
            source,
        })?;
        let Some(staging_tex) = staging_opt else {
            return Err(Win32Error::WinApi {
                context: "ID3D11Device::CreateTexture2D(staging_null)",
                source: WinError::from_hresult(E_POINTER),
            });
        };

        unsafe {
            self.device_context
                .CopySubresourceRegion(&staging_tex, 0, 0, 0, 0, texture, 0, None);
        }

        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe {
            self.device_context
                .Map(&staging_tex, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
        }
        .map_err(|source| Win32Error::WinApi {
            context: "ID3D11DeviceContext::Map(staging)",
            source,
        })?;

        let _unmap_guard = MappedSubresourceGuard {
            context: &self.device_context,
            texture: &staging_tex,
            subresource: 0,
        };
        copy_mapped_bgra_rows(&mapped, size)
    }
}

struct MappedSubresourceGuard<'a> {
    context: &'a ID3D11DeviceContext,
    texture: &'a ID3D11Texture2D,
    subresource: u32,
}

impl Drop for MappedSubresourceGuard<'_> {
    fn drop(&mut self) {
        unsafe {
            self.context.Unmap(self.texture, self.subresource);
        }
    }
}

/// Offscreen GPU-resident `DXGI_FORMAT_B8G8R8A8_UNORM` 2D texture paired with its
/// `ID3D11ShaderResourceView` and `ID3D11RenderTargetView`.
#[derive(Debug)]
pub struct GpuTextureSurface {
    texture: ID3D11Texture2D,
    srv: ID3D11ShaderResourceView,
    rtv: ID3D11RenderTargetView,
    size: PixelSize,
}

impl GpuTextureSurface {
    /// Allocates an uninitialized default-usage `DXGI_FORMAT_B8G8R8A8_UNORM` GPU texture surface.
    pub fn new(d3d_ctx: &D3d11Context, size: PixelSize) -> Win32Result<Self> {
        Self::create_internal(d3d_ctx, size, None)
    }

    /// Allocates a default-usage `DXGI_FORMAT_B8G8R8A8_UNORM` GPU texture surface initialized from
    /// tightly-packed 32-bpp BGRA bytes (`width * height * 4`).
    pub fn from_bgra_bytes(
        d3d_ctx: &D3d11Context,
        size: PixelSize,
        bgra_bytes: &[u8],
    ) -> Win32Result<Self> {
        let valid_size = size.validate()?;
        let expected_len = checked_bgra_byte_len(valid_size)?;
        if bgra_bytes.len() != expected_len {
            return Err(CoreError::Validation {
                field: "d3d11.bgraBytes",
                message: format!(
                    "BGRA 纹理上传字节长度不匹配：期望 {} 字节（{}x{}x4），实际收到 {} 字节",
                    expected_len,
                    valid_size.width,
                    valid_size.height,
                    bgra_bytes.len()
                ),
            }
            .into());
        }

        let init_data = D3D11_SUBRESOURCE_DATA {
            pSysMem: bgra_bytes.as_ptr().cast(),
            SysMemPitch: valid_size.width * (BYTES_PER_BGRA_PIXEL as u32),
            SysMemSlicePitch: 0,
        };
        Self::create_internal(d3d_ctx, valid_size, Some(&init_data))
    }

    fn create_internal(
        d3d_ctx: &D3d11Context,
        size: PixelSize,
        initial_data: Option<&D3D11_SUBRESOURCE_DATA>,
    ) -> Win32Result<Self> {
        let valid_size = size.validate()?;
        let tex_desc = D3D11_TEXTURE2D_DESC {
            Width: valid_size.width,
            Height: valid_size.height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };

        let mut tex_opt: Option<ID3D11Texture2D> = None;
        unsafe {
            d3d_ctx.device().CreateTexture2D(
                &tex_desc,
                initial_data.map(ptr::from_ref),
                Some(&mut tex_opt),
            )
        }
        .map_err(|source| Win32Error::WinApi {
            context: "ID3D11Device::CreateTexture2D(GpuTextureSurface)",
            source,
        })?;
        let Some(texture) = tex_opt else {
            return Err(Win32Error::WinApi {
                context: "ID3D11Device::CreateTexture2D(null)",
                source: WinError::from_hresult(E_POINTER),
            });
        };

        let mut srv_opt: Option<ID3D11ShaderResourceView> = None;
        unsafe {
            d3d_ctx
                .device()
                .CreateShaderResourceView(&texture, None, Some(&mut srv_opt))
        }
        .map_err(|source| Win32Error::WinApi {
            context: "ID3D11Device::CreateShaderResourceView(GpuTextureSurface)",
            source,
        })?;
        let Some(srv) = srv_opt else {
            return Err(Win32Error::WinApi {
                context: "ID3D11Device::CreateShaderResourceView(null)",
                source: WinError::from_hresult(E_POINTER),
            });
        };

        let mut rtv_opt: Option<ID3D11RenderTargetView> = None;
        unsafe {
            d3d_ctx
                .device()
                .CreateRenderTargetView(&texture, None, Some(&mut rtv_opt))
        }
        .map_err(|source| Win32Error::WinApi {
            context: "ID3D11Device::CreateRenderTargetView(GpuTextureSurface)",
            source,
        })?;
        let Some(rtv) = rtv_opt else {
            return Err(Win32Error::WinApi {
                context: "ID3D11Device::CreateRenderTargetView(null)",
                source: WinError::from_hresult(E_POINTER),
            });
        };

        Ok(Self {
            texture,
            srv,
            rtv,
            size: valid_size,
        })
    }

    /// Returns the underlying `ID3D11Texture2D`.
    #[must_use]
    pub fn texture(&self) -> &ID3D11Texture2D {
        &self.texture
    }

    /// Returns the `ID3D11ShaderResourceView` for pixel/vertex shader sampling.
    #[must_use]
    pub fn srv(&self) -> &ID3D11ShaderResourceView {
        &self.srv
    }

    /// Returns the `ID3D11RenderTargetView` for offscreen rendering or clearing.
    #[must_use]
    pub fn rtv(&self) -> &ID3D11RenderTargetView {
        &self.rtv
    }

    /// Returns the physical pixel dimensions of this GPU texture surface.
    #[must_use]
    pub fn size(&self) -> PixelSize {
        self.size
    }
}

struct CaptureFrameCloseGuard(Option<Direct3D11CaptureFrame>);

impl CaptureFrameCloseGuard {
    fn new(frame: Direct3D11CaptureFrame) -> Self {
        Self(Some(frame))
    }

    fn frame(&self) -> Option<&Direct3D11CaptureFrame> {
        self.0.as_ref()
    }

    fn close_now(&mut self) {
        if let Some(frame) = self.0.take() {
            let _ = frame.Close();
        }
    }
}

impl Drop for CaptureFrameCloseGuard {
    fn drop(&mut self) {
        self.close_now();
    }
}

/// Zero-copy single-window Windows Graphics Capture (`WGC`) session paired with a GPU-resident
/// texture cache so static unrepainted windows retain an immediately sampleable VRAM `SRV`.
#[derive(Debug)]
pub struct WgcWindowCaptureSession {
    target_hwnd: HwndId,
    _item: GraphicsCaptureItem,
    frame_pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    pool_size: SizeInt32,
    cached_gpu_texture: Option<GpuTextureSurface>,
    captured_frame_count: u64,
    closed: bool,
}

impl WgcWindowCaptureSession {
    /// Starts a free-threaded 2-buffer `B8G8R8A8UIntNormalized` WGC capture session targeting
    /// `target_hwnd` alone (excluding cursor and capture border where supported by the OS).
    pub fn start(d3d_ctx: &D3d11Context, target_hwnd: HwndId) -> Win32Result<Self> {
        ensure_winrt_mta_pinned();
        if !is_valid_window(target_hwnd) {
            return Err(Win32Error::InvalidWindow(target_hwnd));
        }

        let interop =
            factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>().map_err(|source| {
                Win32Error::WinApi {
                    context: "factory<GraphicsCaptureItem, IGraphicsCaptureItemInterop>",
                    source,
                }
            })?;

        let item: GraphicsCaptureItem = unsafe {
            interop.CreateForWindow(hwnd_from_id(target_hwnd))
        }
        .map_err(|source| Win32Error::WinApi {
            context: "IGraphicsCaptureItemInterop::CreateForWindow",
            source,
        })?;

        let raw_size = item.Size().map_err(|source| Win32Error::WinApi {
            context: "GraphicsCaptureItem::Size",
            source,
        })?;
        let pool_size = clamp_capture_size(raw_size);

        let frame_pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            d3d_ctx.winrt_device(),
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            WGC_FRAME_POOL_BUFFERS,
            pool_size,
        )
        .map_err(|source| Win32Error::WinApi {
            context: "Direct3D11CaptureFramePool::CreateFreeThreaded",
            source,
        })?;

        let session = match frame_pool.CreateCaptureSession(&item) {
            Ok(s) => s,
            Err(source) => {
                let _ = frame_pool.Close();
                return Err(Win32Error::WinApi {
                    context: "Direct3D11CaptureFramePool::CreateCaptureSession",
                    source,
                });
            }
        };

        let _ = session.SetIsCursorCaptureEnabled(false);
        let _ = session.SetIsBorderRequired(false);

        if let Err(source) = session.StartCapture() {
            let _ = session.Close();
            let _ = frame_pool.Close();
            return Err(Win32Error::WinApi {
                context: "GraphicsCaptureSession::StartCapture",
                source,
            });
        }

        debug!(
            module = MODULE_NAME,
            action = "start_wgc_window_capture",
            target_hwnd = target_hwnd.as_i64(),
            width = pool_size.Width,
            height = pool_size.Height,
            "Started single-window zero-copy WGC capture session"
        );

        Ok(Self {
            target_hwnd,
            _item: item,
            frame_pool,
            session,
            pool_size,
            cached_gpu_texture: None,
            captured_frame_count: 0,
            closed: false,
        })
    }

    /// Returns the captured target window [`HwndId`].
    #[must_use]
    pub fn target_hwnd(&self) -> HwndId {
        self.target_hwnd
    }

    /// Returns the current frame-pool buffer allocation size in physical pixels.
    #[must_use]
    pub fn pool_size(&self) -> PixelSize {
        PixelSize::new_clamped(self.pool_size.Width as u32, self.pool_size.Height as u32)
    }

    /// Returns the GPU-resident cached [`GpuTextureSurface`], if at least one frame has arrived.
    #[must_use]
    pub fn cached_surface(&self) -> Option<&GpuTextureSurface> {
        self.cached_gpu_texture.as_ref()
    }

    /// Returns the GPU-resident cached `ID3D11ShaderResourceView`, if at least one frame has arrived.
    #[must_use]
    pub fn cached_srv(&self) -> Option<&ID3D11ShaderResourceView> {
        self.cached_gpu_texture.as_ref().map(GpuTextureSurface::srv)
    }

    /// Returns the total number of fresh WGC frames copied into the GPU-resident texture cache.
    #[must_use]
    pub fn captured_frame_count(&self) -> u64 {
        self.captured_frame_count
    }

    /// Drains the 2-slot WGC frame pool to the newest available frame, copies it VRAM-to-VRAM into
    /// the internal [`GpuTextureSurface`] cache (resizing and calling `Recreate` when `ContentSize`
    /// changes), releases the WGC frame slot back to the pool immediately, and returns the cached
    /// `ID3D11ShaderResourceView`.
    ///
    /// When no new frame was emitted since the previous poll (e.g. a static document window),
    /// returns the previously cached VRAM `SRV` in `O(1)` without blocking.
    pub fn poll_latest_gpu_srv(
        &mut self,
        d3d_ctx: &D3d11Context,
    ) -> Win32Result<Option<&ID3D11ShaderResourceView>> {
        self.poll_latest_gpu_surface(d3d_ctx)
            .map(|opt| opt.map(GpuTextureSurface::srv))
    }

    /// Same as [`Self::poll_latest_gpu_srv`], returning the full cached [`GpuTextureSurface`].
    pub fn poll_latest_gpu_surface(
        &mut self,
        d3d_ctx: &D3d11Context,
    ) -> Win32Result<Option<&GpuTextureSurface>> {
        if self.closed {
            return Ok(None);
        }

        let mut newest_guard: Option<CaptureFrameCloseGuard> = None;
        for _ in 0..WGC_MAX_DRAIN_PER_POLL {
            match self.frame_pool.TryGetNextFrame() {
                Ok(next_frame) => {
                    if let Some(mut prev_guard) =
                        newest_guard.replace(CaptureFrameCloseGuard::new(next_frame))
                    {
                        prev_guard.close_now();
                    }
                }
                Err(err) if err.code().is_ok() => {
                    // WinRT TryGetNextFrame returns S_OK with a null frame pointer when no frame is queued.
                    break;
                }
                Err(source) => {
                    if let Some(mut prev_guard) = newest_guard.take() {
                        prev_guard.close_now();
                    }
                    return Err(Win32Error::WinApi {
                        context: "Direct3D11CaptureFramePool::TryGetNextFrame",
                        source,
                    });
                }
            }
        }

        let Some(mut frame_guard) = newest_guard else {
            return Ok(self.cached_gpu_texture.as_ref());
        };

        let (desired_pool_size, copy_size, src_tex) = {
            let Some(frame) = frame_guard.frame() else {
                return Ok(self.cached_gpu_texture.as_ref());
            };

            let raw_content_size = frame.ContentSize().map_err(|source| Win32Error::WinApi {
                context: "Direct3D11CaptureFrame::ContentSize",
                source,
            })?;
            let desired_pool = clamp_capture_size(raw_content_size);

            let winrt_surface = frame.Surface().map_err(|source| Win32Error::WinApi {
                context: "Direct3D11CaptureFrame::Surface",
                source,
            })?;
            let dxgi_access: IDirect3DDxgiInterfaceAccess =
                winrt_surface.cast().map_err(|source| Win32Error::WinApi {
                    context: "IDirect3DSurface::cast<IDirect3DDxgiInterfaceAccess>",
                    source,
                })?;
            let captured_tex: ID3D11Texture2D =
                unsafe { dxgi_access.GetInterface() }.map_err(|source| Win32Error::WinApi {
                    context: "IDirect3DDxgiInterfaceAccess::GetInterface<ID3D11Texture2D>",
                    source,
                })?;

            let mut tex_desc = D3D11_TEXTURE2D_DESC::default();
            unsafe {
                captured_tex.GetDesc(&mut tex_desc);
            }
            let valid_copy_size =
                compute_wgc_copy_dimensions(desired_pool, tex_desc.Width, tex_desc.Height);
            (desired_pool, valid_copy_size, captured_tex)
        };

        if let Some(cache_size) = copy_size {
            let needs_realloc = match &self.cached_gpu_texture {
                Some(existing) => existing.size() != cache_size,
                None => true,
            };
            if needs_realloc {
                self.cached_gpu_texture = Some(GpuTextureSurface::new(d3d_ctx, cache_size)?);
            }

            if let Some(cached) = &self.cached_gpu_texture {
                let src_box = D3D11_BOX {
                    left: 0,
                    top: 0,
                    front: 0,
                    right: cache_size.width,
                    bottom: cache_size.height,
                    back: 1,
                };
                unsafe {
                    d3d_ctx.device_context().CopySubresourceRegion(
                        cached.texture(),
                        0,
                        0,
                        0,
                        0,
                        &src_tex,
                        0,
                        Some(&src_box),
                    );
                }
            }
            self.captured_frame_count = self.captured_frame_count.saturating_add(1);
        }

        // Release captured frame and its underlying pool slot before recreating the frame pool.
        drop(src_tex);
        frame_guard.close_now();

        if desired_pool_size != self.pool_size {
            self.frame_pool
                .Recreate(
                    d3d_ctx.winrt_device(),
                    DirectXPixelFormat::B8G8R8A8UIntNormalized,
                    WGC_FRAME_POOL_BUFFERS,
                    desired_pool_size,
                )
                .map_err(|source| Win32Error::WinApi {
                    context: "Direct3D11CaptureFramePool::Recreate",
                    source,
                })?;
            self.pool_size = desired_pool_size;
            trace!(
                module = MODULE_NAME,
                action = "recreate_wgc_frame_pool",
                target_hwnd = self.target_hwnd.as_i64(),
                width = desired_pool_size.Width,
                height = desired_pool_size.Height,
                "Recreated WGC frame pool after target window ContentSize change"
            );
        }

        Ok(self.cached_gpu_texture.as_ref())
    }

    /// Explicitly closes the WinRT `GraphicsCaptureSession` and `Direct3D11CaptureFramePool`
    /// (`IClosable::Close`) and drops the cached GPU texture. Idempotent.
    pub fn close(&mut self) {
        if !self.closed {
            self.closed = true;
            let _ = self.session.Close();
            let _ = self.frame_pool.Close();
            self.cached_gpu_texture = None;
            debug!(
                module = MODULE_NAME,
                action = "close_wgc_window_capture",
                target_hwnd = self.target_hwnd.as_i64(),
                captured_frames = self.captured_frame_count,
                "Closed WGC window capture session and released frame pool"
            );
        }
    }
}

impl Drop for WgcWindowCaptureSession {
    fn drop(&mut self) {
        self.close();
    }
}

struct OwnedHwndInitGuard(Option<HWND>);

impl OwnedHwndInitGuard {
    fn new(hwnd: HWND) -> Self {
        Self(Some(hwnd))
    }

    fn disarm(&mut self) -> HWND {
        self.0.take().unwrap_or_default()
    }
}

impl Drop for OwnedHwndInitGuard {
    fn drop(&mut self) {
        if let Some(hwnd) = self.0.take() {
            if is_valid_window(id_from_hwnd(hwnd)) {
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
            }
        }
    }
}

/// Click-through, non-activating `"LumaPane.FilterOverlay"` window bound to a premultiplied
/// `DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL` DirectComposition visual tree and protected from WGC
/// self-capture via `WDA_EXCLUDEFROMCAPTURE`.
#[derive(Debug)]
pub struct FilterOverlaySurface {
    backbuffer_rtv: Option<ID3D11RenderTargetView>,
    swap_chain: IDXGISwapChain1,
    dcomp_visual: IDCompositionVisual,
    dcomp_target: IDCompositionTarget,
    dcomp_device: IDCompositionDevice,
    device_context: ID3D11DeviceContext,
    hwnd: HWND,
    pos_px: (i32, i32),
    size_px: PixelSize,
    visible: bool,
    exclude_from_capture: bool,
}

impl FilterOverlaySurface {
    /// Registers `"LumaPane.FilterOverlay"` (idempotent), creates a hidden click-through popup
    /// `HWND` with optional `WDA_EXCLUDEFROMCAPTURE`, allocates a 2-buffer premultiplied flip-model
    /// composition swapchain, and commits it as the DirectComposition root visual.
    pub fn create_with_capture_exclusion(
        d3d_ctx: &D3d11Context,
        initial_size: PixelSize,
        exclude_from_capture: bool,
    ) -> Win32Result<Self> {
        let valid_size = initial_size.validate()?;
        let class_wide: Vec<u16> = FILTER_OVERLAY_CLASS_NAME
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();

        let hinstance = query_module_hinstance()?;
        register_filter_overlay_class(hinstance, &class_wide)?;

        let ex_style = WS_EX_NOREDIRECTIONBITMAP
            | WS_EX_TRANSPARENT
            | WS_EX_LAYERED
            | WS_EX_TOOLWINDOW
            | WS_EX_NOACTIVATE;
        let empty_title = [0u16];
        let raw_hwnd = unsafe {
            CreateWindowExW(
                ex_style,
                PCWSTR(class_wide.as_ptr()),
                PCWSTR(empty_title.as_ptr()),
                WS_POPUP,
                0,
                0,
                valid_size.width as i32,
                valid_size.height as i32,
                HWND::default(),
                None,
                hinstance,
                None,
            )
        }
        .map_err(|source| Win32Error::WinApi {
            context: "CreateWindowExW(FilterOverlaySurface)",
            source,
        })?;

        let mut hwnd_guard = OwnedHwndInitGuard::new(raw_hwnd);

        let affinity = if exclude_from_capture {
            WDA_EXCLUDEFROMCAPTURE
        } else {
            WDA_NONE
        };
        unsafe { SetWindowDisplayAffinity(raw_hwnd, affinity) }.map_err(|source| {
            Win32Error::WinApi {
                context: "SetWindowDisplayAffinity(FilterOverlaySurface)",
                source,
            }
        })?;

        let swap_desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: valid_size.width.max(1),
            Height: valid_size.height.max(1),
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            Stereo: BOOL(0),
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: SWAPCHAIN_BUFFER_COUNT,
            Scaling: DXGI_SCALING_STRETCH,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
            AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
            Flags: 0,
        };

        let swap_chain = unsafe {
            d3d_ctx.dxgi_factory2().CreateSwapChainForComposition(
                d3d_ctx.device(),
                &swap_desc,
                None::<&IDXGIOutput>,
            )
        }
        .map_err(|source| Win32Error::WinApi {
            context: "IDXGIFactory2::CreateSwapChainForComposition",
            source,
        })?;

        let backbuffer_rtv = create_swapchain_backbuffer_rtv(d3d_ctx.device(), &swap_chain)?;

        let dcomp_device: IDCompositionDevice = unsafe {
            DCompositionCreateDevice(d3d_ctx.dxgi_device())
        }
        .map_err(|source| Win32Error::WinApi {
            context: "DCompositionCreateDevice",
            source,
        })?;

        let dcomp_target =
            unsafe { dcomp_device.CreateTargetForHwnd(raw_hwnd, true) }.map_err(|source| {
                Win32Error::WinApi {
                    context: "IDCompositionDevice::CreateTargetForHwnd",
                    source,
                }
            })?;

        let dcomp_visual =
            unsafe { dcomp_device.CreateVisual() }.map_err(|source| Win32Error::WinApi {
                context: "IDCompositionDevice::CreateVisual",
                source,
            })?;

        if let Err(source) = unsafe { dcomp_visual.SetContent(&swap_chain) } {
            return Err(Win32Error::WinApi {
                context: "IDCompositionVisual::SetContent",
                source,
            });
        }
        if let Err(source) = unsafe { dcomp_target.SetRoot(&dcomp_visual) } {
            let _ = unsafe { dcomp_visual.SetContent(None) };
            return Err(Win32Error::WinApi {
                context: "IDCompositionTarget::SetRoot",
                source,
            });
        }
        if let Err(source) = unsafe { dcomp_device.Commit() } {
            let _ = unsafe { dcomp_target.SetRoot(None) };
            let _ = unsafe { dcomp_visual.SetContent(None) };
            return Err(Win32Error::WinApi {
                context: "IDCompositionDevice::Commit",
                source,
            });
        }

        let hwnd = hwnd_guard.disarm();
        debug!(
            module = MODULE_NAME,
            action = "create_filter_overlay_surface",
            hwnd = id_from_hwnd(hwnd).as_i64(),
            width = valid_size.width,
            height = valid_size.height,
            "Created DirectComposition click-through FilterOverlaySurface"
        );

        Ok(Self {
            backbuffer_rtv: Some(backbuffer_rtv),
            swap_chain,
            dcomp_visual,
            dcomp_target,
            dcomp_device,
            device_context: d3d_ctx.device_context().clone(),
            hwnd,
            pos_px: (0, 0),
            size_px: valid_size,
            visible: false,
            exclude_from_capture,
        })
    }

    /// Registers `"LumaPane.FilterOverlay"` (idempotent) and creates a capturable (`WDA_NONE`)
    /// click-through filter overlay surface.
    pub fn create(d3d_ctx: &D3d11Context, initial_size: PixelSize) -> Win32Result<Self> {
        Self::create_with_capture_exclusion(d3d_ctx, initial_size, false)
    }

    /// Convenience constructor initializing a `1x1` hidden capturable [`FilterOverlaySurface`]
    /// ready to be sized by [`Self::sync_geometry_above_target`].
    pub fn new(d3d_ctx: &D3d11Context) -> Win32Result<Self> {
        Self::create(d3d_ctx, PixelSize::new_clamped(1, 1))
    }

    /// Convenience constructor initializing a `1x1` hidden [`FilterOverlaySurface`] with
    /// explicit capture exclusion affinity.
    pub fn new_with_capture_exclusion(
        d3d_ctx: &D3d11Context,
        exclude_from_capture: bool,
    ) -> Win32Result<Self> {
        Self::create_with_capture_exclusion(
            d3d_ctx,
            PixelSize::new_clamped(1, 1),
            exclude_from_capture,
        )
    }

    /// Returns `true` when `WDA_EXCLUDEFROMCAPTURE` display affinity is active on this surface.
    #[must_use]
    pub const fn is_excluded_from_capture(&self) -> bool {
        self.exclude_from_capture
    }

    /// Applies `WDA_EXCLUDEFROMCAPTURE` (when `exclude == true`) or `WDA_NONE` on this filter overlay `HWND`.
    pub fn set_exclude_from_capture(&mut self, exclude: bool) -> Win32Result<()> {
        if self.exclude_from_capture == exclude {
            return Ok(());
        }
        self.ensure_valid_hwnd()?;
        let affinity = if exclude {
            WDA_EXCLUDEFROMCAPTURE
        } else {
            WDA_NONE
        };
        unsafe { SetWindowDisplayAffinity(self.hwnd, affinity) }.map_err(|source| {
            Win32Error::WinApi {
                context: "SetWindowDisplayAffinity(FilterOverlaySurface)",
                source,
            }
        })?;
        self.exclude_from_capture = exclude;
        Ok(())
    }

    /// Returns the raw Win32 `HWND` of this filter overlay window.
    #[must_use]
    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    /// Returns the platform-neutral [`HwndId`] of this filter overlay window.
    #[must_use]
    pub fn hwnd_id(&self) -> HwndId {
        id_from_hwnd(self.hwnd)
    }

    /// Returns the current swapchain physical pixel dimensions.
    #[must_use]
    pub fn size_px(&self) -> PixelSize {
        self.size_px
    }

    /// Returns the last positioned top-left screen coordinate in physical pixels.
    #[must_use]
    pub fn position_px(&self) -> (i32, i32) {
        self.pos_px
    }

    /// Returns `true` when this filter overlay window is currently visible on screen.
    #[must_use]
    pub fn is_visible(&self) -> bool {
        self.visible && is_window_visible(self.hwnd_id())
    }

    /// Synchronizes swapchain buffer dimensions and positions this overlay directly above
    /// `target_hwnd` covering `visible_bounds` (`DWMWA_EXTENDED_FRAME_BOUNDS`) without stealing focus.
    ///
    /// Resizes the composition swapchain (`ResizeBuffers`, releasing and recreating the backbuffer
    /// `ID3D11RenderTargetView` first) **only** when `(width, height)` changed, returning `Ok(true)`
    /// when `ResizeBuffers` was executed and `Ok(false)` otherwise.
    pub fn sync_geometry_above_target(
        &mut self,
        d3d_ctx: &D3d11Context,
        target_hwnd: HwndId,
        visible_bounds: RectI32,
        target_is_topmost: bool,
    ) -> Win32Result<bool> {
        self.ensure_valid_hwnd()?;
        if !is_valid_window(target_hwnd) {
            return Err(Win32Error::InvalidWindow(target_hwnd));
        }

        let width_i32 = visible_bounds.width();
        let height_i32 = visible_bounds.height();
        if width_i32 <= 0 || height_i32 <= 0 {
            self.hide()?;
            return Ok(false);
        }

        let next_size = PixelSize {
            width: width_i32 as u32,
            height: height_i32 as u32,
        }
        .validate()?;

        let mut resized_buffers = false;
        if next_size != self.size_px {
            unbind_pipeline_hazards(d3d_ctx.device_context());
            self.backbuffer_rtv = None;
            unsafe {
                d3d_ctx.device_context().Flush();
            }

            unsafe {
                self.swap_chain.ResizeBuffers(
                    SWAPCHAIN_BUFFER_COUNT,
                    next_size.width,
                    next_size.height,
                    DXGI_FORMAT_B8G8R8A8_UNORM,
                    DXGI_SWAP_CHAIN_FLAG(0),
                )
            }
            .map_err(|source| Win32Error::WinApi {
                context: "IDXGISwapChain1::ResizeBuffers",
                source,
            })?;

            self.size_px = next_size;
            resized_buffers = true;
            self.backbuffer_rtv = Some(create_swapchain_backbuffer_rtv(
                d3d_ctx.device(),
                &self.swap_chain,
            )?);

            trace!(
                module = MODULE_NAME,
                action = "resize_filter_swapchain",
                hwnd = self.hwnd_id().as_i64(),
                target_hwnd = target_hwnd.as_i64(),
                width = next_size.width,
                height = next_size.height,
                "Resized DirectComposition swapchain buffers"
            );
        }

        self.sync_z_band_and_bounds_above_target(target_hwnd, visible_bounds, target_is_topmost)?;
        Ok(resized_buffers)
    }

    fn sync_z_band_and_bounds_above_target(
        &mut self,
        target_hwnd: HwndId,
        visible_bounds: RectI32,
        target_is_topmost: bool,
    ) -> Win32Result<()> {
        let target_raw = hwnd_from_id(target_hwnd);
        let target_ex = unsafe { GetWindowLongPtrW(target_raw, GWL_EXSTYLE) } as u32;
        let actual_target_topmost = (target_ex & WS_EX_TOPMOST.0) != 0;
        let effective_topmost = target_is_topmost || actual_target_topmost;

        let overlay_ex = unsafe { GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE) } as u32;
        let overlay_is_topmost = (overlay_ex & WS_EX_TOPMOST.0) != 0;

        // First align the overlay's topmost Z-band with target_hwnd if the band changed.
        if effective_topmost != overlay_is_topmost {
            let band_anchor = if effective_topmost {
                HWND_TOPMOST
            } else {
                HWND_NOTOPMOST
            };
            unsafe {
                SetWindowPos(
                    self.hwnd,
                    band_anchor,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                )
            }
            .map_err(|source| Win32Error::WinApi {
                context: "SetWindowPos(FilterOverlaySurface::z_band)",
                source,
            })?;
        }

        let (insert_after, extra_flags) = if effective_topmost && !actual_target_topmost {
            (HWND_TOPMOST, Default::default())
        } else {
            resolve_insert_after_directly_above_target(self.hwnd, target_raw, effective_topmost)
        };

        unsafe {
            SetWindowPos(
                self.hwnd,
                insert_after,
                visible_bounds.left,
                visible_bounds.top,
                visible_bounds.width(),
                visible_bounds.height(),
                SWP_NOACTIVATE | SWP_SHOWWINDOW | extra_flags,
            )
        }
        .map_err(|source| Win32Error::WinApi {
            context: "SetWindowPos(FilterOverlaySurface::sync_geometry_above_target)",
            source,
        })?;

        self.pos_px = (visible_bounds.left, visible_bounds.top);
        self.visible = true;
        Ok(())
    }

    /// Binds the swapchain backbuffer `RTV` and full-surface `D3D11_VIEWPORT`, clears the render
    /// target to premultiplied `clear_rgba`, executes `draw_pass`, unbinds `SRV`/`RTV` slots cleanly
    /// to prevent D3D11 resource hazards, and presents the swapchain (`Present(0, 0)`).
    pub fn render_frame<F>(
        &mut self,
        d3d_ctx: &D3d11Context,
        clear_rgba: [f32; 4],
        draw_pass: F,
    ) -> Win32Result<()>
    where
        F: FnOnce(&ID3D11DeviceContext, &ID3D11RenderTargetView, PixelSize) -> Win32Result<()>,
    {
        self.ensure_valid_hwnd()?;
        if self.backbuffer_rtv.is_none() {
            self.backbuffer_rtv = Some(create_swapchain_backbuffer_rtv(
                d3d_ctx.device(),
                &self.swap_chain,
            )?);
        }

        let Some(rtv) = self.backbuffer_rtv.as_ref().cloned() else {
            return Err(Win32Error::WinApi {
                context: "FilterOverlaySurface::backbuffer_rtv_missing",
                source: WinError::from_hresult(E_UNEXPECTED),
            });
        };

        let ctx = d3d_ctx.device_context();
        let viewport = D3D11_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: self.size_px.width as f32,
            Height: self.size_px.height as f32,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };

        unsafe {
            ctx.OMSetRenderTargets(Some(&[Some(rtv.clone())]), None);
            ctx.RSSetViewports(Some(&[viewport]));
            ctx.ClearRenderTargetView(&rtv, &clear_rgba);
        }

        let draw_result = draw_pass(ctx, &rtv, self.size_px);
        unbind_pipeline_hazards(ctx);
        draw_result?;

        unsafe { self.swap_chain.Present(0, DXGI_PRESENT(0)) }
            .ok()
            .map_err(|source| Win32Error::WinApi {
                context: "IDXGISwapChain1::Present",
                source,
            })?;

        Ok(())
    }

    /// Hides the filter overlay window without stealing focus or altering swapchain buffers.
    pub fn hide(&mut self) -> Win32Result<()> {
        self.ensure_valid_hwnd()?;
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
            context: "SetWindowPos(FilterOverlaySurface::hide)",
            source,
        })?;
        self.visible = false;
        Ok(())
    }

    fn ensure_valid_hwnd(&self) -> Win32Result<()> {
        let id = self.hwnd_id();
        if !is_valid_window(id) {
            return Err(Win32Error::InvalidWindow(id));
        }
        Ok(())
    }
}

impl Drop for FilterOverlaySurface {
    fn drop(&mut self) {
        unbind_pipeline_hazards(&self.device_context);
        self.backbuffer_rtv = None;
        unsafe {
            self.device_context.Flush();
            let _ = self.dcomp_visual.SetContent(None);
            let _ = self.dcomp_target.SetRoot(None);
            let _ = self.dcomp_device.Commit();
        }
        if is_valid_window(id_from_hwnd(self.hwnd)) {
            unsafe {
                let _ = DestroyWindow(self.hwnd);
            }
        }
    }
}

fn create_d3d11_device_for_driver(
    driver_type: D3D_DRIVER_TYPE,
) -> Result<(ID3D11Device, ID3D11DeviceContext, D3D_FEATURE_LEVEL), WinError> {
    let feature_levels = [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0];
    let mut device_opt: Option<ID3D11Device> = None;
    let mut context_opt: Option<ID3D11DeviceContext> = None;
    let mut feature_level = D3D_FEATURE_LEVEL_11_0;

    unsafe {
        D3D11CreateDevice(
            None,
            driver_type,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            Some(&feature_levels),
            D3D11_SDK_VERSION,
            Some(&mut device_opt),
            Some(&mut feature_level),
            Some(&mut context_opt),
        )?;
    }

    match (device_opt, context_opt) {
        (Some(dev), Some(ctx)) => Ok((dev, ctx, feature_level)),
        _ => Err(WinError::from_hresult(E_FAIL)),
    }
}

fn create_clamp_sampler(
    device: &ID3D11Device,
    filter: D3D11_FILTER,
) -> Win32Result<ID3D11SamplerState> {
    let desc = D3D11_SAMPLER_DESC {
        Filter: filter,
        AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
        AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
        AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
        MipLODBias: 0.0,
        MaxAnisotropy: 1,
        ComparisonFunc: D3D11_COMPARISON_NEVER,
        BorderColor: [0.0; 4],
        MinLOD: 0.0,
        MaxLOD: f32::MAX,
    };

    let mut sampler_opt: Option<ID3D11SamplerState> = None;
    unsafe { device.CreateSamplerState(&desc, Some(&mut sampler_opt)) }.map_err(|source| {
        Win32Error::WinApi {
            context: "ID3D11Device::CreateSamplerState",
            source,
        }
    })?;
    sampler_opt.ok_or_else(|| Win32Error::WinApi {
        context: "ID3D11Device::CreateSamplerState(null)",
        source: WinError::from_hresult(E_POINTER),
    })
}

fn create_blend_state(
    device: &ID3D11Device,
    premultiplied_alpha: bool,
) -> Win32Result<ID3D11BlendState> {
    let rt_blend = if premultiplied_alpha {
        D3D11_RENDER_TARGET_BLEND_DESC {
            BlendEnable: BOOL(1),
            SrcBlend: D3D11_BLEND_ONE,
            DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
            BlendOp: D3D11_BLEND_OP_ADD,
            SrcBlendAlpha: D3D11_BLEND_ONE,
            DestBlendAlpha: D3D11_BLEND_INV_SRC_ALPHA,
            BlendOpAlpha: D3D11_BLEND_OP_ADD,
            RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
        }
    } else {
        D3D11_RENDER_TARGET_BLEND_DESC {
            BlendEnable: BOOL(0),
            SrcBlend: D3D11_BLEND_ONE,
            DestBlend: D3D11_BLEND_ZERO,
            BlendOp: D3D11_BLEND_OP_ADD,
            SrcBlendAlpha: D3D11_BLEND_ONE,
            DestBlendAlpha: D3D11_BLEND_ZERO,
            BlendOpAlpha: D3D11_BLEND_OP_ADD,
            RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
        }
    };

    let mut desc = D3D11_BLEND_DESC {
        AlphaToCoverageEnable: BOOL(0),
        IndependentBlendEnable: BOOL(0),
        RenderTarget: [D3D11_RENDER_TARGET_BLEND_DESC::default(); 8],
    };
    desc.RenderTarget[0] = rt_blend;

    let mut blend_opt: Option<ID3D11BlendState> = None;
    unsafe { device.CreateBlendState(&desc, Some(&mut blend_opt)) }.map_err(|source| {
        Win32Error::WinApi {
            context: "ID3D11Device::CreateBlendState",
            source,
        }
    })?;
    blend_opt.ok_or_else(|| Win32Error::WinApi {
        context: "ID3D11Device::CreateBlendState(null)",
        source: WinError::from_hresult(E_POINTER),
    })
}

fn create_swapchain_backbuffer_rtv(
    device: &ID3D11Device,
    swap_chain: &IDXGISwapChain1,
) -> Win32Result<ID3D11RenderTargetView> {
    let backbuffer: ID3D11Texture2D =
        unsafe { swap_chain.GetBuffer(0) }.map_err(|source| Win32Error::WinApi {
            context: "IDXGISwapChain1::GetBuffer(0)",
            source,
        })?;

    let mut rtv_opt: Option<ID3D11RenderTargetView> = None;
    unsafe { device.CreateRenderTargetView(&backbuffer, None, Some(&mut rtv_opt)) }.map_err(
        |source| Win32Error::WinApi {
            context: "ID3D11Device::CreateRenderTargetView(swapchain_backbuffer)",
            source,
        },
    )?;
    rtv_opt.ok_or_else(|| Win32Error::WinApi {
        context: "ID3D11Device::CreateRenderTargetView(swapchain_null)",
        source: WinError::from_hresult(E_POINTER),
    })
}

fn unbind_pipeline_hazards(ctx: &ID3D11DeviceContext) {
    let null_srvs: [Option<ID3D11ShaderResourceView>; 4] = [None, None, None, None];
    unsafe {
        ctx.PSSetShaderResources(0, Some(&null_srvs));
        ctx.VSSetShaderResources(0, Some(&null_srvs));
        ctx.OMSetRenderTargets(None, None);
    }
}

/// Resolves the `SetWindowPos` `hWndInsertAfter` anchor that keeps `overlay_hwnd` positioned
/// immediately above `target_raw` in `target_raw`'s Z-band without jumping above higher windows
/// or churning Z-order when `overlay_hwnd` is already separated from `target_raw` only by hidden
/// OS helper windows (`IME` / `MSCTFIME UI`).
fn resolve_insert_after_directly_above_target(
    overlay_hwnd: HWND,
    target_raw: HWND,
    target_is_topmost: bool,
) -> (
    HWND,
    windows::Win32::UI::WindowsAndMessaging::SET_WINDOW_POS_FLAGS,
) {
    let band_top = if target_is_topmost {
        HWND_TOPMOST
    } else {
        HWND_TOP
    };

    // Fast steady-state check: if overlay_hwnd is already above target_raw in the same Z-band
    // with no visible window between them, preserve Z-order (SWP_NOZORDER).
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

    // Find the nearest valid anchor above target_raw whose topmost bit matches target_is_topmost.
    // Note: in Win32 SetWindowPos, passing a non-topmost hWndInsertAfter to a topmost window
    // demotes it out of the topmost band, so target_is_topmost == true MUST skip any hidden
    // non-topmost helper HWND until it hits a genuine WS_EX_TOPMOST predecessor (or HWND_TOPMOST).
    let mut anchor_cursor = target_raw;
    for _ in 0..256 {
        let prev = unsafe { GetWindow(anchor_cursor, GW_HWNDPREV) }.unwrap_or_default();
        if prev.0.is_null() {
            return (band_top, Default::default());
        }
        if prev == overlay_hwnd {
            anchor_cursor = prev;
            continue;
        }

        let prev_ex = unsafe { GetWindowLongPtrW(prev, GWL_EXSTYLE) } as u32;
        let prev_is_topmost = (prev_ex & WS_EX_TOPMOST.0) != 0;

        if target_is_topmost {
            if prev_is_topmost {
                return (prev, Default::default());
            }
        } else if prev_is_topmost {
            // Reached the bottom of the topmost band: target_raw is at the top of non-topmost.
            return (HWND_TOP, Default::default());
        } else {
            return (prev, Default::default());
        }

        anchor_cursor = prev;
    }

    (band_top, Default::default())
}

fn checked_bgra_byte_len(size: PixelSize) -> Win32Result<usize> {
    (size.width as usize)
        .checked_mul(size.height as usize)
        .and_then(|px| px.checked_mul(BYTES_PER_BGRA_PIXEL))
        .ok_or_else(|| {
            CoreError::Validation {
                field: "d3d11.pixelSize",
                message: format!("D3D11 纹理字节长度溢出（{}x{}）", size.width, size.height),
            }
            .into()
        })
}

fn copy_mapped_bgra_rows(
    mapped: &D3D11_MAPPED_SUBRESOURCE,
    size: PixelSize,
) -> Win32Result<Vec<u8>> {
    if mapped.pData.is_null() {
        return Err(Win32Error::WinApi {
            context: "D3D11_MAPPED_SUBRESOURCE::pData_null",
            source: WinError::from_hresult(E_POINTER),
        });
    }

    let width = size.width as usize;
    let height = size.height as usize;
    let row_bytes = width.saturating_mul(BYTES_PER_BGRA_PIXEL);
    let pitch = mapped.RowPitch as usize;
    if pitch < row_bytes {
        return Err(Win32Error::WinApi {
            context: "D3D11_MAPPED_SUBRESOURCE::RowPitch_too_small",
            source: WinError::from_hresult(E_UNEXPECTED),
        });
    }

    let total_bytes = checked_bgra_byte_len(size)?;
    let mut output = vec![0u8; total_bytes];
    let base_ptr = mapped.pData as *const u8;

    for row in 0..height {
        let src_offset = row.checked_mul(pitch).ok_or_else(|| Win32Error::WinApi {
            context: "D3D11_MAPPED_SUBRESOURCE::RowPitch_overflow",
            source: WinError::from_hresult(E_UNEXPECTED),
        })?;
        let dst_start = row * row_bytes;
        let src_row = unsafe { slice::from_raw_parts(base_ptr.add(src_offset), row_bytes) };
        output[dst_start..dst_start + row_bytes].copy_from_slice(src_row);
    }

    Ok(output)
}

fn clamp_capture_size(raw: SizeInt32) -> SizeInt32 {
    let max_dim = MAX_DIB_DIMENSION_PX as i32;
    SizeInt32 {
        Width: raw.Width.clamp(1, max_dim),
        Height: raw.Height.clamp(1, max_dim),
    }
}

fn compute_wgc_copy_dimensions(
    desired_content: SizeInt32,
    src_tex_width: u32,
    src_tex_height: u32,
) -> Option<PixelSize> {
    if src_tex_width == 0 || src_tex_height == 0 {
        return None;
    }
    let clamped_content = clamp_capture_size(desired_content);
    let copy_w = (clamped_content.Width as u32)
        .min(src_tex_width)
        .clamp(1, MAX_DIB_DIMENSION_PX);
    let copy_h = (clamped_content.Height as u32)
        .min(src_tex_height)
        .clamp(1, MAX_DIB_DIMENSION_PX);
    Some(PixelSize {
        width: copy_w,
        height: copy_h,
    })
}

fn query_module_hinstance() -> Win32Result<HINSTANCE> {
    let module =
        unsafe { GetModuleHandleW(PCWSTR::null()) }.map_err(|source| Win32Error::WinApi {
            context: "GetModuleHandleW(FilterOverlaySurface)",
            source,
        })?;
    Ok(HINSTANCE(module.0))
}

fn register_filter_overlay_class(hinstance: HINSTANCE, class_wide: &[u16]) -> Win32Result<()> {
    let cursor = unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default();
    let wc = WNDCLASSW {
        lpfnWndProc: Some(filter_overlay_wnd_proc),
        hInstance: hinstance,
        hCursor: cursor,
        lpszClassName: PCWSTR(class_wide.as_ptr()),
        ..Default::default()
    };

    let atom = unsafe { RegisterClassW(&wc) };
    if atom == 0 {
        let last_err = unsafe { GetLastError() };
        if last_err != ERROR_CLASS_ALREADY_EXISTS {
            return Err(Win32Error::WinApi {
                context: "RegisterClassW(FilterOverlaySurface)",
                source: WinError::from_win32(),
            });
        }
    }
    Ok(())
}

unsafe extern "system" fn filter_overlay_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match catch_unwind(AssertUnwindSafe(|| {
        filter_overlay_wnd_proc_inner(hwnd, msg, wparam, lparam)
    })) {
        Ok(result) => result,
        Err(_) => {
            warn!(
                module = MODULE_NAME,
                action = "filter_overlay_wnd_proc_panic",
                msg,
                "Caught panic inside FilterOverlaySurface WndProc; suppressing unwind across FFI"
            );
            LRESULT(0)
        }
    }
}

fn filter_overlay_wnd_proc_inner(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_NCACTIVATE => LRESULT(1),
        WM_ACTIVATE => LRESULT(0),
        WM_ERASEBKGND => LRESULT(1),
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamp_and_copy_dimension_helpers_prevent_zero_or_out_of_bounds_boxes() {
        assert_eq!(
            clamp_capture_size(SizeInt32 {
                Width: 0,
                Height: -20
            }),
            SizeInt32 {
                Width: 1,
                Height: 1
            }
        );
        assert_eq!(
            clamp_capture_size(SizeInt32 {
                Width: 99_999,
                Height: 320
            }),
            SizeInt32 {
                Width: MAX_DIB_DIMENSION_PX as i32,
                Height: 320
            }
        );

        assert_eq!(
            compute_wgc_copy_dimensions(
                SizeInt32 {
                    Width: 400,
                    Height: 300
                },
                0,
                300
            ),
            None
        );

        // Shrink transition: ContentSize (500x400) < old frame pool texture (800x600).
        assert_eq!(
            compute_wgc_copy_dimensions(
                SizeInt32 {
                    Width: 500,
                    Height: 400
                },
                800,
                600
            ),
            Some(PixelSize {
                width: 500,
                height: 400
            })
        );

        // Grow transition: ContentSize (1000x700) > old frame pool texture (800x600) before Recreate.
        assert_eq!(
            compute_wgc_copy_dimensions(
                SizeInt32 {
                    Width: 1000,
                    Height: 700
                },
                800,
                600
            ),
            Some(PixelSize {
                width: 800,
                height: 600
            })
        );
    }
}
