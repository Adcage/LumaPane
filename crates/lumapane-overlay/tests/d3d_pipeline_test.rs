use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, Once};
use std::thread;
use std::time::{Duration, Instant};

use lumapane_core::{CoreError, HwndId, RectI32};
use lumapane_overlay::d2d::PixelSize;
use lumapane_overlay::d3d_pipeline::{
    decode_adapter_description, D3d11Context, FilterOverlaySurface, GpuTextureSurface,
    WgcWindowCaptureSession, FILTER_OVERLAY_CLASS_NAME,
};
use lumapane_win32::{
    get_window_class_name, get_window_rect_raw, id_from_hwnd, is_eligible_target_window,
    is_eligible_target_window_with_pid_policy, Win32Error, LUMAPANE_OVERLAY_CLASS_PREFIX,
};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BLEND_DESC, D3D11_FILTER_MIN_MAG_MIP_LINEAR, D3D11_FILTER_MIN_MAG_MIP_POINT,
    D3D11_SAMPLER_DESC, D3D11_TEXTURE_ADDRESS_CLAMP,
};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateSolidBrush, DeleteObject, EndPaint, FillRect, InvalidateRect, UpdateWindow,
    HGDIOBJ, PAINTSTRUCT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetGuiResources, GR_GDIOBJECTS, GR_USEROBJECTS,
};
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, GetWindow,
    GetWindowDisplayAffinity, GetWindowLongPtrW, IsWindow, IsWindowVisible, PeekMessageW,
    RegisterClassW, SendMessageW, SetWindowPos, ShowWindow, TranslateMessage, UnregisterClassW,
    CS_HREDRAW, CS_VREDRAW, GWL_EXSTYLE, GW_HWNDNEXT, HTTRANSPARENT, HWND_TOPMOST, MA_NOACTIVATE,
    MSG, PM_REMOVE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW,
    SW_SHOWNOACTIVATE, WDA_EXCLUDEFROMCAPTURE, WDA_NONE, WINDOW_EX_STYLE, WM_ERASEBKGND,
    WM_MOUSEACTIVATE,
    WM_NCACTIVATE, WM_NCHITTEST, WM_PAINT, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
    WS_OVERLAPPEDWINDOW, WS_POPUP,
};

static DPI_INIT: Once = Once::new();
static TEST_CLASS_SEQ: AtomicU64 = AtomicU64::new(1);
static WIN32_PIPELINE_TEST_LOCK: Mutex<()> = Mutex::new(());

/// Solid `#2563EB` (`R = 0x25, G = 0x63, B = 0xEB`) in Win32 `0x00BBGGRR` `COLORREF` layout.
const PAINTED_WINDOW_COLORREF: COLORREF = COLORREF(0x00EB_6325);
const PAINTED_EXPECTED_R: u8 = 0x25;
const PAINTED_EXPECTED_G: u8 = 0x63;
const PAINTED_EXPECTED_B: u8 = 0xEB;

fn ensure_dpi_aware() {
    DPI_INIT.call_once(|| unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    });
}

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn pump_messages() {
    unsafe {
        let mut msg = MSG::default();
        while PeekMessageW(&mut msg, HWND::default(), 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

/// Returns the first visible window below `upper` in Win32 Z-order (skipping hidden OS `IME` /
/// `MSCTFIME UI` helper windows that Windows attaches to GUI threads).
fn next_visible_window_below(upper: HWND) -> Option<HWND> {
    let mut current = upper;
    for _ in 0..128 {
        let next = unsafe { GetWindow(current, GW_HWNDNEXT) }.ok()?;
        if next.0.is_null() {
            return None;
        }
        if unsafe { IsWindowVisible(next) }.as_bool() {
            return Some(next);
        }
        current = next;
    }
    None
}

unsafe extern "system" fn solid_paint_test_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
            if !hdc.is_invalid() && !hdc.0.is_null() {
                let mut client_rc = RECT::default();
                let _ = unsafe { GetClientRect(hwnd, &mut client_rc) };
                let brush = unsafe { CreateSolidBrush(PAINTED_WINDOW_COLORREF) };
                if !brush.is_invalid() && !brush.0.is_null() {
                    let _ = unsafe { FillRect(hdc, &client_rc, brush) };
                    let _ = unsafe { DeleteObject(HGDIOBJ(brush.0)) };
                }
            }
            let _ = unsafe { EndPaint(hwnd, &ps) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

struct PaintedTestWindow {
    hwnd: HWND,
    class_wide: Vec<u16>,
    hinstance: HINSTANCE,
}

impl PaintedTestWindow {
    fn create_popup(bounds: RectI32, title: &str) -> Self {
        Self::create_with_styles(bounds, title, WS_POPUP, WINDOW_EX_STYLE(0))
    }

    fn create_overlapped(bounds: RectI32, title: &str) -> Self {
        Self::create_with_styles(bounds, title, WS_OVERLAPPEDWINDOW, WINDOW_EX_STYLE(0))
    }

    fn create_with_styles(
        bounds: RectI32,
        title: &str,
        style: windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE,
        ex_style: WINDOW_EX_STYLE,
    ) -> Self {
        ensure_dpi_aware();
        let seq = TEST_CLASS_SEQ.fetch_add(1, Ordering::Relaxed);
        let class_name = format!("D3dPipelineTargetTest_{}_{}", std::process::id(), seq);
        let class_wide = to_wide_null(&class_name);
        let title_wide = to_wide_null(title);

        let hinstance = unsafe {
            let module = GetModuleHandleW(PCWSTR::null()).expect("GetModuleHandleW failed");
            HINSTANCE(module.0)
        };

        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(solid_paint_test_wnd_proc),
            hInstance: hinstance,
            lpszClassName: PCWSTR(class_wide.as_ptr()),
            ..Default::default()
        };

        let atom = unsafe { RegisterClassW(&wc) };
        assert_ne!(atom, 0, "RegisterClassW failed for {class_name}");

        let hwnd = unsafe {
            CreateWindowExW(
                ex_style,
                PCWSTR(class_wide.as_ptr()),
                PCWSTR(title_wide.as_ptr()),
                style,
                bounds.left,
                bounds.top,
                bounds.width(),
                bounds.height(),
                HWND::default(),
                None,
                hinstance,
                None,
            )
            .expect("CreateWindowExW failed")
        };

        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            let _ = InvalidateRect(hwnd, None, true);
            let _ = UpdateWindow(hwnd);
        }
        pump_messages();

        Self {
            hwnd,
            class_wide,
            hinstance,
        }
    }

    fn id(&self) -> HwndId {
        id_from_hwnd(self.hwnd)
    }

    fn resize_and_repaint(&self, bounds: RectI32) {
        unsafe {
            SetWindowPos(
                self.hwnd,
                HWND::default(),
                bounds.left,
                bounds.top,
                bounds.width(),
                bounds.height(),
                SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            )
            .expect("SetWindowPos(resize_and_repaint) failed");
            let _ = InvalidateRect(self.hwnd, None, true);
            let _ = UpdateWindow(self.hwnd);
        }
        pump_messages();
    }
}

impl Drop for PaintedTestWindow {
    fn drop(&mut self) {
        unsafe {
            if IsWindow(self.hwnd).as_bool() {
                let _ = DestroyWindow(self.hwnd);
            }
            let _ = UnregisterClassW(PCWSTR(self.class_wide.as_ptr()), self.hinstance);
        }
        pump_messages();
    }
}

#[test]
fn adapter_description_decoding_and_bgra_upload_validation_handle_edge_cases() {
    let mut raw_desc = [0u16; 128];
    let sample: Vec<u16> = "  NVIDIA GeForce RTX 4080  ".encode_utf16().collect();
    raw_desc[..sample.len()].copy_from_slice(&sample);
    raw_desc[sample.len()] = 0;
    raw_desc[sample.len() + 1] = b'X' as u16;
    assert_eq!(
        decode_adapter_description(&raw_desc),
        "NVIDIA GeForce RTX 4080"
    );

    let all_nul = [0u16; 128];
    assert_eq!(decode_adapter_description(&all_nul), "Direct3D 11 Adapter");

    let mut whitespace_only = [0u16; 16];
    for (idx, ch) in "   \t  ".encode_utf16().enumerate() {
        whitespace_only[idx] = ch;
    }
    assert_eq!(
        decode_adapter_description(&whitespace_only),
        "Direct3D 11 Adapter"
    );

    let warp_ctx = D3d11Context::new_warp_for_test().expect("WARP D3d11Context should initialize");
    let bad_len_err = warp_ctx
        .create_texture_from_bgra_bytes(
            PixelSize {
                width: 4,
                height: 4,
            },
            &[0u8; 15],
        )
        .expect_err("mismatched BGRA buffer byte length must fail validation");
    assert!(matches!(
        bad_len_err,
        Win32Error::Core(CoreError::Validation { .. })
    ));

    let zero_size_err = GpuTextureSurface::new(
        &warp_ctx,
        PixelSize {
            width: 0,
            height: 8,
        },
    )
    .expect_err("zero-width texture surface must fail validation");
    assert!(matches!(
        zero_size_err,
        Win32Error::Core(CoreError::Validation { .. })
    ));
}

#[test]
fn d3d11_context_hardware_and_warp_adapter_info_and_offscreen_texture_roundtrip() {
    let hw_ctx = D3d11Context::new().expect("D3d11Context::new should initialize");
    let warp_ctx =
        D3d11Context::new_warp_for_test().expect("D3d11Context::new_warp_for_test should succeed");

    assert!(hw_ctx.adapter_info().d3d11_supported);
    assert!(!hw_ctx.adapter_info().name.is_empty());

    assert!(warp_ctx.is_warp_fallback());
    assert!(warp_ctx.adapter_info().d3d11_supported);
    assert!(!warp_ctx.adapter_info().name.is_empty());

    // Validate common reusable D3D11 sampler and blend state descriptors.
    unsafe {
        let mut linear_desc = D3D11_SAMPLER_DESC::default();
        hw_ctx.linear_clamp_sampler().GetDesc(&mut linear_desc);
        assert_eq!(linear_desc.Filter, D3D11_FILTER_MIN_MAG_MIP_LINEAR);
        assert_eq!(linear_desc.AddressU, D3D11_TEXTURE_ADDRESS_CLAMP);
        assert_eq!(linear_desc.AddressV, D3D11_TEXTURE_ADDRESS_CLAMP);

        let mut point_desc = D3D11_SAMPLER_DESC::default();
        hw_ctx.point_clamp_sampler().GetDesc(&mut point_desc);
        assert_eq!(point_desc.Filter, D3D11_FILTER_MIN_MAG_MIP_POINT);

        let mut premul_blend = D3D11_BLEND_DESC::default();
        hw_ctx
            .premultiplied_alpha_blend_state()
            .GetDesc(&mut premul_blend);
        assert!(premul_blend.RenderTarget[0].BlendEnable.as_bool());

        let mut opaque_blend = D3D11_BLEND_DESC::default();
        hw_ctx.opaque_blend_state().GetDesc(&mut opaque_blend);
        assert!(!opaque_blend.RenderTarget[0].BlendEnable.as_bool());
    }

    // Exercise odd non-power-of-two texture dimensions on both hardware and WARP contexts
    // to verify RowPitch stride handling during staging readback.
    for ctx in [&hw_ctx, &warp_ctx] {
        let clear_size = PixelSize {
            width: 13,
            height: 7,
        };
        let offscreen =
            GpuTextureSurface::new(ctx, clear_size).expect("offscreen GpuTextureSurface");
        assert_eq!(offscreen.size(), clear_size);

        let clear_rgba = [64.0 / 255.0, 128.0 / 255.0, 191.0 / 255.0, 180.0 / 255.0];
        unsafe {
            ctx.device_context()
                .ClearRenderTargetView(offscreen.rtv(), &clear_rgba);
        }

        let readback = ctx
            .readback_texture_bgra(offscreen.texture())
            .expect("readback_texture_bgra after ClearRenderTargetView");
        assert_eq!(
            readback.len(),
            (clear_size.width * clear_size.height * 4) as usize
        );

        for px in readback.as_chunks::<4>().0 {
            assert!((i16::from(px[0]) - 191).abs() <= 1, "B mismatch: {:?}", px);
            assert!((i16::from(px[1]) - 128).abs() <= 1, "G mismatch: {:?}", px);
            assert!((i16::from(px[2]) - 64).abs() <= 1, "R mismatch: {:?}", px);
            assert!((i16::from(px[3]) - 180).abs() <= 1, "A mismatch: {:?}", px);
        }

        // Exact CPU upload -> GPU VRAM -> staging readback byte-for-byte check.
        let upload_size = PixelSize {
            width: 17,
            height: 9,
        };
        let mut expected_bgra =
            Vec::with_capacity((upload_size.width * upload_size.height * 4) as usize);
        for y in 0..upload_size.height {
            for x in 0..upload_size.width {
                expected_bgra.push(((x * 13 + y * 7) & 0xFF) as u8);
                expected_bgra.push(((x * 29 + y * 3) & 0xFF) as u8);
                expected_bgra.push(((x * 5 + y * 19) & 0xFF) as u8);
                expected_bgra.push(255);
            }
        }

        let uploaded = ctx
            .create_texture_from_bgra_bytes(upload_size, &expected_bgra)
            .expect("create_texture_from_bgra_bytes");
        let uploaded_readback = ctx
            .readback_texture_bgra(uploaded.texture())
            .expect("readback uploaded texture");
        assert_eq!(uploaded_readback, expected_bgra);
    }
}

#[test]
fn filter_overlay_surface_dcomp_lifecycle_styles_affinity_resize_and_teardown() {
    let _guard = WIN32_PIPELINE_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());

    let d3d_ctx = D3d11Context::new().expect("D3d11Context::new");
    let target = PaintedTestWindow::create_overlapped(
        RectI32::new(120, 120, 440, 340),
        "Filter Overlay Target",
    );

    let initial_size = PixelSize::new_clamped(320, 220);
    let mut surface =
        FilterOverlaySurface::create(&d3d_ctx, initial_size).expect("FilterOverlaySurface::create");
    let overlay_hwnd = surface.hwnd();
    let overlay_id = surface.hwnd_id();

    let class_name = get_window_class_name(overlay_id);
    assert_eq!(class_name, FILTER_OVERLAY_CLASS_NAME);
    assert!(class_name.starts_with(LUMAPANE_OVERLAY_CLASS_PREFIX));
    assert!(!is_eligible_target_window(overlay_id, std::process::id()));
    assert!(!is_eligible_target_window_with_pid_policy(overlay_id, None));

    let ex_bits = unsafe { GetWindowLongPtrW(overlay_hwnd, GWL_EXSTYLE) } as u32;
    let required_ex = (WS_EX_NOREDIRECTIONBITMAP
        | WS_EX_TRANSPARENT
        | WS_EX_NOACTIVATE
        | WS_EX_TOOLWINDOW
        | WS_EX_LAYERED)
        .0;
    assert_eq!(
        ex_bits & required_ex,
        required_ex,
        "FilterOverlaySurface missing required extended styles: 0x{ex_bits:08X}"
    );

    let mut affinity = 0u32;
    unsafe { GetWindowDisplayAffinity(overlay_hwnd, &mut affinity) }
        .expect("GetWindowDisplayAffinity");
    assert_eq!(affinity, WDA_NONE.0);

    surface
        .set_exclude_from_capture(true)
        .expect("enable WDA_EXCLUDEFROMCAPTURE");
    unsafe { GetWindowDisplayAffinity(overlay_hwnd, &mut affinity) }
        .expect("GetWindowDisplayAffinity after exclude");
    assert_eq!(affinity, WDA_EXCLUDEFROMCAPTURE.0);

    surface
        .set_exclude_from_capture(false)
        .expect("restore WDA_NONE");
    unsafe { GetWindowDisplayAffinity(overlay_hwnd, &mut affinity) }
        .expect("GetWindowDisplayAffinity after allow capture");
    assert_eq!(affinity, WDA_NONE.0);

    let ma_res = unsafe { SendMessageW(overlay_hwnd, WM_MOUSEACTIVATE, WPARAM(0), LPARAM(0)) };
    assert_eq!(ma_res, LRESULT(MA_NOACTIVATE as isize));

    let hit_res = unsafe { SendMessageW(overlay_hwnd, WM_NCHITTEST, WPARAM(0), LPARAM(0)) };
    assert_eq!(hit_res, LRESULT(HTTRANSPARENT as isize));

    let nc_res = unsafe { SendMessageW(overlay_hwnd, WM_NCACTIVATE, WPARAM(0), LPARAM(0)) };
    assert_eq!(nc_res, LRESULT(1));

    // Position directly above non-topmost target with matching initial dimensions (no ResizeBuffers).
    let bounds_1 = RectI32::new(120, 120, 440, 340);
    let resized_initial = surface
        .sync_geometry_above_target(&d3d_ctx, target.id(), bounds_1, false)
        .expect("initial sync_geometry_above_target");
    assert!(!resized_initial);
    assert_eq!(surface.size_px(), initial_size);
    assert!(unsafe { IsWindowVisible(overlay_hwnd) }.as_bool());
    assert_eq!(
        get_window_rect_raw(overlay_id).expect("overlay rect"),
        bounds_1
    );

    assert_eq!(
        next_visible_window_below(overlay_hwnd),
        Some(target.hwnd),
        "FilterOverlaySurface must sit immediately above target_hwnd in visible Z-order"
    );

    // Render translucent frame and present to DirectComposition swapchain.
    let mut observed_size = None;
    surface
        .render_frame(&d3d_ctx, [0.04, 0.08, 0.16, 0.35], |_ctx, _rtv, size| {
            observed_size = Some(size);
            Ok(())
        })
        .expect("render_frame initial");
    assert_eq!(observed_size, Some(initial_size));

    // Pure translation without size change must NOT trigger ResizeBuffers.
    let translated_bounds = RectI32::new(160, 150, 480, 370);
    let resized_on_move = surface
        .sync_geometry_above_target(&d3d_ctx, target.id(), translated_bounds, false)
        .expect("sync_geometry_above_target on pure translation");
    assert!(!resized_on_move);
    assert_eq!(
        get_window_rect_raw(overlay_id).expect("translated rect"),
        translated_bounds
    );

    // Resize target bounds -> exercises RTV release, ResizeBuffers, RTV recreation, and re-render.
    let resized_bounds = RectI32::new(160, 150, 580, 460);
    target.resize_and_repaint(resized_bounds);
    let did_resize = surface
        .sync_geometry_above_target(&d3d_ctx, target.id(), resized_bounds, false)
        .expect("sync_geometry_above_target on resize");
    assert!(did_resize);
    assert_eq!(
        surface.size_px(),
        PixelSize {
            width: 420,
            height: 310,
        }
    );

    surface
        .render_frame(&d3d_ctx, [0.10, 0.12, 0.15, 0.50], |_ctx, _rtv, size| {
            assert_eq!(size.width, 420);
            assert_eq!(size.height, 310);
            Ok(())
        })
        .expect("render_frame after ResizeBuffers");

    // Regression: when render_frame clears the backbuffer RTV and draw_pass returns Err (skipping
    // Present), deferred D3D11 immediate-context references must be flushed before ResizeBuffers
    // so subsequent swapchain resizing succeeds without DXGI_ERROR_INVALID_CALL.
    let aborted_render =
        surface.render_frame(&d3d_ctx, [0.25, 0.15, 0.05, 0.75], |ctx, rtv, _size| {
            unsafe {
                ctx.OMSetBlendState(d3d_ctx.premultiplied_alpha_blend_state(), None, u32::MAX);
                ctx.ClearRenderTargetView(rtv, &[0.30, 0.20, 0.10, 0.80]);
            }
            Err(CoreError::Validation {
                field: "overlay.drawPass",
                message: "simulated draw_pass error skipping Present".to_string(),
            }
            .into())
        });
    assert!(aborted_render.is_err());

    let post_abort_bounds = RectI32::new(160, 150, 600, 480); // 440 x 330
    target.resize_and_repaint(post_abort_bounds);
    let did_resize_after_abort = surface
        .sync_geometry_above_target(&d3d_ctx, target.id(), post_abort_bounds, false)
        .expect("ResizeBuffers after aborted render_frame must not hit DXGI_ERROR_INVALID_CALL");
    assert!(did_resize_after_abort);
    assert_eq!(
        surface.size_px(),
        PixelSize {
            width: 440,
            height: 330,
        }
    );

    surface
        .render_frame(&d3d_ctx, [0.05, 0.20, 0.10, 0.40], |_ctx, _rtv, size| {
            assert_eq!(
                size,
                PixelSize {
                    width: 440,
                    height: 330,
                }
            );
            Ok(())
        })
        .expect("render_frame recovery after aborted-frame ResizeBuffers");

    // Verify topmost Z-band promotion, sandwiching between two topmost windows, and demotion back
    // to non-topmost. (Create topmost windows with WS_EX_TOPMOST so background test runners do not
    // hit Windows foreground lock on non-topmost -> topmost promotion.)
    let topmost_bounds = RectI32::new(160, 150, 580, 460);
    let topmost_target = PaintedTestWindow::create_with_styles(
        topmost_bounds,
        "Topmost Filter Target",
        WS_OVERLAPPEDWINDOW,
        WS_EX_TOPMOST,
    );
    let higher_topmost = PaintedTestWindow::create_with_styles(
        RectI32::new(200, 180, 500, 380),
        "Higher Topmost Window",
        WS_OVERLAPPEDWINDOW,
        WS_EX_TOPMOST,
    );
    unsafe {
        SetWindowPos(
            higher_topmost.hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        )
        .expect("place higher_topmost at top");
        SetWindowPos(
            topmost_target.hwnd,
            higher_topmost.hwnd,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        )
        .expect("place topmost_target directly below higher_topmost");
    }
    pump_messages();

    surface
        .sync_geometry_above_target(&d3d_ctx, topmost_target.id(), topmost_bounds, true)
        .expect("sync_geometry_above_target topmost");
    let topmost_ex = unsafe { GetWindowLongPtrW(overlay_hwnd, GWL_EXSTYLE) } as u32;
    assert_ne!(topmost_ex & WS_EX_TOPMOST.0, 0);
    assert_eq!(
        next_visible_window_below(higher_topmost.hwnd),
        Some(overlay_hwnd),
        "FilterOverlaySurface must sit below higher_topmost"
    );
    assert_eq!(
        next_visible_window_below(overlay_hwnd),
        Some(topmost_target.hwnd),
        "Topmost FilterOverlaySurface must sit directly above topmost_target"
    );

    // Demote back onto non-topmost target and confirm WS_EX_TOPMOST is cleared cleanly.
    surface
        .sync_geometry_above_target(&d3d_ctx, target.id(), resized_bounds, false)
        .expect("sync_geometry_above_target demote to non-topmost");
    let demoted_ex = unsafe { GetWindowLongPtrW(overlay_hwnd, GWL_EXSTYLE) } as u32;
    assert_eq!(demoted_ex & WS_EX_TOPMOST.0, 0);
    assert_eq!(
        next_visible_window_below(overlay_hwnd),
        Some(target.hwnd),
        "Demoted FilterOverlaySurface must sit directly above non-topmost target"
    );
    drop(higher_topmost);
    drop(topmost_target);

    surface.hide().expect("FilterOverlaySurface::hide");
    assert!(!unsafe { IsWindowVisible(overlay_hwnd) }.as_bool());

    drop(surface);
    pump_messages();
    assert!(
        !unsafe { IsWindow(overlay_hwnd) }.as_bool(),
        "FilterOverlaySurface Drop must destroy its owned HWND"
    );

    // Repeated create / resize / render / drop cycles must leave zero leaked HWNDs or runaway handles.
    let proc_handle = unsafe { GetCurrentProcess() };
    let baseline_user = unsafe { GetGuiResources(proc_handle, GR_USEROBJECTS) };
    let baseline_gdi = unsafe { GetGuiResources(proc_handle, GR_GDIOBJECTS) };

    for idx in 0..5u32 {
        let mut cycle_surface = FilterOverlaySurface::create(
            &d3d_ctx,
            PixelSize::new_clamped(200 + idx * 16, 140 + idx * 12),
        )
        .expect("cycle FilterOverlaySurface::create");
        let cycle_hwnd = cycle_surface.hwnd();

        let cycle_rect = RectI32::new(
            120,
            120,
            120 + (240 + idx * 16) as i32,
            120 + (180 + idx * 12) as i32,
        );
        cycle_surface
            .sync_geometry_above_target(&d3d_ctx, target.id(), cycle_rect, true)
            .expect("cycle sync_geometry_above_target");
        cycle_surface
            .render_frame(&d3d_ctx, [0.0, 0.0, 0.0, 0.0], |_ctx, _rtv, _sz| Ok(()))
            .expect("cycle render_frame");

        drop(cycle_surface);
        pump_messages();
        assert!(!unsafe { IsWindow(cycle_hwnd) }.as_bool());
    }

    let after_user = unsafe { GetGuiResources(proc_handle, GR_USEROBJECTS) };
    let after_gdi = unsafe { GetGuiResources(proc_handle, GR_GDIOBJECTS) };
    assert!(
        after_user <= baseline_user.saturating_add(4),
        "USER handle leak detected across FilterOverlaySurface cycles: before={baseline_user}, after={after_user}"
    );
    assert!(
        after_gdi <= baseline_gdi.saturating_add(4),
        "GDI handle leak detected across FilterOverlaySurface cycles: before={baseline_gdi}, after={after_gdi}"
    );
}

#[test]
fn wgc_window_capture_session_live_gpu_zero_copy_cache_resize_and_close_teardown() {
    let _guard = WIN32_PIPELINE_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());

    let d3d_ctx = D3d11Context::new().expect("D3d11Context::new");

    // Invalid HWND must always fail cleanly with Win32Error::InvalidWindow.
    let invalid_err = match WgcWindowCaptureSession::start(&d3d_ctx, HwndId::from_raw(0)) {
        Ok(_) => panic!("null HWND must not start a WGC capture session"),
        Err(err) => err,
    };
    assert!(matches!(invalid_err, Win32Error::InvalidWindow(_)));

    if !d3d_ctx.adapter_info().wgc_supported {
        return;
    }

    let initial_bounds = RectI32::new(140, 140, 380, 320); // 240 x 180 solid #2563EB popup
    let painted_window =
        PaintedTestWindow::create_popup(initial_bounds, "WGC Live Solid Blue Target");
    let _ = unsafe { DwmFlush() };
    pump_messages();

    let mut session = WgcWindowCaptureSession::start(&d3d_ctx, painted_window.id())
        .expect("WgcWindowCaptureSession::start");
    assert_eq!(session.target_hwnd(), painted_window.id());

    let deadline = Instant::now() + Duration::from_millis(500);
    let mut captured_ok = false;
    while Instant::now() < deadline {
        unsafe {
            let _ = InvalidateRect(painted_window.hwnd, None, false);
            let _ = UpdateWindow(painted_window.hwnd);
        }
        pump_messages();

        if session
            .poll_latest_gpu_srv(&d3d_ctx)
            .expect("poll_latest_gpu_srv")
            .is_some()
        {
            captured_ok = true;
            break;
        }
        thread::sleep(Duration::from_millis(12));
    }

    assert!(
        captured_ok,
        "WgcWindowCaptureSession failed to capture initial GPU frame within 500ms"
    );
    assert!(session.captured_frame_count() >= 1);

    let cached_surface = session
        .cached_surface()
        .expect("GPU-resident cached_surface must be populated");
    let tex_size = cached_surface.size();
    assert_eq!(tex_size.width, 240);
    assert_eq!(tex_size.height, 180);

    let bgra = d3d_ctx
        .readback_texture_bgra(cached_surface.texture())
        .expect("readback captured GPU texture");
    let center_offset =
        ((tex_size.height / 2) * tex_size.width + (tex_size.width / 2)) as usize * 4;
    let center_px = &bgra[center_offset..center_offset + 4];
    assert!(
        (i16::from(center_px[0]) - i16::from(PAINTED_EXPECTED_B)).abs() <= 16
            && (i16::from(center_px[1]) - i16::from(PAINTED_EXPECTED_G)).abs() <= 16
            && (i16::from(center_px[2]) - i16::from(PAINTED_EXPECTED_R)).abs() <= 16
            && center_px[3] >= 250,
        "Center captured pixel BGRA {:?} did not match painted #2563EB",
        center_px
    );

    // Static window with no repaint must continue returning the GPU-resident cached SRV.
    assert!(
        session
            .poll_latest_gpu_srv(&d3d_ctx)
            .expect("poll static cached SRV")
            .is_some(),
        "GPU-resident texture cache must remain valid when static window emits no new WGC frame"
    );

    // Resize the live target window and confirm WGC Recreate updates the cached GPU texture size.
    let resized_bounds = RectI32::new(140, 140, 440, 350); // 300 x 210
    painted_window.resize_and_repaint(resized_bounds);
    let _ = unsafe { DwmFlush() };

    let resize_deadline = Instant::now() + Duration::from_millis(500);
    let mut observed_resized_gpu_tex = false;
    while Instant::now() < resize_deadline {
        unsafe {
            let _ = InvalidateRect(painted_window.hwnd, None, false);
            let _ = UpdateWindow(painted_window.hwnd);
        }
        pump_messages();
        let _ = session
            .poll_latest_gpu_srv(&d3d_ctx)
            .expect("poll after resize");
        if let Some(surf) = session.cached_surface() {
            if surf.size()
                == (PixelSize {
                    width: 300,
                    height: 210,
                })
            {
                observed_resized_gpu_tex = true;
                break;
            }
        }
        thread::sleep(Duration::from_millis(12));
    }
    assert!(
        observed_resized_gpu_tex,
        "WgcWindowCaptureSession should resize GPU cache to 300x210 after target window resize"
    );

    // Explicit drop runs IClosable::Close() on session and frame_pool; re-attaching a fresh session must succeed.
    drop(session);
    pump_messages();

    let second_session = WgcWindowCaptureSession::start(&d3d_ctx, painted_window.id())
        .expect("re-opening WgcWindowCaptureSession after Drop must succeed cleanly");
    drop(second_session);
}
