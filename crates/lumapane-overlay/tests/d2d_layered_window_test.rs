use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Once;

use lumapane_core::{HwndId, RectI32};
use lumapane_overlay::d2d::{
    d2d_color_from_hex, d2d_color_rgba, D2dContext, PixelSize, PremultipliedDibSurface,
    MAX_DIB_DIMENSION_PX,
};
use lumapane_overlay::layered_hwnd::{
    LayeredInputEvent, LayeredSurfaceWindow, LayeredWindowOptions, OverlayMouseButton,
    MAX_INPUT_QUEUE_CAPACITY,
};
use lumapane_win32::dpi::id_from_hwnd;
use lumapane_win32::error::Win32Error;
use lumapane_win32::window::{
    get_window_class_name, get_window_rect_raw, is_eligible_target_window,
    is_eligible_target_window_with_pid_policy, LUMAPANE_OVERLAY_CLASS_PREFIX,
};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::{D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_ROUNDED_RECT};
use windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{GetCurrentProcess, GetGuiResources, GR_GDIOBJECTS};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetForegroundWindow,
    GetWindowDisplayAffinity, GetWindowLongPtrW, IsWindow, IsWindowVisible, PeekMessageW,
    RegisterClassW, SendMessageW, SetForegroundWindow, ShowWindow, TranslateMessage,
    UnregisterClassW, CS_HREDRAW, CS_VREDRAW, GWL_EXSTYLE, GWL_STYLE, MA_NOACTIVATE, MSG,
    PM_REMOVE, SW_SHOW, SW_SHOWNOACTIVATE, WDA_EXCLUDEFROMCAPTURE, WDA_NONE, WINDOW_EX_STYLE,
    WINDOW_STYLE, WM_ERASEBKGND, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONUP, WM_MOUSEACTIVATE,
    WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCACTIVATE, WM_RBUTTONDOWN, WM_TIMER, WNDCLASSW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_OVERLAPPEDWINDOW,
    WS_POPUP,
};

static DPI_INIT: Once = Once::new();
static TEST_CLASS_SEQ: AtomicU64 = AtomicU64::new(1);

fn ensure_dpi_aware() {
    DPI_INIT.call_once(|| unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    });
}

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

const fn pack_signed_lparam_xy(x: i16, y: i16) -> LPARAM {
    let lo = (x as u16) as usize;
    let hi = ((y as u16) as usize) << 16;
    LPARAM((hi | lo) as isize)
}

const fn pack_wheel_wparam(delta: i16, key_flags: u16) -> WPARAM {
    let lo = key_flags as usize;
    let hi = ((delta as u16) as usize) << 16;
    WPARAM(hi | lo)
}

unsafe extern "system" fn external_test_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    DefWindowProcW(hwnd, msg, wparam, lparam)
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

struct ExternalTestWindow {
    hwnd: HWND,
    class_wide: Vec<u16>,
    hinstance: HINSTANCE,
}

impl ExternalTestWindow {
    fn create(bounds: RectI32, activate: bool) -> Self {
        ensure_dpi_aware();
        let seq = TEST_CLASS_SEQ.fetch_add(1, Ordering::Relaxed);
        let class_name = format!("ExternalTargetTest_{}_{}", std::process::id(), seq);
        let class_wide = to_wide_null(&class_name);
        let title_wide = to_wide_null("External Foreground Target");

        let hinstance = unsafe {
            let module = GetModuleHandleW(PCWSTR::null()).expect("GetModuleHandleW failed");
            HINSTANCE(module.0)
        };

        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(external_test_wnd_proc),
            hInstance: hinstance,
            lpszClassName: PCWSTR(class_wide.as_ptr()),
            ..Default::default()
        };

        let atom = unsafe { RegisterClassW(&wc) };
        assert_ne!(atom, 0, "RegisterClassW failed for {class_name}");

        let hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                PCWSTR(class_wide.as_ptr()),
                PCWSTR(title_wide.as_ptr()),
                WS_OVERLAPPEDWINDOW,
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
            let _ = ShowWindow(hwnd, if activate { SW_SHOW } else { SW_SHOWNOACTIVATE });
            if activate {
                let _ = SetForegroundWindow(hwnd);
            }
        }
        pump_messages();

        Self {
            hwnd,
            class_wide,
            hinstance,
        }
    }

    #[allow(dead_code)]
    fn id(&self) -> HwndId {
        id_from_hwnd(self.hwnd)
    }
}

impl Drop for ExternalTestWindow {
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
fn d2d_color_and_pixel_size_helpers_validate_and_clamp_accurately() {
    let c = d2d_color_rgba(59, 130, 246, 0.9);
    assert!((c.r - 59.0 / 255.0).abs() < 1e-5);
    assert!((c.g - 130.0 / 255.0).abs() < 1e-5);
    assert!((c.b - 246.0 / 255.0).abs() < 1e-5);
    assert!((c.a - 0.9).abs() < 1e-5);

    assert_eq!(d2d_color_rgba(255, 0, 0, -0.5).a, 0.0);
    assert_eq!(d2d_color_rgba(255, 0, 0, 2.5).a, 1.0);
    assert_eq!(d2d_color_rgba(255, 0, 0, f32::NAN).a, 0.0);

    let hex_c = d2d_color_from_hex("#3b82f6", 0.8).expect("valid hex color");
    assert!((hex_c.r - 59.0 / 255.0).abs() < 1e-5);
    assert!((hex_c.g - 130.0 / 255.0).abs() < 1e-5);
    assert!((hex_c.b - 246.0 / 255.0).abs() < 1e-5);
    assert!((hex_c.a - 0.8).abs() < 1e-5);

    assert!(matches!(
        d2d_color_from_hex("3B82F6", 1.0),
        Err(Win32Error::Core(_))
    ));
    assert!(matches!(
        d2d_color_from_hex("#GGGGGG", 1.0),
        Err(Win32Error::Core(_))
    ));

    let clamped = PixelSize::new_clamped(0, MAX_DIB_DIMENSION_PX + 500);
    assert_eq!(
        clamped,
        PixelSize {
            width: 1,
            height: MAX_DIB_DIMENSION_PX
        }
    );

    assert!(PremultipliedDibSurface::new(PixelSize {
        width: 0,
        height: 64
    })
    .is_err());
    assert!(PremultipliedDibSurface::new(PixelSize {
        width: MAX_DIB_DIMENSION_PX + 1,
        height: 64
    })
    .is_err());
}

#[test]
fn d2d_context_renders_rounded_rect_stroke_and_text_with_zero_gdi_leak_on_resize() {
    ensure_dpi_aware();
    let mut d2d = D2dContext::new().expect("D2dContext initialization should succeed");
    let size = PixelSize {
        width: 220,
        height: 140,
    };
    let mut dib = PremultipliedDibSurface::new(size).expect("DIB creation should succeed");
    assert_eq!(dib.size(), size);
    assert_eq!(
        dib.as_bytes().len(),
        (size.width * size.height * 4) as usize
    );

    let text_format = d2d
        .create_single_line_ellipsis_format("Segoe UI", 16.0, true)
        .expect("DirectWrite text format should succeed");
    let stroke_color = d2d_color_from_hex("#3B82F6", 0.8).expect("valid stroke hex");
    let text_color = d2d_color_rgba(255, 255, 255, 1.0);

    d2d.render_to_dib(&mut dib, |target, _dwrite, canvas_size| {
        assert_eq!(canvas_size, size);

        let stroke_brush =
            unsafe { target.CreateSolidColorBrush(&stroke_color, None) }.map_err(|source| {
                Win32Error::WinApi {
                    context: "CreateSolidColorBrush(stroke)",
                    source,
                }
            })?;
        let text_brush =
            unsafe { target.CreateSolidColorBrush(&text_color, None) }.map_err(|source| {
                Win32Error::WinApi {
                    context: "CreateSolidColorBrush(text)",
                    source,
                }
            })?;

        let rounded = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: 3.0,
                top: 3.0,
                right: (canvas_size.width as f32) - 3.0,
                bottom: (canvas_size.height as f32) - 3.0,
            },
            radiusX: 12.0,
            radiusY: 12.0,
        };
        unsafe {
            target.DrawRoundedRectangle(&rounded, &stroke_brush, 4.0, None);
        }

        let label: Vec<u16> = "LumaPane Overlay Badge".encode_utf16().collect();
        let text_rect = D2D_RECT_F {
            left: 18.0,
            top: 18.0,
            right: 200.0,
            bottom: 46.0,
        };
        unsafe {
            target.DrawText(
                &label,
                &text_format,
                &text_rect,
                &text_brush,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }

        Ok(())
    })
    .expect("Direct2D render_to_dib should succeed");

    // 1. Untouched lower-center pixel must remain 100% transparent [0, 0, 0, 0].
    assert_eq!(dib.pixel_bgra(110, 100), Some([0, 0, 0, 0]));
    // 2. Far top-left outside the 12px rounded corner must also be [0, 0, 0, 0].
    assert_eq!(dib.pixel_bgra(0, 0), Some([0, 0, 0, 0]));

    // 3. Top stroke midpoint (110, 3) must reflect premultiplied BGRA of #3B82F6 @ alpha=0.8:
    //    B ~= round(246 * 0.8) = 197, G ~= round(130 * 0.8) = 104, R ~= round(59 * 0.8) = 47, A ~= round(255 * 0.8) = 204.
    let [b, g, r, a] = dib.pixel_bgra(110, 3).expect("stroke pixel in bounds");
    assert!(
        (i32::from(b) - 197).abs() <= 4
            && (i32::from(g) - 104).abs() <= 4
            && (i32::from(r) - 47).abs() <= 4
            && (i32::from(a) - 204).abs() <= 4,
        "unexpected premultiplied BGRA stroke pixel: [{b}, {g}, {r}, {a}]"
    );

    // 4. DirectWrite text region must contain non-zero rendered glyph pixels.
    let mut glyph_pixels = 0usize;
    for y in 18..46 {
        for x in 18..200 {
            if let Some([tb, tg, tr, ta]) = dib.pixel_bgra(x, y) {
                if ta > 0 && (tb > 0 || tg > 0 || tr > 0) {
                    glyph_pixels += 1;
                }
            }
        }
    }
    assert!(
        glyph_pixels >= 30,
        "expected DirectWrite text glyphs to produce non-zero pixels, got {glyph_pixels}"
    );

    // Out-of-bounds pixel inspection returns None safely.
    assert_eq!(dib.pixel_bgra(size.width, 0), None);
    assert_eq!(dib.pixel_bgra(0, size.height), None);

    // Error inside draw_fn must still leave D2dContext in a clean non-drawing state for subsequent frames.
    let forced_err = d2d.render_to_dib(&mut dib, |_target, _dwrite, _sz| {
        Err(Win32Error::InvalidWindow(HwndId::from_raw(0)))
    });
    assert!(matches!(forced_err, Err(Win32Error::InvalidWindow(_))));

    // Next frame immediately after error must succeed cleanly.
    d2d.render_to_dib(&mut dib, |_target, _dwrite, _sz| Ok(()))
        .expect("D2dContext must recover cleanly after draw_fn error");
    assert_eq!(dib.pixel_bgra(110, 3), Some([0, 0, 0, 0]));

    // Mutate bytes, call same-size ensure_size -> clears to zero without reallocating handle.
    dib.as_bytes_mut()[0..4].copy_from_slice(&[10, 20, 30, 40]);
    assert_eq!(dib.pixel_bgra(0, 0), Some([10, 20, 30, 40]));
    dib.ensure_size(size).expect("same-size ensure_size");
    assert_eq!(dib.pixel_bgra(0, 0), Some([0, 0, 0, 0]));

    // Repeated resize + drop cycles must not leak GDI HBITMAP / HDC handles.
    let gdi_before = unsafe { GetGuiResources(GetCurrentProcess(), GR_GDIOBJECTS) };
    for idx in 0..32u32 {
        let next_size = PixelSize {
            width: 64 + (idx % 4) * 32,
            height: 48 + (idx % 3) * 24,
        };
        dib.ensure_size(next_size).expect("resize DIB");
        let temp_dib = PremultipliedDibSurface::new(next_size).expect("temp DIB");
        assert_eq!(temp_dib.size(), next_size);
    }
    let gdi_after = unsafe { GetGuiResources(GetCurrentProcess(), GR_GDIOBJECTS) };
    assert!(
        gdi_after <= gdi_before.saturating_add(4),
        "detected GDI handle leak during DIB resize/drop cycles: before={gdi_before}, after={gdi_after}"
    );
}

#[test]
fn layered_window_enforces_styles_class_prefix_and_target_window_rejection() {
    ensure_dpi_aware();
    let mut d2d = D2dContext::new().expect("D2dContext");
    let mut overlay = LayeredSurfaceWindow::create(LayeredWindowOptions {
        class_suffix: "TopmostBorderSpec",
        click_through: true,
        topmost: true,
        exclude_from_capture: true,
    })
    .expect("create LayeredSurfaceWindow");

    let class_name = get_window_class_name(overlay.hwnd_id());
    assert!(
        class_name.starts_with(LUMAPANE_OVERLAY_CLASS_PREFIX),
        "overlay class must start with LumaPane., got {class_name}"
    );
    assert_eq!(class_name, "LumaPane.TopmostBorderSpec");

    let style = WINDOW_STYLE(unsafe { GetWindowLongPtrW(overlay.hwnd(), GWL_STYLE) } as u32);
    assert_ne!(style & WS_POPUP, WINDOW_STYLE(0));

    let ex_style =
        WINDOW_EX_STYLE(unsafe { GetWindowLongPtrW(overlay.hwnd(), GWL_EXSTYLE) } as u32);
    let required_ex =
        WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_TOPMOST;
    assert_eq!(ex_style & required_ex, required_ex);

    let mut affinity = 0u32;
    unsafe { GetWindowDisplayAffinity(overlay.hwnd(), &mut affinity) }
        .expect("GetWindowDisplayAffinity");
    assert_eq!(affinity, WDA_EXCLUDEFROMCAPTURE.0);

    // Render and show the overlay so it is visible and non-zero sized before testing eligibility rejection.
    overlay
        .render_and_commit(
            &mut d2d,
            100,
            100,
            PixelSize {
                width: 160,
                height: 80,
            },
            255,
            None,
            true,
            |_target, _dwrite, _sz| Ok(()),
        )
        .expect("render_and_commit");
    assert!(overlay.is_visible());

    assert!(
        !is_eligible_target_window(overlay.hwnd_id(), std::process::id()),
        "overlay window must be rejected by is_eligible_target_window"
    );
    assert!(
        !is_eligible_target_window_with_pid_policy(overlay.hwnd_id(), None),
        "overlay window must be rejected even without PID exclusion due to LumaPane. class & WS_EX_TOOLWINDOW"
    );

    // Toggle click_through off and back on, verifying mandatory non-activating layered styles stay intact.
    overlay
        .set_click_through(false)
        .expect("disable click_through");
    let ex_interactive =
        WINDOW_EX_STYLE(unsafe { GetWindowLongPtrW(overlay.hwnd(), GWL_EXSTYLE) } as u32);
    assert_eq!(ex_interactive & WS_EX_TRANSPARENT, WINDOW_EX_STYLE(0));
    let mandatory = WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
    assert_eq!(ex_interactive & mandatory, mandatory);

    overlay
        .set_click_through(true)
        .expect("re-enable click_through");
    let ex_click_through =
        WINDOW_EX_STYLE(unsafe { GetWindowLongPtrW(overlay.hwnd(), GWL_EXSTYLE) } as u32);
    assert_ne!(ex_click_through & WS_EX_TRANSPARENT, WINDOW_EX_STYLE(0));

    // Toggle capture exclusion off.
    overlay
        .set_exclude_from_capture(false)
        .expect("disable exclude_from_capture");
    let mut affinity_after = 99u32;
    unsafe { GetWindowDisplayAffinity(overlay.hwnd(), &mut affinity_after) }
        .expect("GetWindowDisplayAffinity after toggle");
    assert_eq!(affinity_after, WDA_NONE.0);
}

#[test]
fn render_and_commit_move_without_redraw_and_hide_track_geometry_accurately() {
    ensure_dpi_aware();
    let target = ExternalTestWindow::create(RectI32::new(80, 90, 480, 390), false);
    let mut d2d = D2dContext::new().expect("D2dContext");
    let mut overlay = LayeredSurfaceWindow::create(LayeredWindowOptions {
        class_suffix: "GeometryOverlay",
        click_through: true,
        topmost: false,
        exclude_from_capture: false,
    })
    .expect("create geometry overlay");

    let size = PixelSize {
        width: 240,
        height: 140,
    };
    let brush_color = d2d_color_rgba(59, 130, 246, 0.9);
    overlay
        .render_and_commit(
            &mut d2d,
            120,
            160,
            size,
            230,
            Some(target.hwnd),
            true,
            |rt, _dw, sz| {
                let brush =
                    unsafe { rt.CreateSolidColorBrush(&brush_color, None) }.map_err(|source| {
                        Win32Error::WinApi {
                            context: "CreateSolidColorBrush",
                            source,
                        }
                    })?;
                let rect = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: 2.0,
                        top: 2.0,
                        right: (sz.width as f32) - 2.0,
                        bottom: (sz.height as f32) - 2.0,
                    },
                    radiusX: 8.0,
                    radiusY: 8.0,
                };
                unsafe {
                    rt.DrawRoundedRectangle(&rect, &brush, 2.0, None);
                }
                Ok(())
            },
        )
        .expect("initial render_and_commit");

    assert!(overlay.is_visible());
    assert_eq!(overlay.position_px(), (120, 160));
    assert_eq!(overlay.size_px(), Some(size));
    assert_eq!(
        get_window_rect_raw(overlay.hwnd_id()).expect("GetWindowRect initial"),
        RectI32::new(120, 160, 120 + 240, 160 + 140)
    );

    // 0-pixel redraw fast path: translate window via SetWindowPos alone.
    overlay
        .move_without_redraw(310, 225, Some(target.hwnd), true)
        .expect("move_without_redraw");
    assert_eq!(overlay.position_px(), (310, 225));
    assert_eq!(
        get_window_rect_raw(overlay.hwnd_id()).expect("GetWindowRect moved"),
        RectI32::new(310, 225, 310 + 240, 225 + 140)
    );

    overlay.hide().expect("hide overlay");
    assert!(!overlay.is_visible());
    assert!(unsafe { !IsWindowVisible(overlay.hwnd()).as_bool() });
}

#[test]
fn interactive_overlay_never_steals_activation_and_captures_signed_input_events() {
    ensure_dpi_aware();
    let external = ExternalTestWindow::create(RectI32::new(150, 150, 650, 500), true);
    let fg_before = unsafe { GetForegroundWindow() };

    let mut d2d = D2dContext::new().expect("D2dContext");
    let mut overlay = LayeredSurfaceWindow::create(LayeredWindowOptions {
        class_suffix: "InteractiveToolbar",
        click_through: false,
        topmost: true,
        exclude_from_capture: false,
    })
    .expect("create interactive overlay");

    overlay
        .render_and_commit(
            &mut d2d,
            200,
            155,
            PixelSize {
                width: 180,
                height: 44,
            },
            255,
            None,
            true,
            |_rt, _dw, _sz| Ok(()),
        )
        .expect("show interactive overlay");
    pump_messages();

    let raw_hwnd = overlay.hwnd();
    assert_ne!(
        unsafe { GetForegroundWindow() },
        raw_hwnd,
        "showing overlay must never steal foreground focus"
    );

    // Clear any initial OS messages delivered during initial show.
    let _ = overlay.drain_input_events();

    // 1. Mandatory non-activation contract on WM_MOUSEACTIVATE, WM_NCACTIVATE, and WM_ERASEBKGND.
    let ma_res = unsafe {
        SendMessageW(
            raw_hwnd,
            WM_MOUSEACTIVATE,
            WPARAM(external.hwnd.0 as usize),
            LPARAM(1),
        )
    };
    assert_eq!(ma_res, LRESULT(MA_NOACTIVATE as isize));

    let nc_res = unsafe { SendMessageW(raw_hwnd, WM_NCACTIVATE, WPARAM(1), LPARAM(0)) };
    assert_eq!(nc_res, LRESULT(1));

    let erase_res = unsafe { SendMessageW(raw_hwnd, WM_ERASEBKGND, WPARAM(0), LPARAM(0)) };
    assert_eq!(erase_res, LRESULT(1));

    // 2. Dispatch typed input sequence including negative multi-monitor/capture coordinates.
    unsafe {
        SendMessageW(
            raw_hwnd,
            WM_MOUSEMOVE,
            WPARAM(0),
            pack_signed_lparam_xy(42, 18),
        );
        SendMessageW(
            raw_hwnd,
            WM_LBUTTONDOWN,
            WPARAM(1),
            pack_signed_lparam_xy(42, 18),
        );
        SendMessageW(
            raw_hwnd,
            WM_LBUTTONUP,
            WPARAM(0),
            pack_signed_lparam_xy(42, 18),
        );
        SendMessageW(
            raw_hwnd,
            WM_RBUTTONDOWN,
            WPARAM(2),
            pack_signed_lparam_xy(-25, 14),
        );
        SendMessageW(
            raw_hwnd,
            WM_MBUTTONUP,
            WPARAM(0),
            pack_signed_lparam_xy(-1, -30),
        );
        SendMessageW(
            raw_hwnd,
            WM_MOUSEWHEEL,
            pack_wheel_wparam(-120, 0),
            pack_signed_lparam_xy(-320, 540),
        );
        SendMessageW(raw_hwnd, WM_MOUSELEAVE, WPARAM(0), LPARAM(0));
        SendMessageW(raw_hwnd, WM_TIMER, WPARAM(7), LPARAM(0));
    }

    let events = overlay.drain_input_events();
    assert_eq!(
        events,
        vec![
            LayeredInputEvent::MouseMove { x: 42, y: 18 },
            LayeredInputEvent::MouseDown {
                button: OverlayMouseButton::Left,
                x: 42,
                y: 18,
            },
            LayeredInputEvent::MouseUp {
                button: OverlayMouseButton::Left,
                x: 42,
                y: 18,
            },
            LayeredInputEvent::MouseDown {
                button: OverlayMouseButton::Right,
                x: -25,
                y: 14,
            },
            LayeredInputEvent::MouseUp {
                button: OverlayMouseButton::Middle,
                x: -1,
                y: -30,
            },
            LayeredInputEvent::MouseWheel {
                delta: -120,
                x_screen: -320,
                y_screen: 540,
            },
            LayeredInputEvent::MouseLeave,
            LayeredInputEvent::Timer { timer_id: 7 },
        ]
    );
    assert!(overlay.drain_input_events().is_empty());

    let fg_after = unsafe { GetForegroundWindow() };
    assert_ne!(
        fg_after, raw_hwnd,
        "overlay input messages must never steal foreground focus"
    );
    if fg_before == external.hwnd {
        assert_eq!(
            fg_after, external.hwnd,
            "external foreground window must retain foreground activation"
        );
    }

    // 3. Bounded queue capacity protection: unread events never grow past MAX_INPUT_QUEUE_CAPACITY.
    for i in 0..(MAX_INPUT_QUEUE_CAPACITY + 40) {
        unsafe {
            SendMessageW(
                raw_hwnd,
                WM_MOUSEMOVE,
                WPARAM(0),
                pack_signed_lparam_xy(i as i16, 5),
            );
        }
    }
    let bounded = overlay.drain_input_events();
    assert_eq!(bounded.len(), MAX_INPUT_QUEUE_CAPACITY);
    assert_eq!(
        bounded.last().copied(),
        Some(LayeredInputEvent::MouseMove {
            x: (MAX_INPUT_QUEUE_CAPACITY + 39) as i32,
            y: 5,
        })
    );

    // 4. Dropping LayeredSurfaceWindow destroys the underlying Win32 HWND cleanly.
    drop(overlay);
    assert!(
        unsafe { !IsWindow(raw_hwnd).as_bool() },
        "IsWindow(hwnd) must be false after dropping LayeredSurfaceWindow"
    );
}
