use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex, Once};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use lumapane_core::{
    AppConfig, BatchMacroAction, FiltersConfig, HwndId, PaperPreset, RecoveryLedgerStore, RectI32,
    SpotlightScope, SpotlightShape, WindowAction, WindowFilterToggleKind, WindowShaderEffects,
};
use lumapane_overlay::acrylic::AcrylicBackdropManager;
use lumapane_overlay::d2d::{D2dContext, PixelSize};
use lumapane_overlay::d3d_pipeline::{D3d11Context, GpuTextureSurface, FILTER_OVERLAY_CLASS_NAME};
use lumapane_overlay::filter_overlay::{
    compute_average_luminance_bgra, D3dShaderProgram, FilterOverlayManager,
    NATIVE_DARK_LUMA_EXEMPT_THRESHOLD,
};
use lumapane_overlay::manager::OverlayManager;
use lumapane_overlay::pip::PIP_HOST_CLASS_NAME;
use lumapane_overlay::spotlight::{
    render_spotlight_surface_for_test, SpotlightManager, SpotlightRenderSpec,
};
use lumapane_win32::{
    get_extended_frame_bounds, get_window_class_name, get_window_rect_raw, hwnd_from_id,
    id_from_hwnd, is_valid_window, is_window_visible, percent_to_alpha, KernelHandle,
    KernelSpawnOptions, OverlayController, ToggleOrSet, WindowStateRegistry,
};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{BOOL, COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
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
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, EnumWindows, GetClientRect,
    GetLayeredWindowAttributes, GetMessageW, GetWindow, GetWindowDisplayAffinity,
    GetWindowLongPtrW, GetWindowThreadProcessId, IsWindow, IsWindowVisible, PeekMessageW,
    PostMessageW, PostQuitMessage, RegisterClassW, ShowWindow, TranslateMessage, UnregisterClassW,
    CS_HREDRAW, CS_VREDRAW, GWL_EXSTYLE, GW_HWNDNEXT, LAYERED_WINDOW_ATTRIBUTES_FLAGS, LWA_ALPHA,
    MSG, PM_REMOVE, SW_SHOWNOACTIVATE, WDA_EXCLUDEFROMCAPTURE, WDA_NONE, WINDOW_EX_STYLE, WM_APP,
    WM_ERASEBKGND, WM_NCDESTROY, WM_PAINT, WNDCLASSW, WS_EX_LAYERED, WS_EX_TOPMOST,
    WS_OVERLAPPEDWINDOW, WS_POPUP,
};

const ACRYLIC_BACKDROP_CLASS_NAME: &str = "LumaPane.AcrylicBackdrop";
const SPOTLIGHT_OVERLAY_CLASS_NAME: &str = "LumaPane.Spotlight";

static DPI_INIT: Once = Once::new();
static TEST_CLASS_SEQ: AtomicU64 = AtomicU64::new(1);
static TEMP_DIR_SEQ: AtomicU64 = AtomicU64::new(1);
static SHADER_MANAGER_TEST_LOCK: Mutex<()> = Mutex::new(());

const WM_TEST_DESTROY: u32 = WM_APP + 210;

fn ensure_dpi_aware() {
    DPI_INIT.call_once(|| unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    });
}

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn pump_thread_messages() {
    unsafe {
        let mut msg = MSG::default();
        while PeekMessageW(&mut msg, HWND::default(), 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

fn pixel_bgra(buf: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let idx = ((y * width + x) * 4) as usize;
    [buf[idx], buf[idx + 1], buf[idx + 2], buf[idx + 3]]
}

fn srgb_luminance(bgra: [u8; 4]) -> f32 {
    let b = f32::from(bgra[0]) / 255.0;
    let g = f32::from(bgra[1]) / 255.0;
    let r = f32::from(bgra[2]) / 255.0;
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

/// Builds a `128x64` synthetic BGRA test surface containing four distinct regions:
/// - Top-left (`0..64, 0..32`): `#FFFFFF` pure white flat UI background;
/// - Top-right (`64..128, 0..32`): `#FFFFFF` UI background with `#111111` sharp black text bars
///   (including a 3px stroke at `x = 80..83`, a 1px stroke at `x = 96`, and a legacy GDI `A = 0`
///   stroke row at `y = 24`);
/// - Bottom-left (`0..64, 32..64`): `#E11D48` high-saturation crimson red image block;
/// - Bottom-right (`64..128, 32..64`): `#10B981` high-saturation emerald green image block.
fn build_four_quadrant_synthetic_bgra() -> (PixelSize, Vec<u8>) {
    let size = PixelSize {
        width: 128,
        height: 64,
    };
    let mut data = vec![0u8; (size.width * size.height * 4) as usize];

    for y in 0..size.height {
        for x in 0..size.width {
            let (r, g, b, a) = if y < 32 && x < 64 {
                (0xFF, 0xFF, 0xFF, 0xFF)
            } else if y < 32 {
                let in_vertical_3px = (80..83).contains(&x) && (6..26).contains(&y);
                let in_vertical_1px = x == 96 && (6..26).contains(&y);
                let in_horizontal_bar = (74..112).contains(&x) && (14..16).contains(&y);
                let in_gdi_zero_alpha_bar = (74..112).contains(&x) && y == 24;
                if in_gdi_zero_alpha_bar {
                    (0x11, 0x11, 0x11, 0x00)
                } else if in_vertical_3px || in_vertical_1px || in_horizontal_bar {
                    (0x11, 0x11, 0x11, 0xFF)
                } else {
                    (0xFF, 0xFF, 0xFF, 0xFF)
                }
            } else if x < 64 {
                // #E11D48 -> R=225, G=29, B=72
                (0xE1, 0x1D, 0x48, 0xFF)
            } else {
                // #10B981 -> R=16, G=185, B=129
                (0x10, 0xB9, 0x81, 0xFF)
            };

            let offset = ((y * size.width + x) * 4) as usize;
            data[offset] = b;
            data[offset + 1] = g;
            data[offset + 2] = r;
            data[offset + 3] = a;
        }
    }

    (size, data)
}

struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    fn new(label: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let seq = TEMP_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "lumapane_overlay_shader_mgr_{label}_{}_{}_{}",
            std::process::id(),
            nanos,
            seq
        ));
        fs::create_dir_all(&path).expect("create temp test directory");
        Self { path }
    }

    fn ledger_store(&self) -> RecoveryLedgerStore {
        RecoveryLedgerStore::new(self.path.join("recovery_ledger.json"))
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

unsafe extern "system" fn multi_region_target_wnd_proc(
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
                let mut rc = RECT::default();
                let _ = unsafe { GetClientRect(hwnd, &mut rc) };

                // Pure white background (#FFFFFF -> 0x00FFFFFF)
                let white_brush = unsafe { CreateSolidBrush(COLORREF(0x00FF_FFFF)) };
                if !white_brush.is_invalid() && !white_brush.0.is_null() {
                    let _ = unsafe { FillRect(hdc, &rc, white_brush) };
                    let _ = unsafe { DeleteObject(HGDIOBJ(white_brush.0)) };
                }

                // Sharp dark text bar (#111111 -> 0x00111111)
                let text_rc = RECT {
                    left: 24,
                    top: 24,
                    right: (rc.right / 2).max(40),
                    bottom: 42,
                };
                let dark_brush = unsafe { CreateSolidBrush(COLORREF(0x0011_1111)) };
                if !dark_brush.is_invalid() && !dark_brush.0.is_null() {
                    let _ = unsafe { FillRect(hdc, &text_rc, dark_brush) };
                    let _ = unsafe { DeleteObject(HGDIOBJ(dark_brush.0)) };
                }

                // High-saturation crimson block (#E11D48 -> BGR 0x00481DE1)
                let img_rc = RECT {
                    left: (rc.right / 2).max(48),
                    top: (rc.bottom / 2).max(48),
                    right: (rc.right - 16).max(64),
                    bottom: (rc.bottom - 16).max(64),
                };
                let red_brush = unsafe { CreateSolidBrush(COLORREF(0x0048_1DE1)) };
                if !red_brush.is_invalid() && !red_brush.0.is_null() {
                    let _ = unsafe { FillRect(hdc, &img_rc, red_brush) };
                    let _ = unsafe { DeleteObject(HGDIOBJ(red_brush.0)) };
                }
            }
            let _ = unsafe { EndPaint(hwnd, &ps) };
            LRESULT(0)
        }
        WM_TEST_DESTROY => {
            let _ = unsafe { DestroyWindow(hwnd) };
            LRESULT(0)
        }
        WM_NCDESTROY => {
            unsafe {
                PostQuitMessage(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

unsafe extern "system" fn native_dark_target_wnd_proc(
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
                let mut rc = RECT::default();
                let _ = unsafe { GetClientRect(hwnd, &mut rc) };
                // #18181B -> BGR 0x001B1818
                let dark_brush = unsafe { CreateSolidBrush(COLORREF(0x001B_1818)) };
                if !dark_brush.is_invalid() && !dark_brush.0.is_null() {
                    let _ = unsafe { FillRect(hdc, &rc, dark_brush) };
                    let _ = unsafe { DeleteObject(HGDIOBJ(dark_brush.0)) };
                }
            }
            let _ = unsafe { EndPaint(hwnd, &ps) };
            LRESULT(0)
        }
        WM_TEST_DESTROY => {
            let _ = unsafe { DestroyWindow(hwnd) };
            LRESULT(0)
        }
        WM_NCDESTROY => {
            unsafe {
                PostQuitMessage(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// Real Win32 `WS_OVERLAPPEDWINDOW` running on its own dedicated GUI message-pump thread so
/// cross-thread Win32 kernel + `OverlayManager` operations behave identically to external desktop apps.
struct ThreadedTargetWindow {
    hwnd_id: HwndId,
    thread_handle: Option<thread::JoinHandle<()>>,
}

impl ThreadedTargetWindow {
    fn spawn(title: &str, bounds: RectI32) -> Self {
        Self::spawn_with_proc(
            title,
            bounds,
            WS_OVERLAPPEDWINDOW,
            multi_region_target_wnd_proc,
        )
    }

    fn spawn_native_dark_popup(title: &str, bounds: RectI32) -> Self {
        Self::spawn_with_proc(title, bounds, WS_POPUP, native_dark_target_wnd_proc)
    }

    fn spawn_with_proc(
        title: &str,
        bounds: RectI32,
        style: windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE,
        wnd_proc: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT,
    ) -> Self {
        Self::spawn_with_ex_style(title, bounds, style, WINDOW_EX_STYLE(0), wnd_proc)
    }

    fn spawn_with_ex_style(
        title: &str,
        bounds: RectI32,
        style: windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE,
        ex_style: WINDOW_EX_STYLE,
        wnd_proc: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT,
    ) -> Self {
        ensure_dpi_aware();
        let title_owned = title.to_string();
        let (ready_tx, ready_rx) = mpsc::sync_channel::<HwndId>(1);

        let thread_handle = thread::Builder::new()
            .name("lumapane-shader-test-target".to_string())
            .spawn(move || {
                let seq = TEST_CLASS_SEQ.fetch_add(1, Ordering::Relaxed);
                let class_name = format!("ShaderMgrTarget_{}_{}", std::process::id(), seq);
                let class_wide = to_wide_null(&class_name);
                let title_wide = to_wide_null(&title_owned);

                let hinstance = unsafe {
                    let module = GetModuleHandleW(PCWSTR::null()).expect("GetModuleHandleW");
                    HINSTANCE(module.0)
                };

                let wc = WNDCLASSW {
                    style: CS_HREDRAW | CS_VREDRAW,
                    lpfnWndProc: Some(wnd_proc),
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

                let _ = ready_tx.send(id_from_hwnd(hwnd));

                let mut msg = MSG::default();
                while unsafe { GetMessageW(&mut msg, HWND::default(), 0, 0) }.0 > 0 {
                    unsafe {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }

                unsafe {
                    let _ = UnregisterClassW(PCWSTR(class_wide.as_ptr()), hinstance);
                }
            })
            .expect("spawn target window GUI thread");

        let hwnd_id = ready_rx
            .recv_timeout(Duration::from_secs(3))
            .expect("receive target window handle");

        Self {
            hwnd_id,
            thread_handle: Some(thread_handle),
        }
    }

    fn id(&self) -> HwndId {
        self.hwnd_id
    }

    fn raw(&self) -> HWND {
        hwnd_from_id(self.hwnd_id)
    }
}

impl Drop for ThreadedTargetWindow {
    fn drop(&mut self) {
        let raw = self.raw();
        if unsafe { IsWindow(raw) }.as_bool() {
            let _ = unsafe { PostMessageW(raw, WM_TEST_DESTROY, WPARAM(0), LPARAM(0)) };
        }
        if let Some(join) = self.thread_handle.take() {
            let _ = join.join();
        }
    }
}

fn find_current_process_visible_overlays_by_class(expected_class: &str) -> Vec<HwndId> {
    struct EnumCtx {
        pid: u32,
        expected_class: String,
        matches: Vec<HwndId>,
    }

    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        if lparam.0 == 0 {
            return BOOL(0);
        }
        let ctx = unsafe { &mut *(lparam.0 as *mut EnumCtx) };
        let mut pid = 0_u32;
        unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
        }
        let id = id_from_hwnd(hwnd);
        if pid == ctx.pid
            && is_window_visible(id)
            && get_window_class_name(id) == ctx.expected_class
        {
            ctx.matches.push(id);
        }
        BOOL(1)
    }

    let mut ctx = EnumCtx {
        pid: std::process::id(),
        expected_class: expected_class.to_string(),
        matches: Vec::new(),
    };
    let ptr = (&mut ctx as *mut EnumCtx) as isize;
    let _ = unsafe { EnumWindows(Some(enum_proc), LPARAM(ptr)) };
    ctx.matches
}

#[test]
fn smart_dark_hlsl_gpu_pixel_sampling_preserves_images_inverts_ui_and_exempts_native_dark() {
    let _guard = SHADER_MANAGER_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());

    let hw_ctx = D3d11Context::new().expect("hardware D3d11Context");
    let warp_ctx = D3d11Context::new_warp_for_test().expect("WARP D3d11Context");
    let (size, src_bytes) = build_four_quadrant_synthetic_bgra();

    // Verify compiler error diagnostic decoding on malformed HLSL source.
    let bad_compile = D3dShaderProgram::compile(
        &warp_ctx,
        "broken_test.hlsl",
        "float4 ps_main() : SV_Target { return undeclared_symbol_xyz; }",
    );
    let err_msg = bad_compile
        .expect_err("malformed HLSL must fail compilation")
        .to_string();
    assert!(
        err_msg.contains("undeclared") || err_msg.contains("broken_test.hlsl"),
        "expected readable HLSL compiler diagnostic, got: {err_msg}"
    );

    for (label, ctx) in [("hardware", &hw_ctx), ("warp", &warp_ctx)] {
        let filter_mgr = FilterOverlayManager::new(ctx).expect("FilterOverlayManager::new");
        let src = ctx
            .create_texture_from_bgra_bytes(size, &src_bytes)
            .expect("upload 4-quadrant source texture");
        let dst = GpuTextureSurface::new(ctx, size).expect("allocate dark dst texture");

        let smart_dark_fx = WindowShaderEffects {
            smart_dark: true,
            ..WindowShaderEffects::default()
        };
        let dark_cfg = FiltersConfig::default();
        filter_mgr
            .render_effects_offscreen(ctx, &src, &dst, smart_dark_fx, &dark_cfg, false, None)
            .expect("render_effects_offscreen smart_dark");

        let out = ctx
            .readback_texture_bgra(dst.texture())
            .expect("readback dark output texture");

        // Quadrant 1: #FFFFFF flat UI background -> deep slate dark (< 0.20 luminance, opaque alpha).
        let white_bg_px = pixel_bgra(&out, size.width, 24, 16);
        let white_bg_luma = srgb_luminance(white_bg_px);
        assert!(
            white_bg_luma < 0.20,
            "[{label}] expected #FFFFFF UI background output luminance < 0.20, got {white_bg_luma:.4} ({white_bg_px:?})"
        );
        assert_eq!(
            white_bg_px[3], 255,
            "[{label}] smart_dark output alpha must be opaque 255"
        );

        // Quadrant 2: #111111 sharp black text stroke center -> crisp bright off-white (> 0.80 luminance).
        let black_text_3px = pixel_bgra(&out, size.width, 81, 10);
        let black_text_3px_luma = srgb_luminance(black_text_3px);
        assert!(
            black_text_3px_luma > 0.80,
            "[{label}] expected #111111 3px stroke output luminance > 0.80, got {black_text_3px_luma:.4} ({black_text_3px:?})"
        );

        let black_text_1px = pixel_bgra(&out, size.width, 96, 10);
        let black_text_1px_luma = srgb_luminance(black_text_1px);
        assert!(
            black_text_1px_luma > 0.80,
            "[{label}] expected #111111 1px stroke output luminance > 0.80, got {black_text_1px_luma:.4} ({black_text_1px:?})"
        );

        // Legacy Win32 GDI pixel with A = 0 and RGB = #111111 must also invert cleanly with A = 255!
        let gdi_zero_alpha_px = pixel_bgra(&out, size.width, 90, 24);
        let gdi_zero_alpha_luma = srgb_luminance(gdi_zero_alpha_px);
        assert!(
            gdi_zero_alpha_luma > 0.80 && gdi_zero_alpha_px[3] == 255,
            "[{label}] expected GDI A=0 #111111 pixel to render opaque bright off-white, got luma={gdi_zero_alpha_luma:.4} ({gdi_zero_alpha_px:?})"
        );

        // Quadrant 3: #E11D48 crimson red image block stays red (NOT inverted to cyan).
        let red_px = pixel_bgra(&out, size.width, 32, 48);
        let (red_b, red_g, red_r, red_a) = (
            i32::from(red_px[0]),
            i32::from(red_px[1]),
            i32::from(red_px[2]),
            red_px[3],
        );
        assert!(
            red_r > red_g + 80 && red_r > red_b + 60 && red_a == 255,
            "[{label}] expected #E11D48 crimson block to stay red (R > G+80, R > B+60), got BGRA={red_px:?}"
        );

        // Quadrant 4: #10B981 emerald green image block stays green (NOT inverted to magenta).
        let green_px = pixel_bgra(&out, size.width, 96, 48);
        let (green_b, green_g, green_r, green_a) = (
            i32::from(green_px[0]),
            i32::from(green_px[1]),
            i32::from(green_px[2]),
            green_px[3],
        );
        assert!(
            green_g > green_r + 80 && green_g > green_b + 40 && green_a == 255,
            "[{label}] expected #10B981 emerald block to stay green (G > R+80, G > B+40), got BGRA={green_px:?}"
        );

        // Native-dark auto-exemption check on an all-dark #18181B surface.
        let mut dark_surface_bgra = Vec::with_capacity((size.width * size.height * 4) as usize);
        for _ in 0..(size.width * size.height) {
            dark_surface_bgra.extend_from_slice(&[0x1B, 0x18, 0x18, 0xFF]);
        }
        let avg_dark_luma = compute_average_luminance_bgra(&dark_surface_bgra);
        assert!(
            avg_dark_luma < NATIVE_DARK_LUMA_EXEMPT_THRESHOLD,
            "[{label}] expected #18181B average luminance < {NATIVE_DARK_LUMA_EXEMPT_THRESHOLD}, got {avg_dark_luma:.4}"
        );

        let dark_src = ctx
            .create_texture_from_bgra_bytes(size, &dark_surface_bgra)
            .expect("upload native-dark texture");
        let dark_fx_exempt = WindowShaderEffects {
            smart_dark: true,
            ..WindowShaderEffects::default()
        };
        filter_mgr
            .render_effects_offscreen(
                ctx,
                &dark_src,
                &dst,
                dark_fx_exempt,
                &dark_cfg,
                true,
                None,
            )
            .expect("render_effects_offscreen with native_dark_exempt = true");
        let exempt_out = ctx
            .readback_texture_bgra(dst.texture())
            .expect("readback native-dark exempt texture");
        let exempt_px = pixel_bgra(&exempt_out, size.width, 32, 32);
        let exempt_luma = srgb_luminance(exempt_px);
        assert!(
            exempt_luma < 0.25,
            "[{label}] native_dark_exempt=true must keep dark surface uninverted (< 0.25), got {exempt_luma:.4} ({exempt_px:?})"
        );
    }
}

fn next_visible_window_below(hwnd: HWND) -> Option<HWND> {
    let mut cur = unsafe { GetWindow(hwnd, GW_HWNDNEXT) }.ok()?;
    while !cur.0.is_null() {
        if unsafe { IsWindowVisible(cur) }.as_bool() {
            return Some(cur);
        }
        cur = match unsafe { GetWindow(cur, GW_HWNDNEXT) } {
            Ok(next) => next,
            Err(_) => break,
        };
    }
    None
}

#[test]
fn window_effects_hlsl_single_and_combo_shader_stages_pixel_assertions() {
    let _guard = SHADER_MANAGER_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());

    let hw_ctx = D3d11Context::new().expect("hardware D3d11Context");
    let warp_ctx = D3d11Context::new_warp_for_test().expect("WARP D3d11Context");
    let (size, src_bytes) = build_four_quadrant_synthetic_bgra();

    for (label, ctx) in [("hardware", &hw_ctx), ("warp", &warp_ctx)] {
        let filter_mgr = FilterOverlayManager::new(ctx).expect("FilterOverlayManager::new");
        let src = ctx
            .create_texture_from_bgra_bytes(size, &src_bytes)
            .expect("upload 4-quadrant source texture");
        let dst = GpuTextureSurface::new(ctx, size).expect("allocate effects dst texture");

        // 1. Monochrome (E-ink): high-saturation crimson block becomes neutral grayscale, opaque alpha=255.
        let cfg_mono = FiltersConfig {
            eink_contrast: 125,
            ..Default::default()
        };
        let mono_fx = WindowShaderEffects {
            monochrome: true,
            ..WindowShaderEffects::default()
        };
        filter_mgr
            .render_effects_offscreen(ctx, &src, &dst, mono_fx, &cfg_mono, false, None)
            .expect("render Monochrome");
        let mono_out = ctx
            .readback_texture_bgra(dst.texture())
            .expect("readback Monochrome");
        let mono_red = pixel_bgra(&mono_out, size.width, 32, 48);
        assert_eq!(mono_red[3], 255);
        assert!(
            (i32::from(mono_red[2]) - i32::from(mono_red[1])).abs() <= 2
                && (i32::from(mono_red[2]) - i32::from(mono_red[0])).abs() <= 2,
            "[{label}] Monochrome must convert #E11D48 to grayscale, got BGRA={mono_red:?}"
        );

        // 2. PaperTint (Kindle / Sage / Amber): warms white background cleanly without crushing dark text.
        for preset in [PaperPreset::Kindle, PaperPreset::Sage, PaperPreset::Amber] {
            let cfg_paper = FiltersConfig {
                paper_preset: preset,
                paper_warmth: 75,
                paper_dim_white: 20,
                paper_soft_contrast: 10,
                ..Default::default()
            };
            let paper_fx = WindowShaderEffects {
                paper_tint: true,
                ..WindowShaderEffects::default()
            };
            filter_mgr
                .render_effects_offscreen(ctx, &src, &dst, paper_fx, &cfg_paper, false, None)
                .expect("render PaperTint");
            let paper_out = ctx
                .readback_texture_bgra(dst.texture())
                .expect("readback PaperTint");
            let paper_white = pixel_bgra(&paper_out, size.width, 24, 16);
            let paper_text = pixel_bgra(&paper_out, size.width, 81, 10);
            assert_eq!(paper_white[3], 255);
            assert!(
                srgb_luminance(paper_white) < 0.96 && srgb_luminance(paper_white) > 0.45,
                "[{label}] PaperTint({preset:?}) should soften #FFFFFF gently, got BGRA={paper_white:?}"
            );
            assert!(
                srgb_luminance(paper_text) < 0.25,
                "[{label}] PaperTint({preset:?}) should keep #111111 text dark, got BGRA={paper_text:?}"
            );
            if matches!(preset, PaperPreset::Kindle | PaperPreset::Amber) {
                assert!(
                    paper_white[2] > paper_white[0] + 10,
                    "[{label}] PaperTint({preset:?}) should tint R > B, got BGRA={paper_white:?}"
                );
            }
        }

        // 3. Dimmer: smooth luminance attenuation on bright surfaces with opaque output.
        let cfg_dim = FiltersConfig {
            dimmer_level: 60,
            ..Default::default()
        };
        let dim_fx = WindowShaderEffects {
            dimmer: true,
            ..WindowShaderEffects::default()
        };
        filter_mgr
            .render_effects_offscreen(ctx, &src, &dst, dim_fx, &cfg_dim, false, None)
            .expect("render Dimmer");
        let dim_out = ctx
            .readback_texture_bgra(dst.texture())
            .expect("readback Dimmer");
        let dim_white = pixel_bgra(&dim_out, size.width, 24, 16);
        let dim_luma = srgb_luminance(dim_white);
        assert_eq!(dim_white[3], 255);
        assert!(
            (0.40..=0.72).contains(&dim_luma),
            "[{label}] Dimmer(60%) expected luminance in 0.40..=0.72, got {dim_luma:.4} ({dim_white:?})"
        );

        // 4. Combo: SmartDark + PaperTint -> keeps dark UI slate background while warming highlights.
        let cfg_combo = FiltersConfig {
            dark_smart_preserve_images: true,
            paper_preset: PaperPreset::Amber,
            paper_warmth: 80,
            ..Default::default()
        };
        let dark_paper_fx = WindowShaderEffects {
            smart_dark: true,
            paper_tint: true,
            ..WindowShaderEffects::default()
        };
        filter_mgr
            .render_effects_offscreen(ctx, &src, &dst, dark_paper_fx, &cfg_combo, false, None)
            .expect("render SmartDark + PaperTint");
        let dark_paper_out = ctx
            .readback_texture_bgra(dst.texture())
            .expect("readback SmartDark + PaperTint");
        let dp_bg = pixel_bgra(&dark_paper_out, size.width, 24, 16);
        let dp_text = pixel_bgra(&dark_paper_out, size.width, 81, 10);
        assert!(
            srgb_luminance(dp_bg) < 0.22,
            "[{label}] SmartDark + PaperTint must keep inverted background dark slate, got {dp_bg:?}"
        );
        assert!(
            dp_text[2] >= dp_text[0] && srgb_luminance(dp_text) > 0.65,
            "[{label}] SmartDark + PaperTint must keep inverted text bright & warm, got {dp_text:?}"
        );

        // 5. Combo: PaperTint + Monochrome + Dimmer (light reading combo) + All-4 combo.
        let light_triple_fx = WindowShaderEffects {
            monochrome: true,
            paper_tint: true,
            dimmer: true,
            ..WindowShaderEffects::default()
        };
        filter_mgr
            .render_effects_offscreen(ctx, &src, &dst, light_triple_fx, &cfg_combo, false, Some(70))
            .expect("render PaperTint + Monochrome + Dimmer");
        let triple_out = ctx
            .readback_texture_bgra(dst.texture())
            .expect("readback light triple combo");
        let triple_red = pixel_bgra(&triple_out, size.width, 32, 48);
        assert_eq!(triple_red[3], 255);
        assert!(
            triple_red[2] >= triple_red[0] && srgb_luminance(triple_red) < 0.65,
            "[{label}] Monochrome+PaperTint+Dimmer should desaturate crimson, warm tint (R>=B), and dim, got {triple_red:?}"
        );

        let all_four_fx = WindowShaderEffects {
            smart_dark: true,
            monochrome: true,
            paper_tint: true,
            dimmer: true,
        };
        filter_mgr
            .render_effects_offscreen(ctx, &src, &dst, all_four_fx, &cfg_combo, false, None)
            .expect("render all-4 shader combo");
        let all_out = ctx
            .readback_texture_bgra(dst.texture())
            .expect("readback all-4 shader combo");
        let all_bg = pixel_bgra(&all_out, size.width, 24, 16);
        let all_text = pixel_bgra(&all_out, size.width, 81, 10);
        assert_eq!(all_bg[3], 255);
        assert!(
            srgb_luminance(all_bg) < srgb_luminance(all_text),
            "[{label}] all-4 shader combo must keep inverted background darker than text"
        );
    }
}

#[test]
fn live_filter_overlay_manager_acrylic_and_unified_kernel_overlay_manager_full_lifecycle() {
    let _guard = SHADER_MANAGER_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());

    // Part A: Direct FilterOverlayManager + AcrylicBackdropManager lifecycle & WindowStateRegistry baseline restoration.
    {
        let temp_dir = TempDirGuard::new("direct_filter_mgr");
        let mut registry =
            WindowStateRegistry::new(temp_dir.ledger_store()).expect("WindowStateRegistry::new");
        let config = AppConfig::default();
        let d3d_ctx = D3d11Context::new().expect("D3d11Context::new");
        let mut filter_mgr =
            FilterOverlayManager::new(&d3d_ctx).expect("FilterOverlayManager::new");
        let mut acrylic_mgr = AcrylicBackdropManager::new();
        let mut d2d = D2dContext::new().expect("D2dContext::new");

        let target =
            ThreadedTargetWindow::spawn("Direct Filter Target", RectI32::new(140, 140, 520, 400));
        let baseline_ex_style = unsafe { GetWindowLongPtrW(target.raw(), GWL_EXSTYLE) } as u32;

        // Enable SmartDark shader effect
        let dark_fx = WindowShaderEffects {
            smart_dark: true,
            ..WindowShaderEffects::default()
        };
        let active = filter_mgr
            .set_shader_effects(&d3d_ctx, target.id(), dark_fx, &config, &mut registry)
            .expect("enable SmartDark filter");
        assert_eq!(active, dark_fx);
        assert_eq!(filter_mgr.active_effects_for(target.id()), dark_fx);
        assert_eq!(filter_mgr.active_filter_count(), 1);
        assert_eq!(filter_mgr.is_native_dark_exempt(target.id()), Some(false));
        assert!(registry.shader_effects(target.id()).smart_dark);
        assert!(!registry.is_acrylic_mode(target.id()));

        // Verify live 16x16 GPU downsample native-dark auto-exemption on a real dark #18181B window.
        let native_dark_target = ThreadedTargetWindow::spawn_native_dark_popup(
            "Native Dark Target",
            RectI32::new(560, 140, 820, 340),
        );
        filter_mgr
            .set_shader_effects(
                &d3d_ctx,
                native_dark_target.id(),
                dark_fx,
                &config,
                &mut registry,
            )
            .expect("enable SmartDark on native dark window");
        assert_eq!(
            filter_mgr.is_native_dark_exempt(native_dark_target.id()),
            Some(true),
            "16x16 GPU downsample probe must auto-exempt native dark #18181B window"
        );
        filter_mgr.remove_window(native_dark_target.id(), &mut registry);
        assert_eq!(filter_mgr.active_filter_count(), 1);

        let overlay_hwnd = filter_mgr
            .filter_overlay_hwnd_for(target.id())
            .expect("filter overlay hwnd");
        assert!(is_window_visible(overlay_hwnd));
        assert_eq!(
            get_window_class_name(overlay_hwnd),
            FILTER_OVERLAY_CLASS_NAME
        );

        let mut affinity = 0_u32;
        unsafe {
            GetWindowDisplayAffinity(hwnd_from_id(overlay_hwnd), &mut affinity)
                .expect("GetWindowDisplayAffinity");
        }
        assert_eq!(affinity, WDA_NONE.0);

        filter_mgr.set_exclude_from_capture(true);
        unsafe {
            GetWindowDisplayAffinity(hwnd_from_id(overlay_hwnd), &mut affinity)
                .expect("GetWindowDisplayAffinity after exclude");
        }
        assert_eq!(affinity, WDA_EXCLUDEFROMCAPTURE.0);

        filter_mgr.set_exclude_from_capture(false);
        unsafe {
            GetWindowDisplayAffinity(hwnd_from_id(overlay_hwnd), &mut affinity)
                .expect("GetWindowDisplayAffinity after restore");
        }
        assert_eq!(affinity, WDA_NONE.0);

        let target_ext = get_extended_frame_bounds(target.id()).expect("target extended bounds");
        let overlay_raw = get_window_rect_raw(overlay_hwnd).expect("overlay raw rect");
        assert_eq!(overlay_raw, target_ext);

        // Stack PaperTint on top of SmartDark with live warmth override!
        filter_mgr.set_paper_warmth_override(Some(80));
        assert_eq!(filter_mgr.paper_warmth_override(), Some(80));
        let stacked_fx = WindowShaderEffects {
            smart_dark: true,
            paper_tint: true,
            ..WindowShaderEffects::default()
        };
        let stacked = filter_mgr
            .set_shader_effects(&d3d_ctx, target.id(), stacked_fx, &config, &mut registry)
            .expect("stack SmartDark + PaperTint");
        assert_eq!(stacked, stacked_fx);
        assert!(registry.shader_effects(target.id()).paper_tint);

        // Clear Layer 1A and verify Layer 1B Acrylic sits immediately behind target!
        let cleared = filter_mgr
            .set_shader_effects(
                &d3d_ctx,
                target.id(),
                WindowShaderEffects::default(),
                &config,
                &mut registry,
            )
            .expect("clear shader filters");
        assert_eq!(cleared, WindowShaderEffects::default());
        assert_eq!(filter_mgr.active_filter_count(), 0);
        assert!(!is_valid_window(overlay_hwnd));

        let acrylic_on = acrylic_mgr
            .set_acrylic(&mut d2d, target.id(), true, &config, &mut registry)
            .expect("enable AcrylicBackdrop");
        assert!(acrylic_on);
        assert!(registry.is_acrylic_mode(target.id()));
        let backdrop_hwnd = acrylic_mgr
            .backdrop_hwnd_for(target.id())
            .expect("backdrop hwnd");
        assert!(is_window_visible(backdrop_hwnd));
        assert_eq!(
            get_window_class_name(backdrop_hwnd),
            ACRYLIC_BACKDROP_CLASS_NAME
        );
        assert_eq!(
            next_visible_window_below(target.raw()),
            Some(hwnd_from_id(backdrop_hwnd)),
            "LumaPane.AcrylicBackdrop must sit immediately behind target HWND"
        );

        let acrylic_off = acrylic_mgr
            .set_acrylic(&mut d2d, target.id(), false, &config, &mut registry)
            .expect("disable AcrylicBackdrop");
        assert!(!acrylic_off);
        assert_eq!(acrylic_mgr.active_count(), 0);
        assert!(!is_valid_window(backdrop_hwnd));
        assert!(registry.is_empty());

        let restored_ex_style = unsafe { GetWindowLongPtrW(target.raw(), GWL_EXSTYLE) } as u32;
        assert_eq!(restored_ex_style, baseline_ex_style);
    }

    // Part B: Full-stack KernelHandle::spawn hosting unified OverlayManager.
    {
        let temp_dir = TempDirGuard::new("full_kernel_overlay_mgr");
        let target = ThreadedTargetWindow::spawn(
            "Unified OverlayManager Target",
            RectI32::new(180, 160, 620, 460),
        );
        let baseline_ex_style = unsafe { GetWindowLongPtrW(target.raw(), GWL_EXSTYLE) } as u32;
        let baseline_rect = get_window_rect_raw(target.id()).expect("baseline target rect");

        let init_cfg = Arc::new(AppConfig::default());
        let spawn_opts = KernelSpawnOptions {
            initial_config: Arc::clone(&init_cfg),
            ledger_store: temp_dir.ledger_store(),
            excluded_pid: None,
            reconcile_crash_ledger: false,
            on_overlay_config_mutation: None,
            on_remembered_app_state_changed: None,
        };

        let kernel = KernelHandle::spawn(spawn_opts, |cfg| OverlayManager::new(None, cfg))
            .expect("KernelHandle::spawn with unified OverlayManager");

        // Probed GpuAdapterInfo is available immediately while full D3D11 shader pipeline stays lazy.
        let gpu_probed = kernel
            .gpu_adapter()
            .expect("OverlayManager should report probed GpuAdapterInfo");
        assert!(gpu_probed.d3d11_supported);
        assert!(!gpu_probed.name.is_empty());

        // 1. Toggle Topmost -> topmost_window_count == 1 and BorderOverlay is live above target
        kernel
            .act_on_window(target.id(), WindowAction::ToggleTopmost)
            .expect("send ToggleTopmost");
        let stats_top = kernel
            .query_stats()
            .expect("query_stats after ToggleTopmost");
        assert_eq!(stats_top.topmost_window_count, 1);
        let topmost_ex = unsafe { GetWindowLongPtrW(target.raw(), GWL_EXSTYLE) } as u32;
        assert_ne!(topmost_ex & WS_EX_TOPMOST.0, 0);
        let border_overlays =
            find_current_process_visible_overlays_by_class("LumaPane.TopmostBorder");
        assert_eq!(border_overlays.len(), 1);

        // 2. Enable Acrylic -> verify Target -> AcrylicBackdrop -> TopmostBorder Z-order
        kernel
            .act_on_window(
                target.id(),
                WindowAction::ToggleWindowFilter(WindowFilterToggleKind::Acrylic),
            )
            .expect("enable Acrylic via KernelHandle");
        let _ = kernel
            .query_stats()
            .expect("sync barrier after ToggleWindowFilter(Acrylic)");
        let backdrop_overlays =
            find_current_process_visible_overlays_by_class(ACRYLIC_BACKDROP_CLASS_NAME);
        assert_eq!(backdrop_overlays.len(), 1);
        assert_eq!(
            next_visible_window_below(target.raw()),
            Some(hwnd_from_id(backdrop_overlays[0])),
            "AcrylicBackdrop must sit directly behind target even while TopmostBorder is active"
        );
        assert_eq!(
            next_visible_window_below(hwnd_from_id(backdrop_overlays[0])),
            Some(hwnd_from_id(border_overlays[0])),
            "TopmostBorder must sit directly behind AcrylicBackdrop (Target -> AcrylicBackdrop -> TopmostBorder)"
        );

        // 3. Switch to SmartDark + PaperTint via SetWindowShaderEffects -> filter_overlay_count == 1 and D3D11 initializes lazily
        let combo_fx = WindowShaderEffects {
            smart_dark: true,
            paper_tint: true,
            ..WindowShaderEffects::default()
        };
        kernel
            .act_on_window(target.id(), WindowAction::SetWindowShaderEffects(combo_fx))
            .expect("send SetWindowShaderEffects");
        let stats_filters = kernel
            .query_stats()
            .expect("query_stats after SetWindowShaderEffects");
        assert_eq!(stats_filters.filter_overlay_count, 1);
        let gpu = kernel
            .gpu_adapter()
            .expect("OverlayManager should lazily report D3D11 GpuAdapterInfo after shader filter use");
        assert!(gpu.d3d11_supported);
        let filter_overlays =
            find_current_process_visible_overlays_by_class(FILTER_OVERLAY_CLASS_NAME);
        assert_eq!(filter_overlays.len(), 1);

        // 4. Toggle Desktop Spotlight & Trigger Pulse -> LumaPane.Spotlight becomes active
        kernel
            .run_batch_macro(BatchMacroAction::ToggleDesktopSpotlight)
            .expect("ToggleDesktopSpotlight");
        kernel
            .run_batch_macro(BatchMacroAction::TriggerSpotlightPulse)
            .expect("TriggerSpotlightPulse");
        let _ = kernel
            .query_stats()
            .expect("sync barrier after Spotlight macros");
        assert!(
            !find_current_process_visible_overlays_by_class(SPOTLIGHT_OVERLAY_CLASS_NAME).is_empty(),
            "expected visible LumaPane.Spotlight surface after ToggleDesktopSpotlight"
        );

        // 5. Toggle PiP -> pip_window_count == 1
        kernel
            .act_on_window(target.id(), WindowAction::TogglePip)
            .expect("send TogglePip");
        let stats_pip = kernel.query_stats().expect("query_stats after TogglePip");
        assert_eq!(stats_pip.pip_window_count, 1);
        let pip_overlays = find_current_process_visible_overlays_by_class(PIP_HOST_CLASS_NAME);
        assert_eq!(pip_overlays.len(), 1);

        // Allow periodic 50ms kernel ticks to exercise OverlayManager::on_periodic_ui_tick cleanly.
        let deadline = Instant::now() + Duration::from_millis(140);
        while Instant::now() < deadline {
            pump_thread_messages();
            thread::sleep(Duration::from_millis(20));
        }

        // 6. Run BatchMacroAction::ExitAllPip -> PiP session tears down cleanly
        kernel
            .run_batch_macro(BatchMacroAction::ExitAllPip)
            .expect("run ExitAllPip");
        let stats_after_exit_pip = kernel.query_stats().expect("query_stats after ExitAllPip");
        assert_eq!(stats_after_exit_pip.pip_window_count, 0);
        assert!(find_current_process_visible_overlays_by_class(PIP_HOST_CLASS_NAME).is_empty());

        // 7. Shutdown KernelHandle -> all overlays tear down and target window returns 100% to baseline!
        kernel.shutdown().expect("KernelHandle::shutdown");
        pump_thread_messages();

        assert!(
            find_current_process_visible_overlays_by_class("LumaPane.TopmostBorder").is_empty()
        );
        assert!(
            find_current_process_visible_overlays_by_class(FILTER_OVERLAY_CLASS_NAME).is_empty()
        );
        assert!(
            find_current_process_visible_overlays_by_class(ACRYLIC_BACKDROP_CLASS_NAME).is_empty()
        );
        assert!(
            find_current_process_visible_overlays_by_class(SPOTLIGHT_OVERLAY_CLASS_NAME).is_empty()
        );
        assert!(find_current_process_visible_overlays_by_class(PIP_HOST_CLASS_NAME).is_empty());

        let final_ex_style = unsafe { GetWindowLongPtrW(target.raw(), GWL_EXSTYLE) } as u32;
        assert_eq!(
            final_ex_style, baseline_ex_style,
            "target window GWL_EXSTYLE must return 100% to baseline after KernelHandle::shutdown"
        );
        if (baseline_ex_style & WS_EX_LAYERED.0) == 0 {
            let mut alpha = 0_u8;
            let mut flags = LAYERED_WINDOW_ATTRIBUTES_FLAGS(0);
            let layered_query = unsafe {
                GetLayeredWindowAttributes(target.raw(), None, Some(&mut alpha), Some(&mut flags))
            };
            assert!(
                layered_query.is_err() || (flags & LWA_ALPHA) == LAYERED_WINDOW_ATTRIBUTES_FLAGS(0),
                "non-layered baseline window must not retain layered attributes"
            );
        }
        let final_rect = get_window_rect_raw(target.id()).expect("final target rect");
        assert_eq!(
            final_rect, baseline_rect,
            "target window bounds must return 100% to baseline after PiP + shutdown"
        );
    }
}

#[test]
fn idle_cpu_periodic_tick_gating_and_user_custom_opacity_preservation_across_filter_switches() {
    let _guard = SHADER_MANAGER_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());

    // 1. Idle 0.00% CPU periodic & high-freq timer gating.
    {
        let temp_dir = TempDirGuard::new("idle_tick_gating");
        let mut registry =
            WindowStateRegistry::new(temp_dir.ledger_store()).expect("WindowStateRegistry::new");

        let mut cfg = AppConfig::default();
        cfg.hover_toolbar.enabled = false;
        cfg.pip.auto_move_avoid_content = true;
        cfg.anchors.auto_move_avoid_content = true;
        cfg.anchors.auto_enabled = false;

        let mut mgr = OverlayManager::new(None, &cfg).expect("OverlayManager::new");
        assert!(
            mgr.d3d_context().is_none(),
            "D3D11 shader pipeline must stay lazy-initialized until shader filter use"
        );
        let callback_invocations = Arc::new(AtomicU64::new(0));
        let callback_counter = Arc::clone(&callback_invocations);
        mgr.set_auto_move_callback(move |_now_ms, _cfg, _pip, _anchors| {
            callback_counter.fetch_add(1, Ordering::Relaxed);
        });

        assert!(
            !mgr.needs_periodic_ui_tick(&cfg, &registry),
            "idle OverlayManager with registered auto_move_callback and zero active overlays must not request 50ms periodic timer"
        );
        assert!(
            !mgr.needs_high_freq_ui_tick(),
            "idle OverlayManager with no active spotlight/slide must not request 60fps cursor timer"
        );

        let _ = mgr.on_periodic_ui_tick(250, &cfg, &mut registry);
        assert_eq!(
            callback_invocations.load(Ordering::Relaxed),
            0,
            "auto_move_callback must not fire when zero PiP and zero anchor overlays are active"
        );

        // Enable auto anchors -> periodic tick becomes needed; suspending via ToggleAnchors must stop periodic timer!
        cfg.anchors.auto_enabled = true;
        assert!(
            mgr.needs_periodic_ui_tick(&cfg, &registry),
            "auto_enabled anchors should request periodic UI tick while not suspended"
        );

        mgr.handle_batch_macro(BatchMacroAction::ToggleAnchors, &cfg, &mut registry)
            .expect("suspend global anchors via ToggleAnchors");
        assert!(mgr.anchors().is_globally_suspended());
        assert!(
            !mgr.needs_periodic_ui_tick(&cfg, &registry),
            "globally suspended anchors must immediately release the 50ms periodic UI timer when idle"
        );

        mgr.handle_batch_macro(BatchMacroAction::ToggleAnchors, &cfg, &mut registry)
            .expect("resume global anchors via ToggleAnchors");
        assert!(!mgr.anchors().is_globally_suspended());
        assert!(mgr.needs_periodic_ui_tick(&cfg, &registry));

        // Desktop spotlight activates 60fps tick only while active, then releases back to 0 when turned off.
        mgr.handle_batch_macro(BatchMacroAction::ToggleDesktopSpotlight, &cfg, &mut registry)
            .expect("enable desktop spotlight");
        assert!(mgr.needs_high_freq_ui_tick());
        mgr.handle_batch_macro(BatchMacroAction::ToggleDesktopSpotlight, &cfg, &mut registry)
            .expect("disable desktop spotlight");
        assert!(!mgr.needs_high_freq_ui_tick());

        mgr.shutdown_all(&mut registry);
    }

    // 2. Pre-existing user custom opacity (70%) preserved intact across Acrylic -> SmartDark+PaperTint -> Off.
    {
        let temp_dir = TempDirGuard::new("preserve_custom_opacity");
        let mut registry =
            WindowStateRegistry::new(temp_dir.ledger_store()).expect("WindowStateRegistry::new");
        let config = AppConfig::default();
        let d3d_ctx = D3d11Context::new().expect("D3d11Context::new");
        let mut filter_mgr =
            FilterOverlayManager::new(&d3d_ctx).expect("FilterOverlayManager::new");
        let mut acrylic_mgr = AcrylicBackdropManager::new();
        let mut d2d = D2dContext::new().expect("D2dContext::new");

        let target = ThreadedTargetWindow::spawn(
            "Custom Opacity Preservation Target",
            RectI32::new(200, 180, 560, 420),
        );
        let alpha_70 = percent_to_alpha(70);
        registry
            .set_opacity_alpha(target.id(), alpha_70)
            .expect("set custom 70% opacity");

        // Enable Acrylic -> keeps user's 70% opacity intact while setting acrylic_mode=true.
        assert!(acrylic_mgr
            .set_acrylic(&mut d2d, target.id(), true, &config, &mut registry)
            .expect("enable Acrylic over 70% custom opacity"));
        let entry_during_acrylic = registry
            .entry(target.id())
            .expect("managed entry during Acrylic");
        assert!(entry_during_acrylic.opacity_enabled);
        assert!(entry_during_acrylic.acrylic_mode);
        assert_eq!(entry_during_acrylic.target_alpha, alpha_70);

        // Disable Acrylic & switch to SmartDark + PaperTint -> 70% custom opacity remains intact!
        let _ = acrylic_mgr
            .set_acrylic(&mut d2d, target.id(), false, &config, &mut registry)
            .expect("disable Acrylic");
        let dark_paper = WindowShaderEffects {
            smart_dark: true,
            paper_tint: true,
            ..WindowShaderEffects::default()
        };
        let fx_on = filter_mgr
            .set_shader_effects(&d3d_ctx, target.id(), dark_paper, &config, &mut registry)
            .expect("switch Acrylic -> SmartDark+PaperTint");
        assert_eq!(fx_on, dark_paper);
        let entry_during_fx = registry
            .entry(target.id())
            .expect("managed entry during shader effects");
        assert_eq!(entry_during_fx.shader_effects, dark_paper);
        assert!(!entry_during_fx.acrylic_mode);
        assert!(entry_during_fx.opacity_enabled);
        assert_eq!(entry_during_fx.target_alpha, alpha_70);

        // Disable shader effects -> Off -> 70% custom opacity must still remain intact on both registry and Win32 HWND!
        let off = filter_mgr
            .set_shader_effects(
                &d3d_ctx,
                target.id(),
                WindowShaderEffects::default(),
                &config,
                &mut registry,
            )
            .expect("disable shader effects");
        assert_eq!(off, WindowShaderEffects::default());
        let entry_after_off = registry
            .entry(target.id())
            .expect("managed entry retained for 70% custom opacity");
        assert_eq!(entry_after_off.shader_effects, WindowShaderEffects::default());
        assert!(!entry_after_off.acrylic_mode);
        assert!(entry_after_off.opacity_enabled);
        assert_eq!(entry_after_off.target_alpha, alpha_70);

        let mut live_alpha = 0_u8;
        let mut live_flags = LAYERED_WINDOW_ATTRIBUTES_FLAGS(0);
        unsafe {
            GetLayeredWindowAttributes(
                target.raw(),
                None,
                Some(&mut live_alpha),
                Some(&mut live_flags),
            )
            .expect("GetLayeredWindowAttributes on 70% window");
        }
        assert_ne!(live_flags & LWA_ALPHA, LAYERED_WINDOW_ATTRIBUTES_FLAGS(0));
        assert_eq!(live_alpha, alpha_70);

        registry
            .restore_window(target.id())
            .expect("restore window at end of test");
    }

    // 3. Embedded AutoMoveEngine inside OverlayManager gates idle ticks and cleans up on shutdown.
    {
        let temp_dir = TempDirGuard::new("embedded_auto_move_mgr");
        let mut registry =
            WindowStateRegistry::new(temp_dir.ledger_store()).expect("WindowStateRegistry::new");

        let mut cfg = AppConfig::default();
        cfg.hover_toolbar.enabled = false;
        cfg.pip.auto_move_avoid_content = true;
        cfg.anchors.auto_move_avoid_content = true;
        cfg.anchors.auto_enabled = false;

        let mut mgr = OverlayManager::new(None, &cfg).expect("OverlayManager::new");
        assert!(!mgr.auto_move().has_active_slides());
        assert!(
            !mgr.needs_periodic_ui_tick(&cfg, &registry),
            "embedded AutoMoveEngine must still keep idle CPU at 0.00% when no PiP/Anchor exists"
        );

        let target = ThreadedTargetWindow::spawn(
            "Embedded AutoMove Target",
            RectI32::new(220, 180, 620, 440),
        );
        let _occluder = ThreadedTargetWindow::spawn(
            "Embedded AutoMove Occluder",
            RectI32::new(200, 160, 660, 480),
        );
        mgr.handle_anchor_toggle(target.id(), &cfg, &mut registry)
            .expect("enable manual anchor for auto-move test");
        assert!(mgr.anchors().active_target_hwnds().contains(&target.id()));
        assert!(
            mgr.needs_periodic_ui_tick(&cfg, &registry),
            "active anchor with auto_move_avoid_content=true must request periodic ticks"
        );

        let _ = mgr.on_periodic_ui_tick(1_000, &cfg, &mut registry);
        let _ = mgr.on_periodic_ui_tick(1_050, &cfg, &mut registry);

        mgr.on_window_destroyed(target.id(), &cfg, &mut registry);
        assert!(!mgr.anchors().active_target_hwnds().contains(&target.id()));

        mgr.shutdown_all(&mut registry);
        assert!(!mgr.auto_move().has_active_slides());
        assert!(!mgr.needs_periodic_ui_tick(&cfg, &registry));
    }
}

#[test]
fn spotlight_mask_pixel_alpha_and_100_cycle_acrylic_spotlight_zero_handle_leak() {
    let _guard = SHADER_MANAGER_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());

    let mut d2d = D2dContext::new().expect("D2dContext::new");

    // 1. Verify exact premultiplied alpha inside & outside Circle, ReadingRuler, WindowCutout.
    let circle_spec = SpotlightRenderSpec {
        surface_rect: RectI32::new(0, 0, 200, 200),
        shape: SpotlightShape::Circle,
        dim_opacity: 0.72,
        cursor_screen: Some((100, 100)),
        circle_radius_px: 48.0,
        feather_px: 20.0,
        band_height_px: 64.0,
        laser_ring_enabled: true,
        pulse_progress: Some(0.5),
        cutout_rect_screen: None,
        cutout_corner_radius_px: 0.0,
    };
    let circle_surf = render_spotlight_surface_for_test(&mut d2d, &circle_spec)
        .expect("render circle spotlight");
    assert_eq!(circle_surf.pixel_bgra(100, 100).expect("center")[3], 0);
    assert!(circle_surf.pixel_bgra(10, 10).expect("corner")[3] >= 165);

    let ruler_spec = SpotlightRenderSpec {
        shape: SpotlightShape::ReadingRuler,
        laser_ring_enabled: false,
        pulse_progress: None,
        ..circle_spec.clone()
    };
    let ruler_surf = render_spotlight_surface_for_test(&mut d2d, &ruler_spec)
        .expect("render reading ruler spotlight");
    assert_eq!(ruler_surf.pixel_bgra(100, 100).expect("ruler center")[3], 0);
    assert!(ruler_surf.pixel_bgra(100, 10).expect("above ruler")[3] >= 165);
    assert!(ruler_surf.pixel_bgra(100, 190).expect("below ruler")[3] >= 165);

    let cutout_spec = SpotlightRenderSpec {
        shape: SpotlightShape::WindowCutout,
        cutout_rect_screen: Some(RectI32::new(50, 50, 150, 150)),
        cutout_corner_radius_px: 0.0,
        pulse_progress: None,
        ..circle_spec
    };
    let cutout_surf = render_spotlight_surface_for_test(&mut d2d, &cutout_spec)
        .expect("render window cutout spotlight");
    assert_eq!(cutout_surf.pixel_bgra(100, 100).expect("cutout inside")[3], 0);
    assert!(cutout_surf.pixel_bgra(15, 15).expect("cutout outside")[3] >= 165);

    // 2. 100-cycle AcrylicBackdropManager + SpotlightManager zero USER/GDI handle leak check.
    let temp_dir = TempDirGuard::new("acrylic_spotlight_100_cycles");
    let mut registry =
        WindowStateRegistry::new(temp_dir.ledger_store()).expect("WindowStateRegistry::new");
    let config = AppConfig::default();
    let target = ThreadedTargetWindow::spawn(
        "100-Cycle Acrylic & Spotlight Target",
        RectI32::new(160, 160, 520, 420),
    );
    let mut acrylic = AcrylicBackdropManager::new();
    let mut spotlight = SpotlightManager::new();

    // Warm up 1 cycle so singleton D2D/system resources stabilize before taking baseline handle count.
    let _ = acrylic
        .set_acrylic(&mut d2d, target.id(), true, &config, &mut registry)
        .expect("warmup acrylic on");
    let _ = acrylic
        .set_acrylic(&mut d2d, target.id(), false, &config, &mut registry)
        .expect("warmup acrylic off");
    let _ = spotlight
        .set_window_spotlight(
            &mut d2d,
            target.id(),
            ToggleOrSet::Set(true),
            &config,
            &mut registry,
            1_000,
            Some((300, 260)),
            |_| None,
            |_| None,
        )
        .expect("warmup spotlight on");
    let _ = spotlight
        .set_window_spotlight(
            &mut d2d,
            target.id(),
            ToggleOrSet::Set(false),
            &config,
            &mut registry,
            1_010,
            None,
            |_| None,
            |_| None,
        )
        .expect("warmup spotlight off");
    pump_thread_messages();

    let proc_handle = unsafe { GetCurrentProcess() };
    let baseline_user = unsafe { GetGuiResources(proc_handle, GR_USEROBJECTS) };
    let baseline_gdi = unsafe { GetGuiResources(proc_handle, GR_GDIOBJECTS) };

    for i in 0..100_u64 {
        let now = 2_000 + i * 20;
        let _ = acrylic
            .set_acrylic(&mut d2d, target.id(), true, &config, &mut registry)
            .expect("cycle acrylic on");
        let _ = acrylic
            .set_acrylic(&mut d2d, target.id(), false, &config, &mut registry)
            .expect("cycle acrylic off");

        let _ = spotlight
            .set_window_spotlight(
                &mut d2d,
                target.id(),
                ToggleOrSet::Set(true),
                &config,
                &mut registry,
                now,
                Some((280 + (i as i32 % 40), 250)),
                |_| None,
                |_| None,
            )
            .expect("cycle spotlight on");
        let _ = spotlight
            .set_window_spotlight(
                &mut d2d,
                target.id(),
                ToggleOrSet::Set(false),
                &config,
                &mut registry,
                now + 10,
                None,
                |_| None,
                |_| None,
            )
            .expect("cycle spotlight off");
        pump_thread_messages();
    }

    spotlight.shutdown_all(&mut registry);
    acrylic.shutdown_all(&mut registry);
    pump_thread_messages();

    let final_user = unsafe { GetGuiResources(proc_handle, GR_USEROBJECTS) };
    let final_gdi = unsafe { GetGuiResources(proc_handle, GR_GDIOBJECTS) };
    assert!(
        final_user <= baseline_user + 4,
        "100-cycle Acrylic+Spotlight leaked USER handles: baseline={baseline_user}, final={final_user}"
    );
    assert!(
        final_gdi <= baseline_gdi + 4,
        "100-cycle Acrylic+Spotlight leaked GDI handles: baseline={baseline_gdi}, final={final_gdi}"
    );
    assert!(registry.is_empty());
}

#[test]
fn spotlight_respects_default_scope_cleanly_turns_off_and_confines_reading_ruler_to_window() {
    let _guard = SHADER_MANAGER_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());

    let temp_dir = TempDirGuard::new("spotlight_scope_toggle_off");
    let mut registry =
        WindowStateRegistry::new(temp_dir.ledger_store()).expect("WindowStateRegistry::new");
    let mut d2d = D2dContext::new().expect("D2dContext::new");
    let target = ThreadedTargetWindow::spawn(
        "Spotlight Scope & Ruler Target",
        RectI32::new(240, 180, 680, 500),
    );
    let mut cfg = AppConfig::default();
    assert!(!cfg.spotlight.laser_ring_enabled);

    let mut spotlight = SpotlightManager::new();

    // 1. When default_scope = Desktop, ToggleSpotlight activates full desktop (monitor surfaces only).
    cfg.spotlight.default_scope = SpotlightScope::Desktop;
    let on = spotlight
        .handle_spotlight_command(
            &mut d2d,
            Some(target.id()),
            ToggleOrSet::Toggle,
            &cfg,
            &mut registry,
            100,
            Some((400, 320)),
            |_| None,
            |_| None,
        )
        .expect("toggle spotlight on with Desktop default scope");
    assert!(on);
    assert!(spotlight.is_desktop_active());
    assert!(!spotlight.is_window_enabled(target.id()));
    assert!(!spotlight.pool().monitor_surface_hwnds().is_empty());
    assert!(spotlight.pool().window_surface_hwnd_for(target.id()).is_none());

    // 2. Calling ToggleSpotlight again turns off Desktop spotlight cleanly (0 visible surfaces).
    let off = spotlight
        .handle_spotlight_command(
            &mut d2d,
            Some(target.id()),
            ToggleOrSet::Toggle,
            &cfg,
            &mut registry,
            120,
            Some((400, 320)),
            |_| None,
            |_| None,
        )
        .expect("toggle spotlight off from Desktop scope");
    assert!(!off);
    assert!(!spotlight.is_desktop_active());
    assert!(!spotlight.is_any_active());
    assert_eq!(spotlight.active_surface_count(), 0);
    assert!(spotlight.pool().monitor_surface_hwnds().is_empty());

    // 3. Switch via toolbar from Desktop -> Window while ReadingRuler is active: clears monitors and
    // confines ReadingRuler surface strictly to the target window bounds.
    cfg.spotlight.default_scope = SpotlightScope::Window;
    cfg.spotlight.default_shape = SpotlightShape::ReadingRuler;
    spotlight
        .switch_scope_from_toolbar(
            &mut d2d,
            SpotlightScope::Desktop,
            Some(target.id()),
            140,
            Some((400, 320)),
            &cfg,
            &mut registry,
            |_| None,
            |_| None,
        )
        .expect("switch toolbar scope -> Desktop");
    assert!(spotlight.is_desktop_active());
    assert!(!spotlight.pool().monitor_surface_hwnds().is_empty());

    spotlight
        .switch_scope_from_toolbar(
            &mut d2d,
            SpotlightScope::Window,
            Some(target.id()),
            160,
            Some((400, 320)),
            &cfg,
            &mut registry,
            |_| None,
            |_| None,
        )
        .expect("switch toolbar scope -> Window");
    assert!(!spotlight.is_desktop_active());
    assert!(spotlight.is_window_enabled(target.id()));
    assert!(
        spotlight.pool().monitor_surface_hwnds().is_empty(),
        "switching back to Window must clear all full-desktop monitor surfaces"
    );
    let win_surface = spotlight
        .pool()
        .window_surface_hwnd_for(target.id())
        .expect("window-scoped ReadingRuler surface");
    let win_rect = get_window_rect_raw(win_surface).expect("window ruler surface rect");
    let target_bounds = get_extended_frame_bounds(target.id()).expect("target extended bounds");
    assert_eq!(
        win_rect, target_bounds,
        "window-scoped ReadingRuler surface must match target window bounds"
    );

    // 4. Toggle off from Window scope shuts down spotlight completely.
    let off_win = spotlight
        .handle_spotlight_command(
            &mut d2d,
            Some(target.id()),
            ToggleOrSet::Toggle,
            &cfg,
            &mut registry,
            180,
            Some((400, 320)),
            |_| None,
            |_| None,
        )
        .expect("toggle off Window ReadingRuler");
    assert!(!off_win);
    assert!(!spotlight.is_any_active());
    assert_eq!(spotlight.active_surface_count(), 0);
    assert!(spotlight.pool().window_surface_hwnd_for(target.id()).is_none());

    spotlight.shutdown_all(&mut registry);
}

#[test]
fn cutout_clears_monitors_without_owner_and_toggle_dark_uses_quick_preset_or_clears_all() {
    let _guard = SHADER_MANAGER_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());

    {
        let temp_dir = TempDirGuard::new("cutout_and_quick_preset");
        let mut registry =
            WindowStateRegistry::new(temp_dir.ledger_store()).expect("WindowStateRegistry::new");
        let mut d2d = D2dContext::new().expect("D2dContext::new");
    let target = ThreadedTargetWindow::spawn(
        "Quick Preset & Cutout Target",
        RectI32::new(260, 200, 700, 520),
    );

    // 1. AutoDimInactive / WindowCutout with no visible foreground owner must NOT black out screen.
    let mut cfg = AppConfig::default();
    cfg.hover_toolbar.enabled = false;
    cfg.spotlight.default_scope = SpotlightScope::Desktop;
    cfg.spotlight.default_shape = SpotlightShape::AutoDimInactive;
    cfg.spotlight.auto_dim_inactive_enabled = true;

    let mut spotlight = SpotlightManager::new();
    spotlight.on_foreground_changed(
        &mut d2d,
        None,
        false,
        100,
        &cfg,
        &registry,
        |_| None,
        |_| None,
    );
    assert!(
        spotlight.pool().monitor_surface_hwnds().is_empty(),
        "AutoDimInactive without an eligible foreground owner must clear monitor surfaces instead of blacking out the screen"
    );

    spotlight.on_foreground_changed(
        &mut d2d,
        Some(target.id()),
        false,
        120,
        &cfg,
        &registry,
        |_| None,
        |_| None,
    );
    assert!(
        !spotlight.pool().monitor_surface_hwnds().is_empty(),
        "valid foreground window must create cutout monitor surfaces"
    );

    // Switching focus to desktop/taskbar/excluded window (`None`) removes the dark cutout veil immediately.
    spotlight.on_foreground_changed(
        &mut d2d,
        None,
        false,
        140,
        &cfg,
        &registry,
        |_| None,
        |_| None,
    );
        assert!(
            spotlight.pool().monitor_surface_hwnds().is_empty(),
            "clearing foreground target must clear cutout monitor surfaces"
        );
        spotlight.shutdown_all(&mut registry);
    }

    // 2. ToggleDark (`WindowAction::ToggleDark` -> `handle_toggle_quick_filter_or_clear`) applies
    //    `quick_shader_preset` when inactive and cleanly clears PaperTint / Acrylic when already active.
    {
        let temp_dir = TempDirGuard::new("quick_preset_toggle");
        let mut init_cfg = AppConfig::default();
        init_cfg.hover_toolbar.enabled = false;
        init_cfg.spotlight.auto_dim_inactive_enabled = false;
        init_cfg.filters.quick_shader_preset = WindowShaderEffects {
            smart_dark: true,
            monochrome: false,
            paper_tint: true,
            dimmer: false,
        };
        let target = ThreadedTargetWindow::spawn(
            "Quick Preset Target",
            RectI32::new(260, 200, 700, 520),
        );
        let spawn_opts = KernelSpawnOptions {
            initial_config: Arc::new(init_cfg.clone()),
            ledger_store: temp_dir.ledger_store(),
            excluded_pid: None,
            reconcile_crash_ledger: false,
            on_overlay_config_mutation: None,
            on_remembered_app_state_changed: None,
        };
        let kernel = KernelHandle::spawn(spawn_opts, |cfg| OverlayManager::new(None, cfg))
            .expect("KernelHandle::spawn for quick preset test");

        if kernel.gpu_adapter().is_some_and(|g| g.d3d11_supported) {
            kernel
                .act_on_window(target.id(), WindowAction::ToggleDark)
                .expect("activate quick_shader_preset");
            let profiles_on = kernel
                .query_managed_profiles()
                .expect("query profiles after ToggleDark on");
            let snap_on = profiles_on
                .get(&target.id())
                .expect("target profile present after ToggleDark on");
            assert_eq!(
                snap_on.shader_effects,
                init_cfg.filters.quick_shader_preset,
                "ToggleDark on idle window must apply filters.quick_shader_preset"
            );

            kernel
                .act_on_window(target.id(), WindowAction::ToggleDark)
                .expect("clear active quick preset");
            let stats_off = kernel.query_stats().expect("query stats after ToggleDark off");
            assert_eq!(
                stats_off.filter_overlay_count, 0,
                "ToggleDark on filtered window must disable all active shader effects"
            );
        }

        // Even when only Acrylic is active, clicking the main Visual Filter toggle clears Acrylic cleanly.
        kernel
            .act_on_window(
                target.id(),
                WindowAction::SetWindowFilter(WindowFilterToggleKind::Acrylic, true),
            )
            .expect("enable Acrylic");
        assert_eq!(
            kernel.query_stats().expect("stats after Acrylic").filter_overlay_count,
            1
        );

        kernel
            .act_on_window(target.id(), WindowAction::ToggleDark)
            .expect("ToggleDark clears active Acrylic");
        assert_eq!(
            kernel
                .query_stats()
                .expect("stats after ToggleDark clears Acrylic")
                .filter_overlay_count,
            0
        );

        kernel.shutdown().expect("shutdown quick preset kernel");
    }
}

#[test]
fn overlay_manager_live_toggles_allow_screen_capture_across_overlays() {
    let _guard = SHADER_MANAGER_TEST_LOCK
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    ensure_dpi_aware();

    let temp_dir = TempDirGuard::new("allow_screen_capture_toggle");
    let mut registry = WindowStateRegistry::new(temp_dir.ledger_store()).expect("WindowStateRegistry");

    let mut config = AppConfig::default();
    assert!(config.general.allow_screen_capture);
    config.hover_toolbar.enabled = false;
    config.pip.hide_original_window = false;

    let target =
        ThreadedTargetWindow::spawn("Capture Toggle Target", RectI32::new(220, 180, 700, 520));
    let _occluder = ThreadedTargetWindow::spawn(
        "Capture Toggle Occluder",
        RectI32::new(200, 160, 720, 540),
    );

    let mut manager = OverlayManager::new(None, &config).expect("OverlayManager::new");
    let d3d_ok = manager.query_gpu_adapter().is_some_and(|g| g.d3d11_supported);

    if d3d_ok {
        manager
            .handle_window_filter_action(
                target.id(),
                WindowFilterToggleKind::SmartDark,
                lumapane_win32::ToggleOrSet::Set(true),
                &config,
                &mut registry,
            )
            .expect("enable SmartDark filter");
    }
    manager
        .handle_pip_action(
            target.id(),
            lumapane_win32::PipOverlayAction::Toggle { crop: None },
            &config,
            &mut registry,
        )
        .expect("enable PiP overlay");
    manager
        .handle_anchor_toggle(target.id(), &config, &mut registry)
        .expect("enable manual anchor");

    let pip_hwnd = manager
        .pip()
        .pip_session_snapshot(target.id())
        .expect("pip snapshot")
        .pip_hwnd;
    let anchor_hwnd = manager
        .anchors()
        .anchor_hwnd_for(target.id());
    let filter_hwnd = manager
        .filters()
        .and_then(|f| f.filter_overlay_hwnd_for(target.id()));

    let query_affinity = |id: HwndId| -> u32 {
        let mut aff = 0_u32;
        unsafe { GetWindowDisplayAffinity(hwnd_from_id(id), &mut aff) }
            .expect("GetWindowDisplayAffinity");
        aff
    };

    assert_eq!(query_affinity(pip_hwnd), WDA_NONE.0);
    if let Some(ah) = anchor_hwnd {
        assert_eq!(query_affinity(ah), WDA_NONE.0);
    }
    if let Some(fh) = filter_hwnd {
        assert_eq!(query_affinity(fh), WDA_NONE.0);
    }

    config.general.allow_screen_capture = false;
    manager.on_config_updated(&config, &mut registry);
    assert_eq!(query_affinity(pip_hwnd), WDA_EXCLUDEFROMCAPTURE.0);
    if let Some(ah) = anchor_hwnd {
        assert_eq!(query_affinity(ah), WDA_EXCLUDEFROMCAPTURE.0);
    }
    if let Some(fh) = filter_hwnd {
        assert_eq!(query_affinity(fh), WDA_EXCLUDEFROMCAPTURE.0);
    }

    config.general.allow_screen_capture = true;
    manager.on_config_updated(&config, &mut registry);
    assert_eq!(query_affinity(pip_hwnd), WDA_NONE.0);
    if let Some(ah) = anchor_hwnd {
        assert_eq!(query_affinity(ah), WDA_NONE.0);
    }
    if let Some(fh) = filter_hwnd {
        assert_eq!(query_affinity(fh), WDA_NONE.0);
    }

    manager.shutdown_all(&mut registry);
    let _ = registry.restore_all_windows();
}

#[test]
fn smart_dark_hlsl_cleartype_subpixel_text_and_yellow_cell_glare_regression() {
    let _guard = SHADER_MANAGER_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());

    let hw_ctx = D3d11Context::new().expect("hardware D3d11Context");
    let warp_ctx = D3d11Context::new_warp_for_test().expect("WARP D3d11Context");

    let size = PixelSize {
        width: 128,
        height: 64,
    };
    let mut bgra = vec![0xFF_u8; (size.width * size.height * 4) as usize];
    let set_rgb = |buf: &mut [u8], x: u32, y: u32, r: u8, g: u8, b: u8| {
        let idx = ((y * size.width + x) * 4) as usize;
        buf[idx] = b;
        buf[idx + 1] = g;
        buf[idx + 2] = r;
        buf[idx + 3] = 0xFF;
    };

    // Region A (y = 4..28): Realistic ClearType black vertical stems on #FFFFFF background:
    // 1) 1px dark core at x=20 with warm left fringe x=19 and cool right fringe x=21
    // 2) Subpixel-shifted 1px thin stem at x=36 (warm orange) + x=37 (cool blue)
    // 3) Bold 5px black bar at x=52..57 with single-sided warm left fringe x=51 and cool right fringe x=57
    // 4) Green active tab stem (#107C41) at x=76..78 on #FFFFFF
    for y in 4..28 {
        set_rgb(&mut bgra, 19, y, 242, 184, 122);
        set_rgb(&mut bgra, 20, y, 20, 16, 14);
        set_rgb(&mut bgra, 21, y, 122, 184, 242);

        set_rgb(&mut bgra, 36, y, 217, 64, 26);
        set_rgb(&mut bgra, 37, y, 26, 64, 217);

        set_rgb(&mut bgra, 51, y, 230, 140, 64);
        for x in 52..57 {
            set_rgb(&mut bgra, x, y, 12, 12, 12);
        }
        set_rgb(&mut bgra, 57, y, 64, 140, 230);

        for x in 76..78 {
            set_rgb(&mut bgra, x, y, 0x10, 0x7C, 0x41);
        }
    }

    // Region B (x = 12..100, y = 36..60): Bright yellow spreadsheet highlight cell (#F5F078)
    // containing a 2px dark glyph stem (#202020) at x = 50..52, y = 42..54.
    for y in 36..60 {
        for x in 12..100 {
            set_rgb(&mut bgra, x, y, 0xF5, 0xF0, 0x78);
        }
    }
    for y in 42..54 {
        for x in 50..52 {
            set_rgb(&mut bgra, x, y, 0x20, 0x20, 0x20);
        }
    }

    let smart_dark_fx = WindowShaderEffects {
        smart_dark: true,
        ..WindowShaderEffects::default()
    };
    let dark_cfg = FiltersConfig {
        dark_smart_preserve_images: true,
        ..Default::default()
    };

    for (label, ctx) in [("hardware", &hw_ctx), ("warp", &warp_ctx)] {
        let filter_mgr = FilterOverlayManager::new(ctx).expect("FilterOverlayManager::new");
        let src = ctx
            .create_texture_from_bgra_bytes(size, &bgra)
            .expect("upload ClearType synthetic texture");
        let dst = GpuTextureSurface::new(ctx, size).expect("allocate dst texture");

        filter_mgr
            .render_effects_offscreen(ctx, &src, &dst, smart_dark_fx, &dark_cfg, false, None)
            .expect("render SmartDark on ClearType synthetic surface");
        let out = ctx
            .readback_texture_bgra(dst.texture())
            .expect("readback ClearType dark output");

        // 1. Thin 1px ClearType stroke core must become solid bright off-white (never hollow black).
        let core_1px = pixel_bgra(&out, size.width, 20, 16);
        let core_1px_luma = srgb_luminance(core_1px);
        assert!(
            core_1px_luma > 0.78,
            "[{label}] ClearType 1px stroke core must invert cleanly (> 0.78), got {core_1px_luma:.4} ({core_1px:?})"
        );

        // 2. Left ClearType fringe (R>G>B on white) must invert to B>G>R dark-mode subpixel polarity.
        let left_fringe = pixel_bgra(&out, size.width, 19, 16);
        assert!(
            left_fringe[0] > left_fringe[1] && left_fringe[1] > left_fringe[2],
            "[{label}] inverted ClearType left fringe must flip to B > G > R, got BGRA={left_fringe:?}"
        );
        let right_fringe = pixel_bgra(&out, size.width, 21, 16);
        assert!(
            right_fringe[2] > right_fringe[1] && right_fringe[1] > right_fringe[0],
            "[{label}] inverted ClearType right fringe must flip to R > G > B, got BGRA={right_fringe:?}"
        );

        // 3. Subpixel-shifted 1px thin stem must stay bright and readable instead of turning dark.
        let thin_left = pixel_bgra(&out, size.width, 36, 16);
        let thin_right = pixel_bgra(&out, size.width, 37, 16);
        assert!(
            srgb_luminance(thin_left) > 0.45 && srgb_luminance(thin_right) > 0.45,
            "[{label}] subpixel-shifted ClearType stem must invert brightly, got left={thin_left:?} right={thin_right:?}"
        );

        // 4. Bold 5px stroke single-sided left ClearType fringe must also flip cleanly without bright halo.
        let bold_fringe = pixel_bgra(&out, size.width, 51, 16);
        let bold_core = pixel_bgra(&out, size.width, 54, 16);
        assert!(
            bold_fringe[0] > bold_fringe[2] && srgb_luminance(bold_core) > 0.80,
            "[{label}] bold stroke ClearType edge & core must invert cleanly, got fringe={bold_fringe:?} core={bold_core:?}"
        );

        // 5. Green UI accent text (#107C41) must remain green (not inverted to magenta).
        let green_tab = pixel_bgra(&out, size.width, 76, 16);
        assert!(
            green_tab[1] > green_tab[2] + 20 && green_tab[1] > green_tab[0] + 10,
            "[{label}] green UI text must preserve green hue, got BGRA={green_tab:?}"
        );

        // 6. Bright yellow cell (#F5F078) must be glare-softened while keeping dark text inside readable.
        let yellow_bg = pixel_bgra(&out, size.width, 28, 48);
        let yellow_luma = srgb_luminance(yellow_bg);
        let yellow_text = pixel_bgra(&out, size.width, 50, 48);
        let yellow_text_luma = srgb_luminance(yellow_text);
        assert!(
            yellow_luma < 0.78
                && yellow_luma > 0.45
                && yellow_bg[2] > yellow_bg[0] + 40
                && yellow_bg[1] > yellow_bg[0] + 40,
            "[{label}] bright yellow cell should soften glare while preserving warm yellow, got luma={yellow_luma:.4} ({yellow_bg:?})"
        );
        assert!(
            yellow_text_luma < 0.25,
            "[{label}] dark text inside yellow cell must remain dark and readable, got luma={yellow_text_luma:.4} ({yellow_text:?})"
        );
    }
}

#[test]
fn acrylic_backdrop_uses_non_layered_dwm_surface_and_switches_tones_cleanly() {
    let _guard = SHADER_MANAGER_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    ensure_dpi_aware();

    let temp_dir = TempDirGuard::new("acrylic_dwm_surface_check");
    let mut registry =
        WindowStateRegistry::new(temp_dir.ledger_store()).expect("WindowStateRegistry::new");
    let mut d2d = D2dContext::new().expect("D2dContext::new");
    let mut acrylic_mgr = AcrylicBackdropManager::new();
    let mut config = AppConfig::default();

    let target = ThreadedTargetWindow::spawn(
        "Acrylic NonLayered Verification Target",
        RectI32::new(200, 180, 620, 460),
    );

    assert!(
        acrylic_mgr
            .set_acrylic(&mut d2d, target.id(), true, &config, &mut registry)
            .expect("enable AcrylicBackdrop")
    );
    let backdrop_hwnd = acrylic_mgr
        .backdrop_hwnd_for(target.id())
        .expect("backdrop hwnd");
    let backdrop_ex = unsafe { GetWindowLongPtrW(hwnd_from_id(backdrop_hwnd), GWL_EXSTYLE) } as u32;

    assert_eq!(
        backdrop_ex & WS_EX_LAYERED.0,
        0,
        "LumaPane.AcrylicBackdrop must NOT use WS_EX_LAYERED/UpdateLayeredWindow so DWM Acrylic blur composes live"
    );
    assert_ne!(
        backdrop_ex & windows::Win32::UI::WindowsAndMessaging::WS_EX_TRANSPARENT.0,
        0
    );
    assert_ne!(
        backdrop_ex & windows::Win32::UI::WindowsAndMessaging::WS_EX_NOACTIVATE.0,
        0
    );
    assert_ne!(
        backdrop_ex & windows::Win32::UI::WindowsAndMessaging::WS_EX_TOOLWINDOW.0,
        0
    );

    assert_eq!(
        acrylic_mgr.is_composition_acrylic_active_for(target.id()),
        Some(true),
        "Windows.UI.Composition HostBackdropBrush + GaussianBlur must activate on Win10/11"
    );
    let initial_redraws = acrylic_mgr
        .redraw_count_for(target.id())
        .expect("initial redraw count");
    assert!(initial_redraws >= 1);

    // Pure sync with unchanged geometry, blur radius, & tone must not redundantly rebuild brush.
    acrylic_mgr
        .sync_window(&mut d2d, target.id(), &config, &registry)
        .expect("idempotent sync_window");
    assert_eq!(acrylic_mgr.redraw_count_for(target.id()), Some(initial_redraws));

    // Switching AcrylicBlurRadius across 0px (clear glass), 8px (native light frost), and
    // 32px (incremental GaussianBlur) must refresh Composition visuals cleanly.
    for (radius, expected_redraws) in [
        (0_u8, initial_redraws + 1),
        (8_u8, initial_redraws + 2),
        (32_u8, initial_redraws + 3),
    ] {
        config.filters.acrylic_blur_radius = radius;
        acrylic_mgr
            .on_config_updated(&mut d2d, &config, &mut registry)
            .expect("switch acrylic_blur_radius");
        assert_eq!(
            acrylic_mgr.redraw_count_for(target.id()),
            Some(expected_redraws)
        );
        assert_eq!(
            acrylic_mgr.is_composition_acrylic_active_for(target.id()),
            Some(true)
        );
    }
    let after_32_blur = initial_redraws + 3;

    // Switching AcrylicTone must refresh the backdrop composition tint cleanly.
    config.filters.acrylic_tone = lumapane_core::AcrylicTone::AuroraBlue;
    acrylic_mgr
        .on_config_updated(&mut d2d, &config, &mut registry)
        .expect("switch to AuroraBlue");
    let after_blue = acrylic_mgr
        .redraw_count_for(target.id())
        .expect("redraw count after AuroraBlue");
    assert_eq!(after_blue, after_32_blur + 1);

    config.filters.acrylic_tone = lumapane_core::AcrylicTone::FrostedDark;
    acrylic_mgr
        .on_config_updated(&mut d2d, &config, &mut registry)
        .expect("switch to FrostedDark");
    assert_eq!(
        acrylic_mgr.redraw_count_for(target.id()),
        Some(after_blue + 1)
    );
    assert!(
        acrylic_mgr.liquid_rim_hwnd_for(target.id()).is_none(),
        "Non-LiquidGlass tone must not spawn LumaPane.AcrylicLiquidRim"
    );

    // Switching to LiquidGlass spawns the click-through Direct2D specular bevel rim above target,
    // caches its DIB across pure sync/move ticks, and destroys it immediately when switching away.
    config.filters.acrylic_tone = lumapane_core::AcrylicTone::LiquidGlass;
    acrylic_mgr
        .on_config_updated(&mut d2d, &config, &mut registry)
        .expect("switch to LiquidGlass");
    let rim_hwnd = acrylic_mgr
        .liquid_rim_hwnd_for(target.id())
        .expect("LiquidGlass must spawn LumaPane.AcrylicLiquidRim");
    assert!(is_valid_window(rim_hwnd));
    assert_eq!(
        acrylic_mgr.liquid_rim_redraw_count_for(target.id()),
        Some(1),
        "LiquidGlass specular rim must render once on creation"
    );
    acrylic_mgr
        .sync_window(&mut d2d, target.id(), &config, &registry)
        .expect("steady-state sync_window must hit rim cache");
    assert_eq!(
        acrylic_mgr.liquid_rim_redraw_count_for(target.id()),
        Some(1),
        "Steady-state sync must skip Direct2D rim redraw"
    );

    config.filters.acrylic_tone = lumapane_core::AcrylicTone::FrostedLight;
    acrylic_mgr
        .on_config_updated(&mut d2d, &config, &mut registry)
        .expect("switch back to FrostedLight");
    assert!(acrylic_mgr.liquid_rim_hwnd_for(target.id()).is_none());
    assert!(!is_valid_window(rim_hwnd));

    acrylic_mgr.shutdown_all(&mut registry);
    assert!(!is_valid_window(backdrop_hwnd));
    assert!(registry.is_empty());
}

unsafe extern "system" fn striped_bg_wnd_proc(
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
                let mut rc = RECT::default();
                let _ = unsafe { GetClientRect(hwnd, &mut rc) };
                // Alternating 8px high-contrast vertical crimson (#FF2040) and cyan (#00E5FF) stripes
                let red_brush = unsafe { CreateSolidBrush(COLORREF(0x0040_20FF)) };
                let cyan_brush = unsafe { CreateSolidBrush(COLORREF(0x00FF_E500)) };
                let mut x = rc.left;
                let mut toggle = false;
                while x < rc.right {
                    let stripe = RECT {
                        left: x,
                        top: rc.top,
                        right: (x + 8).min(rc.right),
                        bottom: rc.bottom,
                    };
                    let brush = if toggle { cyan_brush } else { red_brush };
                    if !brush.is_invalid() && !brush.0.is_null() {
                        let _ = unsafe { FillRect(hdc, &stripe, brush) };
                    }
                    toggle = !toggle;
                    x += 8;
                }
                if !red_brush.is_invalid() && !red_brush.0.is_null() {
                    let _ = unsafe { DeleteObject(HGDIOBJ(red_brush.0)) };
                }
                if !cyan_brush.is_invalid() && !cyan_brush.0.is_null() {
                    let _ = unsafe { DeleteObject(HGDIOBJ(cyan_brush.0)) };
                }
            }
            let _ = unsafe { EndPaint(hwnd, &ps) };
            LRESULT(0)
        }
        WM_TEST_DESTROY => {
            let _ = unsafe { DestroyWindow(hwnd) };
            LRESULT(0)
        }
        WM_NCDESTROY => {
            unsafe {
                PostQuitMessage(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn capture_desktop_region_bgra(rect: RectI32) -> Option<Vec<u8>> {
    use windows::Win32::Graphics::Gdi::{
        BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, GetDC, ReleaseDC, SelectObject,
        BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, SRCCOPY,
    };

    let w = rect.width();
    let h = rect.height();
    if w <= 0 || h <= 0 {
        return None;
    }

    let screen_dc = unsafe { GetDC(HWND::default()) };
    if screen_dc.is_invalid() || screen_dc.0.is_null() {
        return None;
    }
    let mem_dc = unsafe { CreateCompatibleDC(screen_dc) };
    if mem_dc.is_invalid() || mem_dc.0.is_null() {
        let _ = unsafe { ReleaseDC(HWND::default(), screen_dc) };
        return None;
    }

    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
    let dib = unsafe { CreateDIBSection(mem_dc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0) }.ok();
    let out = if let (Some(hbm), false) = (dib, bits.is_null()) {
        let old = unsafe { SelectObject(mem_dc, HGDIOBJ(hbm.0)) };
        let ok = unsafe {
            BitBlt(
                mem_dc,
                0,
                0,
                w,
                h,
                screen_dc,
                rect.left,
                rect.top,
                SRCCOPY,
            )
        }
        .is_ok();
        let bytes = if ok {
            let len = (w as usize) * (h as usize) * 4;
            Some(unsafe { std::slice::from_raw_parts(bits.cast::<u8>(), len) }.to_vec())
        } else {
            None
        };
        let _ = unsafe { SelectObject(mem_dc, old) };
        let _ = unsafe { DeleteObject(HGDIOBJ(hbm.0)) };
        bytes
    } else {
        None
    };

    let _ = unsafe { DeleteDC(mem_dc) };
    let _ = unsafe { ReleaseDC(HWND::default(), screen_dc) };
    out
}

fn measure_stripe_red_contrast_and_luma(bgra: &[u8], w: u32, h: u32) -> (f32, f32, f32, f32) {
    let mut diff_sum = 0.0_f64;
    let mut diff_cnt = 0_usize;
    let mut luma_sum = 0.0_f64;
    let mut r_sum = 0.0_f64;
    let mut b_sum = 0.0_f64;
    let mut px_cnt = 0_usize;

    for y in 0..h {
        for x in 0..w {
            let px = pixel_bgra(bgra, w, x, y);
            luma_sum += f64::from(srgb_luminance(px));
            r_sum += f64::from(px[2]);
            b_sum += f64::from(px[0]);
            px_cnt += 1;
            if x + 8 < w {
                let px2 = pixel_bgra(bgra, w, x + 8, y);
                diff_sum += f64::from((i32::from(px[2]) - i32::from(px2[2])).abs());
                diff_cnt += 1;
            }
        }
    }
    let avg_diff = if diff_cnt == 0 {
        0.0
    } else {
        (diff_sum / diff_cnt as f64) as f32
    };
    let avg_luma = if px_cnt == 0 {
        0.0
    } else {
        (luma_sum / px_cnt as f64) as f32
    };
    let avg_r = if px_cnt == 0 {
        0.0
    } else {
        (r_sum / px_cnt as f64) as f32
    };
    let avg_b = if px_cnt == 0 {
        0.0
    } else {
        (b_sum / px_cnt as f64) as f32
    };
    (avg_diff, avg_luma, avg_r, avg_b)
}

#[test]
fn acrylic_backdrop_live_dwm_gaussian_blur_pixel_verification() {
    let _guard = SHADER_MANAGER_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    ensure_dpi_aware();

    // Spawn a topmost striped colorful background window directly with WS_EX_TOPMOST.
    let bg_rect = RectI32::new(420, 220, 820, 500);
    let bg_win = ThreadedTargetWindow::spawn_with_ex_style(
        "Acrylic Striped Background",
        bg_rect,
        WS_POPUP,
        WS_EX_TOPMOST,
        striped_bg_wnd_proc,
    );
    thread::sleep(Duration::from_millis(140));
    let sample_rect = RectI32::new(
        bg_rect.left + 80,
        bg_rect.top + 80,
        bg_rect.right - 80,
        bg_rect.bottom - 80,
    );
    let sw = sample_rect.width() as u32;
    let sh = sample_rect.height() as u32;

    let Some(base_bytes) = capture_desktop_region_bgra(sample_rect) else {
        return;
    };
    let (base_contrast, base_luma, base_r, base_b) =
        measure_stripe_red_contrast_and_luma(&base_bytes, sw, sh);
    if base_contrast < 100.0 {
        return;
    }

    let temp_dir = TempDirGuard::new("acrylic_live_dwm_blur");
    let mut registry =
        WindowStateRegistry::new(temp_dir.ledger_store()).expect("WindowStateRegistry::new");
    let mut d2d = D2dContext::new().expect("D2dContext::new");
    let mut acrylic_mgr = AcrylicBackdropManager::new();
    let mut config = AppConfig::default();
    config.filters.acrylic_opacity_percent = 35;
    config.filters.acrylic_tone = lumapane_core::AcrylicTone::FrostedLight;
    config.filters.acrylic_blur_radius = 0;

    let target = ThreadedTargetWindow::spawn_with_ex_style(
        "Acrylic Live Blur Target",
        bg_rect,
        WS_POPUP,
        WS_EX_TOPMOST,
        multi_region_target_wnd_proc,
    );
    thread::sleep(Duration::from_millis(100));

    acrylic_mgr
        .set_acrylic(&mut d2d, target.id(), true, &config, &mut registry)
        .expect("enable AcrylicBackdrop for live DWM blur check");
    // Ensure Z-order is target -> backdrop -> bg_win, and pump the STA thread message loop so
    // Windows.UI.Composition DispatcherQueue commits its visual tree immediately.
    if let Some(bh) = acrylic_mgr.backdrop_hwnd_for(target.id()) {
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::SetWindowPos(
                bg_win.raw(),
                hwnd_from_id(bh),
                0,
                0,
                0,
                0,
                windows::Win32::UI::WindowsAndMessaging::SWP_NOMOVE
                    | windows::Win32::UI::WindowsAndMessaging::SWP_NOSIZE
                    | windows::Win32::UI::WindowsAndMessaging::SWP_NOACTIVATE,
            );
        }
    }
    let pump_sleep = |ms: u64| {
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(ms) {
            pump_thread_messages();
            thread::sleep(Duration::from_millis(12));
        }
    };
    pump_sleep(220);

    let blur0_bytes = capture_desktop_region_bgra(sample_rect).expect("capture blur=0 region");
    let (b0_contrast, b0_luma, b0_r, b0_b) =
        measure_stripe_red_contrast_and_luma(&blur0_bytes, sw, sh);

    config.filters.acrylic_blur_radius = 6;
    acrylic_mgr
        .on_config_updated(&mut d2d, &config, &mut registry)
        .expect("switch to blur=6px");
    pump_sleep(220);
    let b6_bytes = capture_desktop_region_bgra(sample_rect).expect("capture blur=6px region");
    let (b6_contrast, b6_luma, b6_r, b6_b) =
        measure_stripe_red_contrast_and_luma(&b6_bytes, sw, sh);

    config.filters.acrylic_blur_radius = 14;
    acrylic_mgr
        .on_config_updated(&mut d2d, &config, &mut registry)
        .expect("switch to blur=14px");
    pump_sleep(220);
    let light_bytes =
        capture_desktop_region_bgra(sample_rect).expect("capture FrostedLight 14px region");
    let (light_contrast, light_luma, light_r, light_b) =
        measure_stripe_red_contrast_and_luma(&light_bytes, sw, sh);

    config.filters.acrylic_blur_radius = 36;
    acrylic_mgr
        .on_config_updated(&mut d2d, &config, &mut registry)
        .expect("switch to blur=36px");
    pump_sleep(220);
    let b36_bytes = capture_desktop_region_bgra(sample_rect).expect("capture blur=36px region");
    let (b36_contrast, b36_luma, b36_r, b36_b) =
        measure_stripe_red_contrast_and_luma(&b36_bytes, sw, sh);

    config.filters.acrylic_tone = lumapane_core::AcrylicTone::FrostedDark;
    config.filters.acrylic_blur_radius = 14;
    acrylic_mgr
        .on_config_updated(&mut d2d, &config, &mut registry)
        .expect("switch to FrostedDark");
    pump_sleep(220);

    let dark_bytes = capture_desktop_region_bgra(sample_rect).expect("capture FrostedDark region");
    let (dark_contrast, dark_luma, dark_r, dark_b) =
        measure_stripe_red_contrast_and_luma(&dark_bytes, sw, sh);

    acrylic_mgr.shutdown_all(&mut registry);

    // Proof of genuine monotonic adjustable blur (0px -> 6px -> 14px -> 36px):
    // 0px clear glass preserves high-frequency stripe contrast, 6px lightly softens it,
    // 14px frosted glass softens further, and 36px collapses high-frequency stripes completely.
    assert!(
        b0_contrast > b6_contrast * 1.15 && b6_contrast > light_contrast * 1.15 && light_contrast >= b36_contrast,
        "Acrylic blur must monotonically soften from 0px -> 6px -> 14px -> 36px! blur0=(c={b0_contrast:.1}, l={b0_luma:.3}, R={b0_r:.1}, B={b0_b:.1}) vs blur6=(c={b6_contrast:.1}, l={b6_luma:.3}, R={b6_r:.1}, B={b6_b:.1}) vs blur14=(c={light_contrast:.1}, l={light_luma:.3}, R={light_r:.1}, B={light_b:.1}) vs blur36=(c={b36_contrast:.1}, l={b36_luma:.3}, R={b36_r:.1}, B={b36_b:.1})"
    );

    // Proof of genuine DWM Gaussian blur:
    // Without DWM blur (unblurred 35% white target + flat tint over 8px crimson/cyan stripes),
    // horizontal 8px red-channel contrast remains > 100. Real DWM Acrylic Gaussian blur smears
    // 8px stripes smoothly so contrast collapses dramatically while still transmitting color/light.
    assert!(
        light_contrast < base_contrast * 0.25,
        "FrostedLight AcrylicBackdrop must genuinely DWM-blur 8px stripes! base=(contrast={base_contrast:.1}, luma={base_luma:.3}, R={base_r:.1}, B={base_b:.1}) vs light=(contrast={light_contrast:.1}, luma={light_luma:.3}, R={light_r:.1}, B={light_b:.1})"
    );
    assert!(
        dark_contrast < base_contrast * 0.25,
        "FrostedDark AcrylicBackdrop must genuinely DWM-blur 8px stripes! dark=(contrast={dark_contrast:.1}, luma={dark_luma:.3}, R={dark_r:.1}, B={dark_b:.1})"
    );
    assert!(
        light_luma > dark_luma + 0.05,
        "FrostedLight must be measurably brighter than FrostedDark: light_luma={light_luma:.3} vs dark_luma={dark_luma:.3} (light R={light_r:.1}/B={light_b:.1}, dark R={dark_r:.1}/B={dark_b:.1})"
    );
}
