//! Direct3D 11 HLSL shader compiler (`smart_dark.hlsl` & `semantic_glass.hlsl`), `16x16`
//! native-dark auto-exemption probe, DWM backdrop coordination, and per-window
//! [`FilterOverlayManager`].
//!
//! Coordinates all external target window state flags and glass host opacity strictly through
//! [`lumapane_win32::WindowStateRegistry`] without ever touching external `GWL_EXSTYLE` directly.

use std::collections::hash_map::Entry;
use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::size_of;
use std::ptr;
use std::slice;

use lumapane_core::{AppConfig, CoreError, FiltersConfig, HwndId};
use lumapane_win32::{
    get_extended_frame_bounds, get_window_rect_raw, hwnd_from_id, is_valid_window,
    is_window_cloaked, is_window_minimized, is_window_visible, is_windows_11_or_newer, FilterKind,
    ToggleOrSet, Win32Error, Win32Result, WindowStateRegistry,
};
use tracing::{debug, info, trace, warn};
use windows::core::{s, Error as WinError, Interface, PCSTR};
use windows::Win32::Foundation::{BOOL, E_POINTER, HWND};
use windows::Win32::Graphics::Direct3D::Fxc::{D3DCompile, D3DCOMPILE_OPTIMIZATION_LEVEL3};
use windows::Win32::Graphics::Direct3D::{ID3DBlob, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST};
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Buffer, ID3D11Device, ID3D11DeviceContext, ID3D11PixelShader, ID3D11RasterizerState,
    ID3D11RenderTargetView, ID3D11ShaderResourceView, ID3D11VertexShader,
    D3D11_BIND_CONSTANT_BUFFER, D3D11_BUFFER_DESC, D3D11_CULL_NONE, D3D11_FILL_SOLID,
    D3D11_RASTERIZER_DESC, D3D11_USAGE_DEFAULT, D3D11_VIEWPORT,
};
use windows::Win32::Graphics::Dwm::{
    DwmEnableBlurBehindWindow, DwmSetWindowAttribute, DWMSBT_NONE, DWMSBT_TRANSIENTWINDOW,
    DWMWA_SYSTEMBACKDROP_TYPE, DWM_BB_ENABLE, DWM_BLURBEHIND, DWM_SYSTEMBACKDROP_TYPE,
};
use windows::Win32::Graphics::Gdi::{BitBlt, GdiFlush, GetWindowDC, ReleaseDC, HDC, HRGN, SRCCOPY};
use windows::Win32::Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS};

use crate::d2d::{PixelSize, PremultipliedDibSurface};
use crate::d3d_pipeline::{
    D3d11Context, FilterOverlaySurface, GpuTextureSurface, WgcWindowCaptureSession,
};

const MODULE_NAME: &str = "overlay::filter_overlay";

const SMART_DARK_HLSL: &str = include_str!("shaders/smart_dark.hlsl");
const SEMANTIC_GLASS_HLSL: &str = include_str!("shaders/semantic_glass.hlsl");

/// Average sRGB luminance threshold (`0.28`) below which an application is auto-exempted as native dark.
pub const NATIVE_DARK_LUMA_EXEMPT_THRESHOLD: f32 = 0.28;

/// Periodic interval (`1000ms`) between `16x16` GPU downsample native-dark luminance checks.
pub const NATIVE_DARK_PROBE_INTERVAL_MS: u64 = 1_000;

const DOWNSAMPLE_PROBE_AXIS_PX: u32 = 16;
const FALLBACK_CAPTURE_INTERVAL_MS: u64 = 100;
const PW_RENDERFULLCONTENT_FLAG: u32 = 2;
const GLASS_HOST_BACKDROP_ALPHA: u8 = 26;
const FULL_OPAQUE_ALPHA: u8 = 255;

#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct SmartDarkConstants {
    texel_size: [f32; 2],
    preserve_images: f32,
    native_dark_exempt: f32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct SemanticGlassConstants {
    texel_size: [f32; 2],
    bg_opacity: f32,
    text_opacity: f32,
    image_opacity: f32,
    blur_radius: f32,
    _pad: [f32; 2],
}

const _: () = {
    assert!(size_of::<SmartDarkConstants>() == 16);
    assert!(size_of::<SemanticGlassConstants>() == 32);
};

/// Compiled Direct3D 11 `vs_5_0` fullscreen-triangle vertex shader and `ps_5_0` pixel shader pair.
#[derive(Debug, Clone)]
pub struct D3dShaderProgram {
    vertex_shader: ID3D11VertexShader,
    pixel_shader: ID3D11PixelShader,
}

impl D3dShaderProgram {
    /// Compiles `vs_main` (`vs_5_0`) and `ps_main` (`ps_5_0`) from `hlsl_source` via `D3DCompile`.
    ///
    /// Decodes any `ID3DBlob` compiler diagnostic message into a readable [`CoreError::Validation`].
    pub fn compile(
        d3d_ctx: &D3d11Context,
        source_name: &str,
        hlsl_source: &str,
    ) -> Win32Result<Self> {
        let vs_blob = compile_hlsl_stage(source_name, hlsl_source, s!("vs_main"), s!("vs_5_0"))?;
        let ps_blob = compile_hlsl_stage(source_name, hlsl_source, s!("ps_main"), s!("ps_5_0"))?;

        let vs_bytes = blob_as_bytes(&vs_blob);
        let ps_bytes = blob_as_bytes(&ps_blob);

        let mut vs_opt: Option<ID3D11VertexShader> = None;
        unsafe {
            d3d_ctx
                .device()
                .CreateVertexShader(vs_bytes, None, Some(&mut vs_opt))
        }
        .map_err(|source| Win32Error::WinApi {
            context: "ID3D11Device::CreateVertexShader",
            source,
        })?;
        let Some(vertex_shader) = vs_opt else {
            return Err(Win32Error::WinApi {
                context: "ID3D11Device::CreateVertexShader(null)",
                source: WinError::from_hresult(E_POINTER),
            });
        };

        let mut ps_opt: Option<ID3D11PixelShader> = None;
        unsafe {
            d3d_ctx
                .device()
                .CreatePixelShader(ps_bytes, None, Some(&mut ps_opt))
        }
        .map_err(|source| Win32Error::WinApi {
            context: "ID3D11Device::CreatePixelShader",
            source,
        })?;
        let Some(pixel_shader) = ps_opt else {
            return Err(Win32Error::WinApi {
                context: "ID3D11Device::CreatePixelShader(null)",
                source: WinError::from_hresult(E_POINTER),
            });
        };

        debug!(
            module = MODULE_NAME,
            action = "compile_d3d_shader_program",
            source_name,
            vs_bytes = vs_bytes.len(),
            ps_bytes = ps_bytes.len(),
            "Compiled D3D11 vs_5_0 + ps_5_0 HLSL shader program"
        );

        Ok(Self {
            vertex_shader,
            pixel_shader,
        })
    }

    /// Returns the compiled `ID3D11VertexShader`.
    #[must_use]
    pub fn vertex_shader(&self) -> &ID3D11VertexShader {
        &self.vertex_shader
    }

    /// Returns the compiled `ID3D11PixelShader`.
    #[must_use]
    pub fn pixel_shader(&self) -> &ID3D11PixelShader {
        &self.pixel_shader
    }
}

/// Computes the average normalized sRGB luminance (`0.0..=1.0`) of tightly-packed 32-bpp BGRA bytes,
/// handling both legacy Win32 GDI `A = 0` pixels and premultiplied semi-transparent pixels.
#[must_use]
pub fn compute_average_luminance_bgra(bgra_bytes: &[u8]) -> f32 {
    let mut sum_luma = 0.0_f64;
    let mut pixel_count = 0_usize;

    for px in bgra_bytes.chunks_exact(4) {
        let mut b = f32::from(px[0]) / 255.0;
        let mut g = f32::from(px[1]) / 255.0;
        let mut r = f32::from(px[2]) / 255.0;
        let a = f32::from(px[3]) / 255.0;

        if a > 0.004 && a < 0.999 {
            r = (r / a).clamp(0.0, 1.0);
            g = (g / a).clamp(0.0, 1.0);
            b = (b / a).clamp(0.0, 1.0);
        }

        let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        sum_luma += f64::from(luma.clamp(0.0, 1.0));
        pixel_count += 1;
    }

    if pixel_count == 0 {
        1.0
    } else {
        ((sum_luma / (pixel_count as f64)) as f32).clamp(0.0, 1.0)
    }
}

struct ShaderPipelineResources {
    dark_program: D3dShaderProgram,
    glass_program: D3dShaderProgram,
    dark_cbuffer: ID3D11Buffer,
    glass_cbuffer: ID3D11Buffer,
    no_cull_rasterizer: ID3D11RasterizerState,
    downsample_16x16: GpuTextureSurface,
}

impl ShaderPipelineResources {
    fn new(d3d_ctx: &D3d11Context) -> Win32Result<Self> {
        let dark_program = D3dShaderProgram::compile(d3d_ctx, "smart_dark.hlsl", SMART_DARK_HLSL)?;
        let glass_program =
            D3dShaderProgram::compile(d3d_ctx, "semantic_glass.hlsl", SEMANTIC_GLASS_HLSL)?;

        let dark_cbuffer =
            create_constant_buffer(d3d_ctx.device(), size_of::<SmartDarkConstants>() as u32)?;
        let glass_cbuffer =
            create_constant_buffer(d3d_ctx.device(), size_of::<SemanticGlassConstants>() as u32)?;
        let no_cull_rasterizer = create_no_cull_rasterizer(d3d_ctx.device())?;
        let downsample_16x16 = GpuTextureSurface::new(
            d3d_ctx,
            PixelSize {
                width: DOWNSAMPLE_PROBE_AXIS_PX,
                height: DOWNSAMPLE_PROBE_AXIS_PX,
            },
        )?;

        Ok(Self {
            dark_program,
            glass_program,
            dark_cbuffer,
            glass_cbuffer,
            no_cull_rasterizer,
            downsample_16x16,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_dark_to_rtv(
        &self,
        d3d_ctx: &D3d11Context,
        ctx: &ID3D11DeviceContext,
        src_srv: &ID3D11ShaderResourceView,
        src_size: PixelSize,
        dst_rtv: &ID3D11RenderTargetView,
        dst_size: PixelSize,
        preserve_images: bool,
        native_dark_exempt: bool,
    ) {
        let constants = SmartDarkConstants {
            texel_size: [
                1.0 / (src_size.width.max(1) as f32),
                1.0 / (src_size.height.max(1) as f32),
            ],
            preserve_images: if preserve_images { 1.0 } else { 0.0 },
            native_dark_exempt: if native_dark_exempt { 1.0 } else { 0.0 },
        };

        unsafe {
            ctx.UpdateSubresource(
                &self.dark_cbuffer,
                0,
                None,
                ptr::from_ref(&constants).cast(),
                0,
                0,
            );
        }

        self.execute_fullscreen_triangle(
            d3d_ctx,
            ctx,
            &self.dark_program,
            &self.dark_cbuffer,
            src_srv,
            dst_rtv,
            dst_size,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_glass_to_rtv(
        &self,
        d3d_ctx: &D3d11Context,
        ctx: &ID3D11DeviceContext,
        src_srv: &ID3D11ShaderResourceView,
        src_size: PixelSize,
        dst_rtv: &ID3D11RenderTargetView,
        dst_size: PixelSize,
        filters_cfg: &FiltersConfig,
        blur_override: Option<f32>,
    ) {
        let effective_blur =
            sanitize_blur_radius(blur_override.unwrap_or(filters_cfg.glass_blur_radius));
        let constants = SemanticGlassConstants {
            texel_size: [
                1.0 / (src_size.width.max(1) as f32),
                1.0 / (src_size.height.max(1) as f32),
            ],
            bg_opacity: sanitize_unit_opacity(filters_cfg.glass_bg_opacity, 0.45),
            text_opacity: sanitize_unit_opacity(filters_cfg.glass_text_opacity, 1.0),
            image_opacity: sanitize_unit_opacity(filters_cfg.glass_image_opacity, 0.95),
            blur_radius: effective_blur,
            _pad: [0.0, 0.0],
        };

        unsafe {
            ctx.UpdateSubresource(
                &self.glass_cbuffer,
                0,
                None,
                ptr::from_ref(&constants).cast(),
                0,
                0,
            );
        }

        self.execute_fullscreen_triangle(
            d3d_ctx,
            ctx,
            &self.glass_program,
            &self.glass_cbuffer,
            src_srv,
            dst_rtv,
            dst_size,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn execute_fullscreen_triangle(
        &self,
        d3d_ctx: &D3d11Context,
        ctx: &ID3D11DeviceContext,
        program: &D3dShaderProgram,
        cbuffer: &ID3D11Buffer,
        src_srv: &ID3D11ShaderResourceView,
        dst_rtv: &ID3D11RenderTargetView,
        dst_size: PixelSize,
    ) {
        let viewport = D3D11_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: dst_size.width.max(1) as f32,
            Height: dst_size.height.max(1) as f32,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };

        unsafe {
            ctx.IASetInputLayout(None);
            ctx.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            ctx.VSSetShader(program.vertex_shader(), None);
            ctx.PSSetShader(program.pixel_shader(), None);
            ctx.PSSetConstantBuffers(0, Some(&[Some(cbuffer.clone())]));
            ctx.PSSetShaderResources(0, Some(&[Some(src_srv.clone())]));
            ctx.PSSetSamplers(0, Some(&[Some(d3d_ctx.linear_clamp_sampler().clone())]));
            ctx.RSSetState(Some(&self.no_cull_rasterizer));
            ctx.RSSetViewports(Some(&[viewport]));
            ctx.OMSetBlendState(Some(d3d_ctx.opaque_blend_state()), None, 0xFFFF_FFFF);
            ctx.OMSetDepthStencilState(None, 0);
            ctx.OMSetRenderTargets(Some(&[Some(dst_rtv.clone())]), None);
            ctx.Draw(3, 0);

            let empty_srv: [Option<ID3D11ShaderResourceView>; 1] = [None];
            ctx.PSSetShaderResources(0, Some(&empty_srv));
        }
    }

    fn probe_source_is_native_dark(
        &self,
        d3d_ctx: &D3d11Context,
        src_srv: &ID3D11ShaderResourceView,
        src_size: PixelSize,
    ) -> Win32Result<bool> {
        let ctx = d3d_ctx.device_context();
        let clear_zero = [0.0_f32; 4];
        unsafe {
            ctx.ClearRenderTargetView(self.downsample_16x16.rtv(), &clear_zero);
        }
        self.draw_dark_to_rtv(
            d3d_ctx,
            ctx,
            src_srv,
            src_size,
            self.downsample_16x16.rtv(),
            self.downsample_16x16.size(),
            false,
            true,
        );
        unsafe {
            ctx.OMSetRenderTargets(None, None);
        }

        let bytes = d3d_ctx.readback_texture_bgra(self.downsample_16x16.texture())?;
        let avg_luma = compute_average_luminance_bgra(&bytes);
        trace!(
            module = MODULE_NAME,
            action = "probe_native_dark_16x16",
            avg_luma,
            exempt = avg_luma < NATIVE_DARK_LUMA_EXEMPT_THRESHOLD,
            "Sampled 16x16 GPU downsample for native-dark auto-exemption"
        );
        Ok(avg_luma < NATIVE_DARK_LUMA_EXEMPT_THRESHOLD)
    }
}

struct ActiveFilterSession {
    kind: FilterKind,
    wgc: Option<WgcWindowCaptureSession>,
    fallback_gpu_tex: Option<GpuTextureSurface>,
    overlay: FilterOverlaySurface,
    native_dark_exempt: bool,
    last_luma_check_ms: u64,
    has_checked_luma: bool,
    last_fallback_capture_ms: Option<u64>,
    applied_glass_host_hide: bool,
    dwm_frost_enabled: Option<bool>,
}

impl ActiveFilterSession {
    fn sync_dwm_backdrop(&mut self, enable_frost: bool) {
        if self.dwm_frost_enabled == Some(enable_frost) {
            return;
        }
        apply_overlay_dwm_backdrop(self.overlay.hwnd(), enable_frost);
        self.dwm_frost_enabled = Some(enable_frost);
    }
}

/// Manages per-window Direct3D 11 + DirectComposition smart-dark and semantic frosted-glass
/// filter overlays, WGC / `PrintWindow` capture sessions, and `16x16` native-dark auto-exemption.
pub struct FilterOverlayManager {
    pipeline: ShaderPipelineResources,
    fallback_dib: PremultipliedDibSurface,
    sessions: HashMap<HwndId, ActiveFilterSession>,
    glass_blur_override: Option<f32>,
}

impl FilterOverlayManager {
    /// Compiles `smart_dark.hlsl` and `semantic_glass.hlsl` on `d3d_ctx` and allocates reusable
    /// constant buffers and the `16x16` luminance-probe render target.
    pub fn new(d3d_ctx: &D3d11Context) -> Win32Result<Self> {
        let pipeline = ShaderPipelineResources::new(d3d_ctx)?;
        let fallback_dib = PremultipliedDibSurface::new(PixelSize::new_clamped(64, 64))?;

        Ok(Self {
            pipeline,
            fallback_dib,
            sessions: HashMap::new(),
            glass_blur_override: None,
        })
    }

    /// Renders `src` through `smart_dark.hlsl` into offscreen GPU surface `dst`.
    pub fn render_dark_offscreen(
        &self,
        d3d_ctx: &D3d11Context,
        src: &GpuTextureSurface,
        dst: &GpuTextureSurface,
        preserve_images: bool,
        native_dark_exempt: bool,
    ) -> Win32Result<()> {
        ensure_distinct_surfaces(src, dst)?;
        let ctx = d3d_ctx.device_context();
        unsafe {
            ctx.ClearRenderTargetView(dst.rtv(), &[0.0, 0.0, 0.0, 0.0]);
        }
        self.pipeline.draw_dark_to_rtv(
            d3d_ctx,
            ctx,
            src.srv(),
            src.size(),
            dst.rtv(),
            dst.size(),
            preserve_images,
            native_dark_exempt,
        );
        unsafe {
            ctx.OMSetRenderTargets(None, None);
        }
        Ok(())
    }

    /// Renders `src` through `semantic_glass.hlsl` into offscreen GPU surface `dst` using
    /// premultiplied alpha output.
    pub fn render_glass_offscreen(
        &self,
        d3d_ctx: &D3d11Context,
        src: &GpuTextureSurface,
        dst: &GpuTextureSurface,
        filters_cfg: &FiltersConfig,
        blur_override: Option<f32>,
    ) -> Win32Result<()> {
        ensure_distinct_surfaces(src, dst)?;
        let ctx = d3d_ctx.device_context();
        unsafe {
            ctx.ClearRenderTargetView(dst.rtv(), &[0.0, 0.0, 0.0, 0.0]);
        }
        self.pipeline.draw_glass_to_rtv(
            d3d_ctx,
            ctx,
            src.srv(),
            src.size(),
            dst.rtv(),
            dst.size(),
            filters_cfg,
            blur_override,
        );
        unsafe {
            ctx.OMSetRenderTargets(None, None);
        }
        Ok(())
    }

    /// Toggles or explicitly sets `FilterKind::Dark` or `FilterKind::Glass` on `target_hwnd`,
    /// enforcing per-window filter mutual exclusion and coordinating all target window flags
    /// through [`WindowStateRegistry`].
    pub fn set_filter(
        &mut self,
        d3d_ctx: &D3d11Context,
        target_hwnd: HwndId,
        kind: FilterKind,
        mode: ToggleOrSet,
        config: &AppConfig,
        registry: &mut WindowStateRegistry,
    ) -> Win32Result<Option<FilterKind>> {
        if !is_valid_window(target_hwnd) {
            self.remove_window(target_hwnd, registry);
            return Err(Win32Error::InvalidWindow(target_hwnd));
        }

        let current_kind = self.active_filter_for(target_hwnd);
        let should_enable = mode.resolve(current_kind == Some(kind));

        if !should_enable {
            if current_kind == Some(kind) {
                self.teardown_session(target_hwnd, registry, true);
                info!(
                    module = MODULE_NAME,
                    action = "disable_filter",
                    target_hwnd = target_hwnd.as_i64(),
                    ?kind,
                    "Disabled D3D11 window shader filter"
                );
                return Ok(None);
            }

            match kind {
                FilterKind::Dark => {
                    let _ = registry.set_dark_mode(target_hwnd, false);
                }
                FilterKind::Glass => {
                    let _ = registry.set_glass_mode(target_hwnd, false);
                }
            }
            return Ok(current_kind);
        }

        // Enabling `kind` (either fresh or switching Dark <-> Glass).
        if let Entry::Vacant(vacant) = self.sessions.entry(target_hwnd) {
            let overlay = FilterOverlaySurface::new(d3d_ctx)?;
            let wgc = match WgcWindowCaptureSession::start(d3d_ctx, target_hwnd) {
                Ok(session) => Some(session),
                Err(err) => {
                    debug!(
                        module = MODULE_NAME,
                        action = "wgc_start_fallback",
                        target_hwnd = target_hwnd.as_i64(),
                        error = %err,
                        "WGC unavailable for target window; falling back to throttled PrintWindow GPU upload"
                    );
                    None
                }
            };

            vacant.insert(ActiveFilterSession {
                kind,
                wgc,
                fallback_gpu_tex: None,
                overlay,
                native_dark_exempt: false,
                last_luma_check_ms: 0,
                has_checked_luma: false,
                last_fallback_capture_ms: None,
                applied_glass_host_hide: false,
                dwm_frost_enabled: None,
            });
        }

        // Capture an unattenuated initial snapshot before applying Glass host backdrop transparency.
        if kind == FilterKind::Glass {
            if let Ok(initial_tex) =
                capture_target_via_print_window(d3d_ctx, &mut self.fallback_dib, target_hwnd)
            {
                if let Some(session) = self.sessions.get_mut(&target_hwnd) {
                    session.fallback_gpu_tex = Some(initial_tex);
                }
            }
        }

        let transition_res = (|| -> Win32Result<()> {
            match kind {
                FilterKind::Dark => {
                    registry.set_dark_mode(target_hwnd, true)?;
                    registry.set_glass_mode(target_hwnd, false)?;
                    if let Some(session) = self.sessions.get_mut(&target_hwnd) {
                        restore_glass_host_opacity_if_applied(session, target_hwnd, registry);
                        session.kind = FilterKind::Dark;
                        session.has_checked_luma = false;
                        session.sync_dwm_backdrop(false);
                    }
                }
                FilterKind::Glass => {
                    registry.set_glass_mode(target_hwnd, true)?;
                    registry.set_dark_mode(target_hwnd, false)?;

                    let user_already_opaque_modified = registry
                        .entry(target_hwnd)
                        .is_some_and(|e| e.opacity_enabled);
                    let mut newly_applied_hide = false;
                    let already_applied = self
                        .sessions
                        .get(&target_hwnd)
                        .is_some_and(|s| s.applied_glass_host_hide);

                    if !user_already_opaque_modified && !already_applied {
                        registry.set_opacity_alpha(target_hwnd, GLASS_HOST_BACKDROP_ALPHA)?;
                        newly_applied_hide = true;
                    }

                    let eff_blur = self.effective_glass_blur_radius(&config.filters);
                    if let Some(session) = self.sessions.get_mut(&target_hwnd) {
                        session.kind = FilterKind::Glass;
                        if newly_applied_hide {
                            session.applied_glass_host_hide = true;
                        }
                        session.sync_dwm_backdrop(eff_blur > 0.5);
                    }
                }
            }
            Ok(())
        })();

        if let Err(err) = transition_res {
            self.teardown_session(target_hwnd, registry, true);
            return Err(err);
        }

        if let Err(err) =
            self.sync_and_render_session(d3d_ctx, target_hwnd, 0, true, config, registry)
        {
            warn!(
                module = MODULE_NAME,
                action = "initial_filter_frame_render",
                target_hwnd = target_hwnd.as_i64(),
                ?kind,
                error = %err,
                "Initial filter frame render encountered an error"
            );
        }

        info!(
            module = MODULE_NAME,
            action = "enable_filter",
            target_hwnd = target_hwnd.as_i64(),
            ?kind,
            "Activated D3D11 window shader filter"
        );
        Ok(Some(kind))
    }

    /// Returns the active [`FilterKind`] currently attached to `target_hwnd`, if any.
    #[must_use]
    pub fn active_filter_for(&self, target_hwnd: HwndId) -> Option<FilterKind> {
        self.sessions.get(&target_hwnd).map(|s| s.kind)
    }

    /// Returns all currently active `(target_hwnd, FilterKind)` filter bindings.
    #[must_use]
    pub fn active_filters(&self) -> Vec<(HwndId, FilterKind)> {
        self.sessions
            .iter()
            .map(|(&hwnd, session)| (hwnd, session.kind))
            .collect()
    }

    /// Returns the owned `LumaPane.FilterOverlay` window [`HwndId`] covering `target_hwnd`, if active.
    #[must_use]
    pub fn filter_overlay_hwnd_for(&self, target_hwnd: HwndId) -> Option<HwndId> {
        self.sessions.get(&target_hwnd).map(|s| s.overlay.hwnd_id())
    }

    /// Returns the count of active per-window filter sessions.
    #[must_use]
    pub fn active_filter_count(&self) -> usize {
        self.sessions.len()
    }

    /// Returns whether the active `FilterKind::Dark` session for `target_hwnd` is currently
    /// auto-exempted due to `16x16` native-dark luminance detection (`avg_luma < 0.28`).
    #[must_use]
    pub fn is_native_dark_exempt(&self, target_hwnd: HwndId) -> Option<bool> {
        self.sessions
            .get(&target_hwnd)
            .map(|s| s.native_dark_exempt)
    }

    /// Sets or clears a live frosted-glass blur radius override (e.g. from the Hover Toolbar slider).
    pub fn set_glass_blur_override(&mut self, radius: Option<f32>) {
        self.glass_blur_override = radius.map(sanitize_blur_radius);
    }

    /// Returns the active frosted-glass blur radius override, if set.
    #[must_use]
    pub fn glass_blur_override(&self) -> Option<f32> {
        self.glass_blur_override
    }

    /// Synchronizes geometry, Z-order, visibility, and swapchain rendering for `target_hwnd`.
    pub fn sync_window(
        &mut self,
        d3d_ctx: &D3d11Context,
        target_hwnd: HwndId,
        config: &AppConfig,
        registry: &mut WindowStateRegistry,
    ) -> Win32Result<()> {
        if !self.sessions.contains_key(&target_hwnd) {
            return Ok(());
        }
        if !is_valid_window(target_hwnd) {
            self.remove_window(target_hwnd, registry);
            return Ok(());
        }

        self.sync_and_render_session(d3d_ctx, target_hwnd, 0, false, config, registry)
    }

    /// Synchronizes overlay Z-band and bounds for `target_hwnd` immediately after a topmost transition.
    pub(crate) fn sync_window_z_band_only(
        &mut self,
        d3d_ctx: &D3d11Context,
        target_hwnd: HwndId,
        target_is_topmost: bool,
    ) {
        let Some(session) = self.sessions.get_mut(&target_hwnd) else {
            return;
        };
        if !is_valid_window(target_hwnd) {
            return;
        }
        if is_window_minimized(target_hwnd)
            || !is_window_visible(target_hwnd)
            || is_window_cloaked(target_hwnd)
        {
            let _ = session.overlay.hide();
            return;
        }
        if let Ok(bounds) = get_extended_frame_bounds(target_hwnd) {
            let _ = session.overlay.sync_geometry_above_target(
                d3d_ctx,
                target_hwnd,
                bounds,
                target_is_topmost,
            );
        }
    }

    /// Polls WGC / fallback capture frames, runs `1000ms` native-dark `16x16` luminance probes,
    /// and presents updated shader frames across all active filter sessions.
    pub fn tick(
        &mut self,
        d3d_ctx: &D3d11Context,
        now_ms: u64,
        config: &AppConfig,
        registry: &mut WindowStateRegistry,
    ) -> Win32Result<()> {
        let targets: Vec<HwndId> = self.sessions.keys().copied().collect();
        for target_hwnd in targets {
            if !is_valid_window(target_hwnd) {
                self.remove_window(target_hwnd, registry);
                registry.on_window_destroyed(target_hwnd);
                continue;
            }

            if let Err(err) =
                self.sync_and_render_session(d3d_ctx, target_hwnd, now_ms, false, config, registry)
            {
                if !is_valid_window(target_hwnd) {
                    self.remove_window(target_hwnd, registry);
                    registry.on_window_destroyed(target_hwnd);
                } else {
                    trace!(
                        module = MODULE_NAME,
                        action = "filter_tick_window_error",
                        target_hwnd = target_hwnd.as_i64(),
                        error = %err,
                        "Skipped single frame for filter session"
                    );
                }
            }
        }
        Ok(())
    }

    /// Removes any active filter session for `target_hwnd` and restores any glass host opacity
    /// override through [`WindowStateRegistry`].
    pub fn remove_window(&mut self, target_hwnd: HwndId, registry: &mut WindowStateRegistry) {
        let window_alive = is_valid_window(target_hwnd);
        self.teardown_session(target_hwnd, registry, window_alive);
    }

    /// Destroys all active filter overlays, closes all WGC capture pools, and restores any
    /// glass host opacity adjustments through [`WindowStateRegistry`].
    pub fn shutdown_all(&mut self, registry: &mut WindowStateRegistry) {
        let targets: Vec<HwndId> = self.sessions.keys().copied().collect();
        for target_hwnd in targets {
            let alive = is_valid_window(target_hwnd);
            self.teardown_session(target_hwnd, registry, alive);
        }
        self.glass_blur_override = None;
    }

    fn effective_glass_blur_radius(&self, filters_cfg: &FiltersConfig) -> f32 {
        sanitize_blur_radius(
            self.glass_blur_override
                .unwrap_or(filters_cfg.glass_blur_radius),
        )
    }

    fn teardown_session(
        &mut self,
        target_hwnd: HwndId,
        registry: &mut WindowStateRegistry,
        restore_live_registry: bool,
    ) {
        let Some(mut session) = self.sessions.remove(&target_hwnd) else {
            return;
        };

        if let Some(ref mut wgc) = session.wgc {
            wgc.close();
        }

        if restore_live_registry && is_valid_window(target_hwnd) {
            restore_glass_host_opacity_if_applied(&mut session, target_hwnd, registry);
            let _ = registry.set_dark_mode(target_hwnd, false);
            let _ = registry.set_glass_mode(target_hwnd, false);
        }
    }

    fn sync_and_render_session(
        &mut self,
        d3d_ctx: &D3d11Context,
        target_hwnd: HwndId,
        now_ms: u64,
        force_luma_probe: bool,
        config: &AppConfig,
        registry: &WindowStateRegistry,
    ) -> Win32Result<()> {
        let pip_hidden = registry
            .entry(target_hwnd)
            .is_some_and(|e| e.pip_hidden_active);
        let target_is_topmost = registry
            .entry(target_hwnd)
            .is_some_and(|e| e.is_effectively_topmost());

        if pip_hidden
            || is_window_minimized(target_hwnd)
            || !is_window_visible(target_hwnd)
            || is_window_cloaked(target_hwnd)
        {
            if let Some(session) = self.sessions.get_mut(&target_hwnd) {
                let _ = session.overlay.hide();
            }
            return Ok(());
        }

        let visible_bounds = get_extended_frame_bounds(target_hwnd)?;
        if visible_bounds.width() <= 0 || visible_bounds.height() <= 0 {
            if let Some(session) = self.sessions.get_mut(&target_hwnd) {
                let _ = session.overlay.hide();
            }
            return Ok(());
        }

        let eff_blur = self.effective_glass_blur_radius(&config.filters);
        let blur_override = self.glass_blur_override;

        let Some(session) = self.sessions.get_mut(&target_hwnd) else {
            return Ok(());
        };

        match session.kind {
            FilterKind::Dark => session.sync_dwm_backdrop(false),
            FilterKind::Glass => session.sync_dwm_backdrop(eff_blur > 0.5),
        }

        session.overlay.sync_geometry_above_target(
            d3d_ctx,
            target_hwnd,
            visible_bounds,
            target_is_topmost,
        )?;

        // Poll zero-copy WGC frame pool first; fall back to throttled PrintWindow upload when
        // WGC is unavailable, has not yielded frame 1 yet, or Glass host alpha attenuation is active.
        let mut wgc_ready = false;
        if !session.applied_glass_host_hide {
            if let Some(ref mut wgc) = session.wgc {
                match wgc.poll_latest_gpu_surface(d3d_ctx) {
                    Ok(Some(_)) => {
                        wgc_ready = true;
                    }
                    Ok(None) => {}
                    Err(err) => {
                        debug!(
                            module = MODULE_NAME,
                            action = "wgc_poll_degraded_to_fallback",
                            target_hwnd = target_hwnd.as_i64(),
                            error = %err,
                            "WGC frame poll failed; degrading filter capture to PrintWindow fallback"
                        );
                        wgc.close();
                        session.wgc = None;
                    }
                }
            }
        }

        if !wgc_ready {
            let due = match session.last_fallback_capture_ms {
                None => true,
                Some(last_ms) => now_ms.saturating_sub(last_ms) >= FALLBACK_CAPTURE_INTERVAL_MS,
            };
            if due || session.fallback_gpu_tex.is_none() {
                if let Ok(tex) =
                    capture_target_via_print_window(d3d_ctx, &mut self.fallback_dib, target_hwnd)
                {
                    session.fallback_gpu_tex = Some(tex);
                    session.last_fallback_capture_ms = Some(now_ms);
                }
            }
        }

        let source_pair: Option<(ID3D11ShaderResourceView, PixelSize)> = if wgc_ready {
            session
                .wgc
                .as_ref()
                .and_then(WgcWindowCaptureSession::cached_surface)
                .map(|surf| (surf.srv().clone(), surf.size()))
        } else {
            session
                .fallback_gpu_tex
                .as_ref()
                .map(|surf| (surf.srv().clone(), surf.size()))
        };

        let Some((src_srv, src_size)) = source_pair else {
            return Ok(());
        };

        if session.kind == FilterKind::Dark {
            if config.filters.dark_auto_exempt_native_dark {
                let probe_due = force_luma_probe
                    || !session.has_checked_luma
                    || now_ms.saturating_sub(session.last_luma_check_ms)
                        >= NATIVE_DARK_PROBE_INTERVAL_MS;
                if probe_due {
                    if let Ok(is_native_dark) = self
                        .pipeline
                        .probe_source_is_native_dark(d3d_ctx, &src_srv, src_size)
                    {
                        session.native_dark_exempt = is_native_dark;
                        session.last_luma_check_ms = now_ms;
                        session.has_checked_luma = true;
                    }
                }
            } else {
                session.native_dark_exempt = false;
            }
        }

        let kind = session.kind;
        let native_dark_exempt = session.native_dark_exempt;
        let preserve_images = config.filters.dark_smart_preserve_images;
        let pipeline = &self.pipeline;

        session
            .overlay
            .render_frame(d3d_ctx, [0.0, 0.0, 0.0, 0.0], |ctx, rtv, dst_size| {
                match kind {
                    FilterKind::Dark => {
                        pipeline.draw_dark_to_rtv(
                            d3d_ctx,
                            ctx,
                            &src_srv,
                            src_size,
                            rtv,
                            dst_size,
                            preserve_images,
                            native_dark_exempt,
                        );
                    }
                    FilterKind::Glass => {
                        pipeline.draw_glass_to_rtv(
                            d3d_ctx,
                            ctx,
                            &src_srv,
                            src_size,
                            rtv,
                            dst_size,
                            &config.filters,
                            blur_override,
                        );
                    }
                }
                Ok(())
            })
    }
}

fn restore_glass_host_opacity_if_applied(
    session: &mut ActiveFilterSession,
    target_hwnd: HwndId,
    registry: &mut WindowStateRegistry,
) {
    if !session.applied_glass_host_hide {
        return;
    }
    session.applied_glass_host_hide = false;

    let still_holds_glass_alpha = registry
        .entry(target_hwnd)
        .is_some_and(|e| e.opacity_enabled && e.target_alpha == GLASS_HOST_BACKDROP_ALPHA);
    if still_holds_glass_alpha {
        let _ = registry.set_opacity_alpha(target_hwnd, FULL_OPAQUE_ALPHA);
    }
}

fn apply_overlay_dwm_backdrop(overlay_hwnd: HWND, enable_frost: bool) {
    if overlay_hwnd.0.is_null() {
        return;
    }

    if enable_frost {
        let mut applied_win11_backdrop = false;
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
                applied_win11_backdrop = true;
            }
        }

        if !applied_win11_backdrop {
            let blur = DWM_BLURBEHIND {
                dwFlags: DWM_BB_ENABLE,
                fEnable: BOOL(1),
                hRgnBlur: HRGN::default(),
                fTransitionOnMaximized: BOOL(0),
            };
            let _ = unsafe { DwmEnableBlurBehindWindow(overlay_hwnd, &blur) };
        }
    } else {
        if is_windows_11_or_newer() {
            let none_backdrop: DWM_SYSTEMBACKDROP_TYPE = DWMSBT_NONE;
            let _ = unsafe {
                DwmSetWindowAttribute(
                    overlay_hwnd,
                    DWMWA_SYSTEMBACKDROP_TYPE,
                    ptr::from_ref(&none_backdrop).cast::<c_void>(),
                    size_of::<DWM_SYSTEMBACKDROP_TYPE>() as u32,
                )
            };
        }
        let disable_blur = DWM_BLURBEHIND {
            dwFlags: DWM_BB_ENABLE,
            fEnable: BOOL(0),
            hRgnBlur: HRGN::default(),
            fTransitionOnMaximized: BOOL(0),
        };
        let _ = unsafe { DwmEnableBlurBehindWindow(overlay_hwnd, &disable_blur) };
    }
}

struct WindowDcGuard {
    hwnd: HWND,
    hdc: HDC,
}

impl WindowDcGuard {
    fn acquire(hwnd: HWND) -> Option<Self> {
        let hdc = unsafe { GetWindowDC(hwnd) };
        if hdc.is_invalid() || hdc.0.is_null() {
            None
        } else {
            Some(Self { hwnd, hdc })
        }
    }

    fn hdc(&self) -> HDC {
        self.hdc
    }
}

impl Drop for WindowDcGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = ReleaseDC(self.hwnd, self.hdc);
        }
    }
}

fn capture_target_via_print_window(
    d3d_ctx: &D3d11Context,
    dib: &mut PremultipliedDibSurface,
    target_hwnd: HwndId,
) -> Win32Result<GpuTextureSurface> {
    let raw_rect = get_window_rect_raw(target_hwnd)?;
    let vis_rect = get_extended_frame_bounds(target_hwnd).unwrap_or(raw_rect);
    let raw_w = raw_rect.width();
    let raw_h = raw_rect.height();
    if raw_w <= 0 || raw_h <= 0 {
        return Err(Win32Error::InvalidWindow(target_hwnd));
    }

    let raw_size = PixelSize::new_clamped(raw_w as u32, raw_h as u32).validate()?;
    dib.ensure_size(raw_size)?;
    dib.clear_zero();

    let raw_hwnd = hwnd_from_id(target_hwnd);
    let printed = unsafe {
        PrintWindow(
            raw_hwnd,
            dib.hdc(),
            PRINT_WINDOW_FLAGS(PW_RENDERFULLCONTENT_FLAG),
        )
    };
    if !printed.as_bool() {
        if let Some(win_dc) = WindowDcGuard::acquire(raw_hwnd) {
            let _ = unsafe {
                BitBlt(
                    dib.hdc(),
                    0,
                    0,
                    raw_size.width as i32,
                    raw_size.height as i32,
                    win_dc.hdc(),
                    0,
                    0,
                    SRCCOPY,
                )
            };
        }
    }
    unsafe {
        let _ = GdiFlush();
    }

    let clipped = vis_rect
        .intersect(&raw_rect)
        .filter(|rc| rc.width() > 0 && rc.height() > 0)
        .unwrap_or(raw_rect);

    if clipped == raw_rect {
        return d3d_ctx.create_texture_from_bgra_bytes(raw_size, dib.as_bytes());
    }

    let sub_x = (clipped.left - raw_rect.left).max(0) as usize;
    let sub_y = (clipped.top - raw_rect.top).max(0) as usize;
    let sub_w = (clipped.width() as usize).min((raw_size.width as usize).saturating_sub(sub_x));
    let sub_h = (clipped.height() as usize).min((raw_size.height as usize).saturating_sub(sub_y));
    if sub_w == 0 || sub_h == 0 {
        return d3d_ctx.create_texture_from_bgra_bytes(raw_size, dib.as_bytes());
    }

    let sub_size = PixelSize {
        width: sub_w as u32,
        height: sub_h as u32,
    }
    .validate()?;
    let src_stride = dib.stride_bytes();
    let dst_row_bytes = sub_w * 4;
    let mut cropped = vec![0u8; sub_h * dst_row_bytes];
    let src_bytes = dib.as_bytes();

    for row in 0..sub_h {
        let src_start = (sub_y + row) * src_stride + sub_x * 4;
        let dst_start = row * dst_row_bytes;
        cropped[dst_start..dst_start + dst_row_bytes]
            .copy_from_slice(&src_bytes[src_start..src_start + dst_row_bytes]);
    }

    d3d_ctx.create_texture_from_bgra_bytes(sub_size, &cropped)
}

fn ensure_distinct_surfaces(src: &GpuTextureSurface, dst: &GpuTextureSurface) -> Win32Result<()> {
    if src.texture().as_raw() == dst.texture().as_raw() {
        return Err(CoreError::Validation {
            field: "d3d11.renderTarget",
            message: "源纹理与目标离屏渲染纹理不能为同一实例".to_string(),
        }
        .into());
    }
    Ok(())
}

fn compile_hlsl_stage(
    source_name: &str,
    hlsl_source: &str,
    entry_point: PCSTR,
    target_profile: PCSTR,
) -> Win32Result<ID3DBlob> {
    let mut source_name_c = Vec::with_capacity(source_name.len() + 1);
    for &b in source_name.as_bytes() {
        if b != 0 {
            source_name_c.push(b);
        }
    }
    source_name_c.push(0);

    let mut code_blob: Option<ID3DBlob> = None;
    let mut err_blob: Option<ID3DBlob> = None;

    let compile_res = unsafe {
        D3DCompile(
            hlsl_source.as_ptr().cast::<c_void>(),
            hlsl_source.len(),
            PCSTR(source_name_c.as_ptr()),
            None,
            None,
            entry_point,
            target_profile,
            D3DCOMPILE_OPTIMIZATION_LEVEL3,
            0,
            &mut code_blob,
            Some(&mut err_blob),
        )
    };

    if let Err(err) = compile_res {
        let detail = err_blob
            .as_ref()
            .map(decode_d3d_blob_utf8)
            .filter(|msg| !msg.is_empty())
            .unwrap_or_else(|| err.to_string());
        return Err(CoreError::Validation {
            field: "d3d11.hlslCompile",
            message: format!("HLSL 着色器编译失败 ({source_name}): {detail}"),
        }
        .into());
    }

    let Some(blob) = code_blob else {
        let detail = err_blob
            .as_ref()
            .map(decode_d3d_blob_utf8)
            .filter(|msg| !msg.is_empty())
            .unwrap_or_else(|| "D3DCompile returned null bytecode blob".to_string());
        return Err(CoreError::Validation {
            field: "d3d11.hlslCompile",
            message: format!("HLSL 着色器编译失败 ({source_name}): {detail}"),
        }
        .into());
    };

    Ok(blob)
}

fn blob_as_bytes(blob: &ID3DBlob) -> &[u8] {
    let ptr = unsafe { blob.GetBufferPointer() } as *const u8;
    let len = unsafe { blob.GetBufferSize() };
    if ptr.is_null() || len == 0 {
        &[]
    } else {
        unsafe { slice::from_raw_parts(ptr, len) }
    }
}

fn decode_d3d_blob_utf8(blob: &ID3DBlob) -> String {
    let raw = blob_as_bytes(blob);
    let trimmed = match raw.iter().position(|&b| b == 0) {
        Some(nul_pos) => &raw[..nul_pos],
        None => raw,
    };
    String::from_utf8_lossy(trimmed).trim().to_string()
}

fn create_constant_buffer(device: &ID3D11Device, byte_width: u32) -> Win32Result<ID3D11Buffer> {
    let aligned_width = byte_width.max(16).div_ceil(16) * 16;
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: aligned_width,
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
        StructureByteStride: 0,
    };

    let mut buf_opt: Option<ID3D11Buffer> = None;
    unsafe { device.CreateBuffer(&desc, None, Some(&mut buf_opt)) }.map_err(|source| {
        Win32Error::WinApi {
            context: "ID3D11Device::CreateBuffer(cbuffer)",
            source,
        }
    })?;
    buf_opt.ok_or_else(|| Win32Error::WinApi {
        context: "ID3D11Device::CreateBuffer(cbuffer_null)",
        source: WinError::from_hresult(E_POINTER),
    })
}

fn create_no_cull_rasterizer(device: &ID3D11Device) -> Win32Result<ID3D11RasterizerState> {
    let desc = D3D11_RASTERIZER_DESC {
        FillMode: D3D11_FILL_SOLID,
        CullMode: D3D11_CULL_NONE,
        FrontCounterClockwise: BOOL(0),
        DepthBias: 0,
        DepthBiasClamp: 0.0,
        SlopeScaledDepthBias: 0.0,
        DepthClipEnable: BOOL(1),
        ScissorEnable: BOOL(0),
        MultisampleEnable: BOOL(0),
        AntialiasedLineEnable: BOOL(0),
    };

    let mut state_opt: Option<ID3D11RasterizerState> = None;
    unsafe { device.CreateRasterizerState(&desc, Some(&mut state_opt)) }.map_err(|source| {
        Win32Error::WinApi {
            context: "ID3D11Device::CreateRasterizerState",
            source,
        }
    })?;
    state_opt.ok_or_else(|| Win32Error::WinApi {
        context: "ID3D11Device::CreateRasterizerState(null)",
        source: WinError::from_hresult(E_POINTER),
    })
}

fn sanitize_blur_radius(radius: f32) -> f32 {
    if radius.is_finite() {
        radius.clamp(
            lumapane_core::GLASS_BLUR_MIN_PX,
            lumapane_core::GLASS_BLUR_MAX_PX,
        )
    } else {
        18.0
    }
}

fn sanitize_unit_opacity(opacity: f32, fallback: f32) -> f32 {
    if opacity.is_finite() {
        opacity.clamp(0.02, 1.0)
    } else {
        fallback
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn average_luminance_normalizes_opaque_gdi_zero_alpha_and_premultiplied_pixels() {
        let gdi_white = [255_u8, 255, 255, 0];
        assert!((compute_average_luminance_bgra(&gdi_white) - 1.0).abs() < 0.01);

        let dark_slate = [0x1B_u8, 0x18, 0x18, 0xFF];
        assert!(compute_average_luminance_bgra(&dark_slate) < NATIVE_DARK_LUMA_EXEMPT_THRESHOLD);

        let premul_half_white = [128_u8, 128, 128, 128];
        assert!(compute_average_luminance_bgra(&premul_half_white) > 0.95);
    }
}
