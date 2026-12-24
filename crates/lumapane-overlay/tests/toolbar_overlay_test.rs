use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, Once};

use lumapane_core::{
    AppConfig, HwndId, RectI32, SpotlightScope, SpotlightShape, ToolbarButtonId,
    ToolbarButtonItem, ToolbarTheme, ToolbarTriggerMode, WindowAction, WindowFilterToggleKind,
    WindowShaderEffects, ACRYLIC_OPACITY_MAX_PERCENT, ACRYLIC_OPACITY_MIN_PERCENT,
    PAPER_WARMTH_MAX, PAPER_WARMTH_MIN, SPOTLIGHT_CIRCLE_RADIUS_MAX_PX,
    SPOTLIGHT_CIRCLE_RADIUS_MIN_PX, SPOTLIGHT_DIM_OPACITY_MAX_PERCENT,
    SPOTLIGHT_DIM_OPACITY_MIN_PERCENT,
};
use lumapane_overlay::{
    compute_trigger_hotzone, BorderOverlayManager, D2dContext, FilterSubPanelItem,
    HoverToolbarOverlay, OverlayCursorKind, OverlayFeatureFlags, PipSubPanelItem,
    SpotlightSubPanelItem, ToolbarCommand, ToolbarSubPanelKind, ToolbarTargetState,
    TOOLBAR_GRACE_PERIOD_MS, TOP_EDGE_OUTER_RESIZE_DIP,
};
use lumapane_win32::{
    alpha_to_percent, get_caption_minimize_rect, get_dpi_for_hwnd, get_extended_frame_bounds,
    get_window_class_name, hwnd_from_id, id_from_hwnd, percent_to_alpha, scale_dip_to_px,
    WindowStateRegistry,
};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{GetStockObject, UpdateWindow, HBRUSH, WHITE_BRUSH};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetForegroundWindow,
    GetWindow, GetWindowLongPtrW, IsWindow, IsWindowVisible, PeekMessageW, RegisterClassW,
    SendMessageW, SetForegroundWindow, SetLayeredWindowAttributes, SetWindowPos, ShowWindow,
    TranslateMessage, UnregisterClassW, CS_HREDRAW, CS_VREDRAW, GWL_EXSTYLE, GW_HWNDPREV,
    HTCLIENT, LWA_ALPHA, MA_NOACTIVATE, MSG, PM_REMOVE, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER,
    SW_SHOW, SW_SHOWNOACTIVATE, WINDOW_EX_STYLE, WINDOW_STYLE, WM_CAPTURECHANGED, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_SETCURSOR, WNDCLASSW,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
    WS_OVERLAPPEDWINDOW, WS_POPUP,
};

static DPI_INIT: Once = Once::new();
static TEST_CLASS_SEQ: AtomicU64 = AtomicU64::new(1);
static TOOLBAR_TEST_LOCK: Mutex<()> = Mutex::new(());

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

const fn rect_center(rect: RectI32) -> (i32, i32) {
    (
        rect.left + (rect.right - rect.left) / 2,
        rect.top + (rect.bottom - rect.top) / 2,
    )
}

unsafe extern "system" fn test_target_wnd_proc(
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

struct TestTargetWindow {
    hwnd: HWND,
    class_wide: Vec<u16>,
    hinstance: HINSTANCE,
}

impl TestTargetWindow {
    fn create(bounds: RectI32, title: &str, activate: bool) -> Self {
        Self::create_with_ex_style(bounds, title, activate, WS_EX_TOPMOST)
    }

    fn create_with_ex_style(
        bounds: RectI32,
        title: &str,
        activate: bool,
        ex_style: WINDOW_EX_STYLE,
    ) -> Self {
        Self::create_with_styles(bounds, title, activate, WS_OVERLAPPEDWINDOW, ex_style, None)
    }

    fn create_with_styles(
        bounds: RectI32,
        title: &str,
        activate: bool,
        style: WINDOW_STYLE,
        ex_style: WINDOW_EX_STYLE,
        owner: Option<HWND>,
    ) -> Self {
        ensure_dpi_aware();
        let seq = TEST_CLASS_SEQ.fetch_add(1, Ordering::Relaxed);
        let class_name = format!("ToolbarTargetTest_{}_{}", std::process::id(), seq);
        let class_wide = to_wide_null(&class_name);
        let title_wide = to_wide_null(title);

        let hinstance = unsafe {
            let module = GetModuleHandleW(PCWSTR::null()).expect("GetModuleHandleW");
            HINSTANCE(module.0)
        };

        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(test_target_wnd_proc),
            hInstance: hinstance,
            hbrBackground: HBRUSH(unsafe { GetStockObject(WHITE_BRUSH) }.0),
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
                owner.unwrap_or_default(),
                None,
                hinstance,
                None,
            )
            .expect("CreateWindowExW")
        };

        if (ex_style & WS_EX_LAYERED) != WINDOW_EX_STYLE(0) {
            unsafe {
                let _ = SetLayeredWindowAttributes(
                    hwnd,
                    windows::Win32::Foundation::COLORREF(0),
                    255,
                    LWA_ALPHA,
                );
            }
        }

        unsafe {
            let _ = ShowWindow(hwnd, if activate { SW_SHOW } else { SW_SHOWNOACTIVATE });
            let _ = UpdateWindow(hwnd);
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

    fn id(&self) -> HwndId {
        id_from_hwnd(self.hwnd)
    }

    fn destroy_now(&self) {
        unsafe {
            if IsWindow(self.hwnd).as_bool() {
                let _ = DestroyWindow(self.hwnd);
            }
        }
        pump_messages();
    }
}

impl Drop for TestTargetWindow {
    fn drop(&mut self) {
        self.destroy_now();
        unsafe {
            let _ = UnregisterClassW(PCWSTR(self.class_wide.as_ptr()), self.hinstance);
        }
        pump_messages();
    }
}

fn send_left_click_client(hwnd: HWND, client_x: i32, client_y: i32) {
    let lparam = pack_signed_lparam_xy(client_x as i16, client_y as i16);
    unsafe {
        SendMessageW(hwnd, WM_MOUSEMOVE, WPARAM(0), lparam);
        SendMessageW(hwnd, WM_LBUTTONDOWN, WPARAM(1), lparam);
        SendMessageW(hwnd, WM_LBUTTONUP, WPARAM(0), lparam);
    }
}

#[allow(clippy::too_many_arguments)]
fn expand_via_cue_click(
    toolbar: &mut HoverToolbarOverlay,
    d2d: &mut D2dContext,
    now_ms: u64,
    trigger_pt: (i32, i32),
    foreground_hwnd: Option<HwndId>,
    config: &AppConfig,
    registry: &WindowStateRegistry,
    extra_state_fn: impl FnMut(HwndId) -> OverlayFeatureFlags,
) -> Vec<ToolbarCommand> {
    let mut extra = extra_state_fn;
    toolbar
        .tick_with_cursor(
            d2d,
            now_ms,
            trigger_pt,
            foreground_hwnd,
            false,
            config,
            registry,
            &mut extra,
        )
        .expect("hover to reveal clickable cue");
    let cue_hwnd = hwnd_from_id(toolbar.cue_hwnd().expect("cue hwnd must be created"));
    let cue_rect = toolbar
        .collapsed_indicator_screen_rect()
        .expect("clickable pull-down cue must be visible before clicking");
    send_left_click_client(cue_hwnd, cue_rect.width() / 2, cue_rect.height() / 2);
    toolbar
        .tick_with_cursor(
            d2d,
            now_ms.saturating_add(20),
            rect_center(cue_rect),
            foreground_hwnd,
            false,
            config,
            registry,
            &mut extra,
        )
        .expect("click cue to expand toolbar")
}

#[test]
fn dual_trigger_hotzones_dwell_expansion_and_custom_button_layout() {
    let _guard = TOOLBAR_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    ensure_dpi_aware();

    let target = TestTargetWindow::create(
        RectI32::new(140, 120, 740, 520),
        "Hover Toolbar Trigger Target",
        false,
    );
    let target_ex_before = unsafe { GetWindowLongPtrW(target.hwnd, GWL_EXSTYLE) };

    let mut d2d = D2dContext::new().expect("D2dContext::new");
    let registry = WindowStateRegistry::with_in_memory_ledger();
    let mut toolbar = HoverToolbarOverlay::new();

    let mut config = AppConfig::default();
    config.hover_toolbar.enabled = true;
    config.hover_toolbar.trigger_mode = ToolbarTriggerMode::CenterArrow;
    config.hover_toolbar.hover_delay_ms = 180;
    config.hover_toolbar.buttons = vec![
        ToolbarButtonItem {
            id: ToolbarButtonId::Topmost,
            visible: true,
        },
        ToolbarButtonItem {
            id: ToolbarButtonId::Dark,
            visible: false,
        },
        ToolbarButtonItem {
            id: ToolbarButtonId::Opacity,
            visible: true,
        },
        ToolbarButtonItem {
            id: ToolbarButtonId::Anchor,
            visible: false,
        },
        ToolbarButtonItem {
            id: ToolbarButtonId::Pip,
            visible: true,
        },
        ToolbarButtonItem {
            id: ToolbarButtonId::Spotlight,
            visible: true,
        },
    ];
    assert!(toolbar.needs_periodic_tick(&config));

    let bounds = get_extended_frame_bounds(target.id()).expect("extended frame bounds");
    let dpi = get_dpi_for_hwnd(target.id());
    let center_hotzone =
        compute_trigger_hotzone(target.id(), ToolbarTriggerMode::CenterArrow).expect("hotzone");
    let expected_cx = bounds.left + bounds.width() / 2;
    let expected_half_w = (bounds.width() / 5).max(scale_dip_to_px(80.0, dpi));
    assert_eq!(
        center_hotzone.left,
        (expected_cx - expected_half_w).max(bounds.left + scale_dip_to_px(8.0, dpi))
    );
    assert!(
        center_hotzone.right <= (expected_cx + expected_half_w).min(bounds.right)
            && center_hotzone.right > expected_cx,
        "CenterArrow adaptive band right ({}) must cover right side of central zone around {expected_cx}",
        center_hotzone.right
    );
    assert!(
        center_hotzone.top <= bounds.top - scale_dip_to_px(TOP_EDGE_OUTER_RESIZE_DIP, dpi).max(6),
        "CenterArrow hotzone top ({}) must include top resize-border outer tolerance above bounds.top ({})",
        center_hotzone.top,
        bounds.top
    );
    assert_eq!(
        center_hotzone.bottom,
        (bounds.top + scale_dip_to_px(12.0, dpi)).min(bounds.bottom)
    );

    let trigger_pt = rect_center(center_hotzone);

    // Cursor enters CenterArrow adaptive band at t = 100ms -> reveals clickable pull-down cue
    // immediately without auto-expanding the full toolbar until clicked.
    let cmds_100 = toolbar
        .tick_with_cursor(
            &mut d2d,
            100,
            trigger_pt,
            Some(target.id()),
            false,
            &config,
            &registry,
            |_| OverlayFeatureFlags::default(),
        )
        .expect("tick t=100");
    assert!(cmds_100.is_empty());
    assert!(toolbar.is_clickable_cue_visible());
    assert!(!toolbar.is_expanded());
    assert_eq!(toolbar.active_target_hwnd(), None);

    // Dwelling at t = 320ms without clicking keeps full toolbar collapsed.
    let cmds_320 = toolbar
        .tick_with_cursor(
            &mut d2d,
            320,
            trigger_pt,
            Some(target.id()),
            false,
            &config,
            &registry,
            |_| OverlayFeatureFlags::default(),
        )
        .expect("tick t=320");
    assert!(cmds_320.is_empty());
    assert!(toolbar.is_clickable_cue_visible());
    assert!(!toolbar.is_expanded());

    // Clicking the pull-down cue expands the toolbar cleanly.
    let cue_hwnd = hwnd_from_id(toolbar.cue_hwnd().expect("cue hwnd"));
    let cue_rect = toolbar
        .collapsed_indicator_screen_rect()
        .expect("cue rect");
    send_left_click_client(cue_hwnd, cue_rect.width() / 2, cue_rect.height() / 2);
    let cmds_340 = toolbar
        .tick_with_cursor(
            &mut d2d,
            340,
            rect_center(cue_rect),
            Some(target.id()),
            false,
            &config,
            &registry,
            |_| OverlayFeatureFlags::default(),
        )
        .expect("click cue to expand");
    assert!(cmds_340.is_empty());
    assert!(toolbar.is_expanded());
    assert_eq!(toolbar.active_target_hwnd(), Some(target.id()));

    let tb_id = toolbar.toolbar_hwnd().expect("toolbar hwnd created");
    let tb_raw = hwnd_from_id(tb_id);
    assert!(unsafe { IsWindowVisible(tb_raw).as_bool() });
    assert_eq!(get_window_class_name(tb_id), "LumaPane.HoverToolbar");

    let ex_style = WINDOW_EX_STYLE(unsafe { GetWindowLongPtrW(tb_raw, GWL_EXSTYLE) } as u32);
    let required_ex = WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST;
    assert_eq!(ex_style & required_ex, required_ex);
    assert_eq!(ex_style & WS_EX_TRANSPARENT, WINDOW_EX_STYLE(0));

    // Verify custom button order (Topmost -> Opacity -> Pip -> Spotlight) and visible=false filtering.
    assert_eq!(toolbar.button_screen_rect(ToolbarButtonId::Dark), None);
    assert_eq!(toolbar.button_screen_rect(ToolbarButtonId::Anchor), None);
    let r_top = toolbar
        .button_screen_rect(ToolbarButtonId::Topmost)
        .expect("Topmost visible");
    let r_opa = toolbar
        .button_screen_rect(ToolbarButtonId::Opacity)
        .expect("Opacity visible");
    let r_pip = toolbar
        .button_screen_rect(ToolbarButtonId::Pip)
        .expect("Pip visible");
    let r_spt = toolbar
        .button_screen_rect(ToolbarButtonId::Spotlight)
        .expect("Spotlight visible");
    assert!(r_top.right <= r_opa.left);
    assert!(r_opa.right <= r_pip.left);
    assert!(r_pip.right <= r_spt.left);

    // Switch to MinimizeButton trigger mode and verify dwell timing on caption minimize rect.
    toolbar.hide_all().expect("hide_all");
    assert!(!toolbar.is_expanded());
    config.hover_toolbar.trigger_mode = ToolbarTriggerMode::MinimizeButton;

    let min_hotzone =
        compute_trigger_hotzone(target.id(), ToolbarTriggerMode::MinimizeButton).expect("min zone");
    assert_eq!(
        min_hotzone,
        get_caption_minimize_rect(target.id()).expect("caption minimize rect")
    );
    let min_pt = rect_center(min_hotzone);

    toolbar
        .tick_with_cursor(
            &mut d2d,
            500,
            min_pt,
            Some(target.id()),
            false,
            &config,
            &registry,
            |_| OverlayFeatureFlags::default(),
        )
        .expect("min tick 500");
    assert!(!toolbar.is_expanded());

    toolbar
        .tick_with_cursor(
            &mut d2d,
            600,
            min_pt,
            Some(target.id()),
            false,
            &config,
            &registry,
            |_| OverlayFeatureFlags::default(),
        )
        .expect("min tick 600");
    assert!(!toolbar.is_expanded());

    toolbar
        .tick_with_cursor(
            &mut d2d,
            690,
            min_pt,
            Some(target.id()),
            false,
            &config,
            &registry,
            |_| OverlayFeatureFlags::default(),
        )
        .expect("min tick 690");
    assert!(toolbar.is_expanded());
    assert!(unsafe { IsWindowVisible(tb_raw).as_bool() });

    // Verify hover_delay_ms = 0 expands immediately on first tick.
    toolbar.hide_all().expect("hide before 0ms delay check");
    config.hover_toolbar.hover_delay_ms = 0;
    toolbar
        .tick_with_cursor(
            &mut d2d,
            800,
            min_pt,
            Some(target.id()),
            false,
            &config,
            &registry,
            |_| OverlayFeatureFlags::default(),
        )
        .expect("0ms immediate expand");
    assert!(toolbar.is_expanded());

    let target_ex_after = unsafe { GetWindowLongPtrW(target.hwnd, GWL_EXSTYLE) };
    assert_eq!(
        target_ex_after, target_ex_before,
        "HoverToolbarOverlay must never mutate external target GWL_EXSTYLE"
    );

    toolbar.shutdown_all();
    assert!(!unsafe { IsWindow(tb_raw).as_bool() });
}

#[test]
fn main_button_click_dispatch_themes_and_zero_foreground_focus_theft() {
    let _guard = TOOLBAR_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    ensure_dpi_aware();

    let target_a = TestTargetWindow::create(
        RectI32::new(160, 140, 760, 540),
        "Active Foreground Window A",
        true,
    );
    let fg_before = unsafe { GetForegroundWindow() };

    let mut d2d = D2dContext::new().expect("D2dContext::new");
    let registry = WindowStateRegistry::with_in_memory_ledger();
    let mut toolbar = HoverToolbarOverlay::new();

    let mut config = AppConfig::default();
    config.hover_toolbar.hover_delay_ms = 0;
    config.hover_toolbar.trigger_mode = ToolbarTriggerMode::CenterArrow;

    let trigger_pt = rect_center(
        compute_trigger_hotzone(target_a.id(), ToolbarTriggerMode::CenterArrow).expect("hotzone"),
    );

    for (idx, theme) in [
        ToolbarTheme::System,
        ToolbarTheme::Dark,
        ToolbarTheme::Light,
        ToolbarTheme::Accent,
    ]
    .into_iter()
    .enumerate()
    {
        config.hover_toolbar.theme = theme;
        config.hover_toolbar.cue_bg_opacity = if idx == 0 { 0 } else { 88 };
        config.hover_toolbar.cue_icon_color = if idx == 0 {
            Some("#10B981".to_string())
        } else {
            None
        };
        if toolbar.is_expanded() {
            toolbar
                .tick_with_cursor(
                    &mut d2d,
                    100 + (idx as u64) * 50,
                    trigger_pt,
                    Some(target_a.id()),
                    false,
                    &config,
                    &registry,
                    |_| OverlayFeatureFlags {
                        pip_active: true,
                        shader_effects: WindowShaderEffects::default(),
                        acrylic_active: false,
                        anchor_active: false,
                        pip_interact: false,
                        ..OverlayFeatureFlags::default()
                    },
                )
                .expect("refresh toolbar for theme");
        } else {
            expand_via_cue_click(
                &mut toolbar,
                &mut d2d,
                100 + (idx as u64) * 50,
                trigger_pt,
                Some(target_a.id()),
                &config,
                &registry,
                |_| OverlayFeatureFlags {
                    pip_active: true,
                    shader_effects: WindowShaderEffects::default(),
                    acrylic_active: false,
                    anchor_active: false,
                    pip_interact: false,
                    ..OverlayFeatureFlags::default()
                },
            );
        }
        assert!(toolbar.is_expanded());

        let tb_id = toolbar.toolbar_hwnd().expect("toolbar hwnd");
        let tb_raw = hwnd_from_id(tb_id);
        let capsule_rect = toolbar.capsule_screen_rect().expect("capsule_screen_rect");
        let topmost_rect = toolbar
            .button_screen_rect(ToolbarButtonId::Topmost)
            .expect("Topmost button rect");

        // Mandatory WM_MOUSEACTIVATE -> MA_NOACTIVATE contract.
        let ma = unsafe {
            SendMessageW(
                tb_raw,
                WM_MOUSEACTIVATE,
                WPARAM(target_a.hwnd.0 as usize),
                LPARAM(1),
            )
        };
        assert_eq!(ma, LRESULT(MA_NOACTIVATE as isize));

        let (btn_sx, btn_sy) = rect_center(topmost_rect);
        let client_x = btn_sx - capsule_rect.left;
        let client_y = btn_sy - capsule_rect.top;
        send_left_click_client(tb_raw, client_x, client_y);

        let commands = toolbar
            .tick_with_cursor(
                &mut d2d,
                120 + (idx as u64) * 50,
                (btn_sx, btn_sy),
                Some(target_a.id()),
                false,
                &config,
                &registry,
                |_| OverlayFeatureFlags::default(),
            )
            .expect("process Topmost click");

        assert_eq!(
            commands,
            vec![ToolbarCommand::Window {
                hwnd: target_a.id(),
                action: WindowAction::ToggleTopmost,
            }]
        );

        let fg_after = unsafe { GetForegroundWindow() };
        assert_ne!(
            fg_after, tb_raw,
            "clicking HoverToolbarOverlay button must never steal foreground focus"
        );
        if fg_before == target_a.hwnd {
            assert_eq!(fg_after, target_a.hwnd);
        }
    }

    // Verify all 6 main buttons emit their exact mapped WindowAction.
    let expected_mappings = [
        (ToolbarButtonId::Pip, WindowAction::TogglePip),
        (ToolbarButtonId::Dark, WindowAction::ToggleDark),
        (ToolbarButtonId::Topmost, WindowAction::ToggleTopmost),
        (ToolbarButtonId::Anchor, WindowAction::ToggleAnchor),
        (ToolbarButtonId::Spotlight, WindowAction::ToggleSpotlight),
        (ToolbarButtonId::Opacity, WindowAction::ToggleOpacityPreset),
    ];

    let tb_raw = hwnd_from_id(toolbar.toolbar_hwnd().expect("toolbar hwnd"));
    let capsule_rect = toolbar.capsule_screen_rect().expect("capsule rect");
    for (step_idx, (btn_id, expected_action)) in expected_mappings.into_iter().enumerate() {
        let btn_rect = toolbar.button_screen_rect(btn_id).expect("button rect");
        let (sx, sy) = rect_center(btn_rect);
        send_left_click_client(tb_raw, sx - capsule_rect.left, sy - capsule_rect.top);
        let cmds = toolbar
            .tick_with_cursor(
                &mut d2d,
                500 + (step_idx as u64) * 20,
                (sx, sy),
                Some(target_a.id()),
                false,
                &config,
                &registry,
                |_| OverlayFeatureFlags::default(),
            )
            .expect("dispatch button action");
        assert_eq!(
            cmds,
            vec![ToolbarCommand::Window {
                hwnd: target_a.id(),
                action: expected_action,
            }]
        );
    }

    toolbar.shutdown_all();
}

#[test]
fn opacity_subpanel_slider_drag_wheel_and_click_through_ghost_window_rescue() {
    let _guard = TOOLBAR_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    ensure_dpi_aware();

    let target_a = TestTargetWindow::create(
        RectI32::new(150, 130, 750, 510),
        "Click-Through Ghost Window A",
        false,
    );

    let mut d2d = D2dContext::new().expect("D2dContext::new");
    let mut registry = WindowStateRegistry::with_in_memory_ledger();
    registry
        .set_opacity_alpha(target_a.id(), percent_to_alpha(75))
        .expect("set 75% opacity");
    registry
        .set_click_through(target_a.id(), true)
        .expect("enable click-through on target A");

    let live_state = ToolbarTargetState::from_registry_and_overlays(
        target_a.id(),
        &AppConfig::default(),
        &registry,
        OverlayFeatureFlags::default(),
    );
    assert!(live_state.click_through);
    assert_eq!(live_state.opacity_percent, 75);

    let mut config = AppConfig::default();
    config.hover_toolbar.trigger_mode = ToolbarTriggerMode::CenterArrow;
    config.hover_toolbar.hover_delay_ms = 0;
    let mut toolbar = HoverToolbarOverlay::new();

    // Pass foreground_hwnd = None because target A is WS_EX_TRANSPARENT click-through!
    let trigger_pt = rect_center(
        compute_trigger_hotzone(target_a.id(), ToolbarTriggerMode::CenterArrow).expect("hotzone"),
    );
    expand_via_cue_click(
        &mut toolbar,
        &mut d2d,
        100,
        trigger_pt,
        None,
        &config,
        &registry,
        |_| OverlayFeatureFlags::default(),
    );
    assert!(
        toolbar.is_expanded(),
        "HoverToolbarOverlay must rescue click-through windows even when foreground_hwnd is None"
    );
    assert_eq!(toolbar.active_target_hwnd(), Some(target_a.id()));

    // Move cursor over Opacity button -> Opacity sub-panel opens.
    let opacity_btn_rect = toolbar
        .button_screen_rect(ToolbarButtonId::Opacity)
        .expect("Opacity button rect");
    let opacity_pt = rect_center(opacity_btn_rect);
    toolbar
        .tick_with_cursor(
            &mut d2d,
            150,
            opacity_pt,
            None,
            false,
            &config,
            &registry,
            |_| OverlayFeatureFlags::default(),
        )
        .expect("open Opacity sub-panel");

    assert_eq!(
        toolbar.active_subpanel_kind(),
        Some(ToolbarSubPanelKind::Opacity)
    );
    let sub_id = toolbar.subpanel_hwnd().expect("subpanel hwnd created");
    let sub_raw = hwnd_from_id(sub_id);
    assert!(unsafe { IsWindowVisible(sub_raw).as_bool() });
    assert_eq!(
        get_window_class_name(sub_id),
        "LumaPane.HoverToolbarSubPanel"
    );
    let ma = unsafe {
        SendMessageW(
            sub_raw,
            WM_MOUSEACTIVATE,
            WPARAM(target_a.hwnd.0 as usize),
            LPARAM(1),
        )
    };
    assert_eq!(ma, LRESULT(MA_NOACTIVATE as isize));

    let sub_rect = toolbar.subpanel_screen_rect().expect("subpanel rect");
    let track_rect = toolbar
        .subpanel_slider_track_screen_rect()
        .expect("opacity slider track rect");
    let track_cy = (track_rect.top + track_rect.bottom) / 2 - sub_rect.top;
    let track_left_cx = track_rect.left - sub_rect.left;
    let track_mid_cx = (track_rect.left + track_rect.right) / 2 - sub_rect.left;
    let track_right_cx = track_rect.right - sub_rect.left;

    // Test MouseWheel directly on Opacity button (-120 -> -5% from 75% to 70%) and on sub-panel (+120 -> +5% from 75% to 80%).
    let tb_raw = hwnd_from_id(toolbar.toolbar_hwnd().expect("toolbar hwnd"));
    unsafe {
        SendMessageW(
            tb_raw,
            WM_MOUSEWHEEL,
            pack_wheel_wparam(-120, 0),
            pack_signed_lparam_xy(opacity_pt.0 as i16, opacity_pt.1 as i16),
        );
    }
    let btn_wheel_cmds = toolbar
        .tick_with_cursor(
            &mut d2d,
            165,
            opacity_pt,
            None,
            false,
            &config,
            &registry,
            |_| OverlayFeatureFlags::default(),
        )
        .expect("wheel adjust opacity on main button");
    assert_eq!(
        btn_wheel_cmds,
        vec![ToolbarCommand::Window {
            hwnd: target_a.id(),
            action: WindowAction::SetOpacityAlpha(percent_to_alpha(70)),
        }]
    );

    // Test MouseWheel (+120 -> +5% from 75% to 80%) on Opacity sub-panel.
    let sub_center = rect_center(sub_rect);
    unsafe {
        SendMessageW(
            sub_raw,
            WM_MOUSEWHEEL,
            pack_wheel_wparam(120, 0),
            pack_signed_lparam_xy(sub_center.0 as i16, sub_center.1 as i16),
        );
    }
    let wheel_cmds = toolbar
        .tick_with_cursor(
            &mut d2d,
            180,
            sub_center,
            None,
            false,
            &config,
            &registry,
            |_| OverlayFeatureFlags::default(),
        )
        .expect("wheel adjust opacity");
    assert_eq!(
        wheel_cmds,
        vec![ToolbarCommand::Window {
            hwnd: target_a.id(),
            action: WindowAction::SetOpacityAlpha(percent_to_alpha(80)),
        }]
    );

    // Drag across Opacity slider track: 10% -> ~55% -> 100%.
    unsafe {
        SendMessageW(
            sub_raw,
            WM_LBUTTONDOWN,
            WPARAM(1),
            pack_signed_lparam_xy(track_left_cx as i16, track_cy as i16),
        );
        SendMessageW(
            sub_raw,
            WM_MOUSEMOVE,
            WPARAM(1),
            pack_signed_lparam_xy(track_mid_cx as i16, track_cy as i16),
        );
        SendMessageW(
            sub_raw,
            WM_MOUSEMOVE,
            WPARAM(1),
            pack_signed_lparam_xy(track_right_cx as i16, track_cy as i16),
        );
        SendMessageW(
            sub_raw,
            WM_LBUTTONUP,
            WPARAM(0),
            pack_signed_lparam_xy(track_right_cx as i16, track_cy as i16),
        );
    }

    let drag_cmds = toolbar
        .tick_with_cursor(
            &mut d2d,
            220,
            rect_center(track_rect),
            None,
            false,
            &config,
            &registry,
            |_| OverlayFeatureFlags::default(),
        )
        .expect("drag opacity slider");

    assert_eq!(drag_cmds.len(), 3);
    assert_eq!(
        drag_cmds[0],
        ToolbarCommand::Window {
            hwnd: target_a.id(),
            action: WindowAction::SetOpacityAlpha(percent_to_alpha(3)),
        }
    );
    match drag_cmds[1] {
        ToolbarCommand::Window {
            hwnd,
            action: WindowAction::SetOpacityAlpha(alpha),
        } => {
            assert_eq!(hwnd, target_a.id());
            let pct = alpha_to_percent(alpha);
            assert!(
                (49..=55).contains(&pct),
                "expected midpoint percent ~52%, got {pct}%"
            );
        }
        ref other => panic!("unexpected midpoint drag command: {other:?}"),
    }
    assert_eq!(
        drag_cmds[2],
        ToolbarCommand::Window {
            hwnd: target_a.id(),
            action: WindowAction::SetOpacityAlpha(percent_to_alpha(100)),
        }
    );

    // Click the "点击穿透" checkbox row to rescue the click-through ghost window!
    let checkbox_rect = toolbar
        .subpanel_opacity_checkbox_screen_rect()
        .expect("click-through checkbox rect");
    let (cb_sx, cb_sy) = rect_center(checkbox_rect);
    send_left_click_client(sub_raw, cb_sx - sub_rect.left, cb_sy - sub_rect.top);

    let rescue_cmds = toolbar
        .tick_with_cursor(
            &mut d2d,
            260,
            (cb_sx, cb_sy),
            None,
            false,
            &config,
            &registry,
            |_| OverlayFeatureFlags::default(),
        )
        .expect("click rescue checkbox");

    assert_eq!(
        rescue_cmds,
        vec![ToolbarCommand::Window {
            hwnd: target_a.id(),
            action: WindowAction::SetClickThrough(false),
        }]
    );

    registry
        .set_click_through(target_a.id(), false)
        .expect("clear click-through via registry");
    let ex_after_rescue =
        WINDOW_EX_STYLE(unsafe { GetWindowLongPtrW(target_a.hwnd, GWL_EXSTYLE) } as u32);
    assert_eq!(ex_after_rescue & WS_EX_TRANSPARENT, WINDOW_EX_STYLE(0));

    toolbar.shutdown_all();
}

#[test]
fn pip_filters_and_spotlight_subpanels_location_follow_and_auto_collapse() {
    let _guard = TOOLBAR_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    ensure_dpi_aware();

    let target_a = TestTargetWindow::create(
        RectI32::new(180, 150, 780, 530),
        "PiP, Filters & Spotlight SubPanel Target",
        false,
    );

    let mut d2d = D2dContext::new().expect("D2dContext::new");
    let registry = WindowStateRegistry::with_in_memory_ledger();
    let mut config = AppConfig::default();
    config.hover_toolbar.trigger_mode = ToolbarTriggerMode::CenterArrow;
    config.hover_toolbar.hover_delay_ms = 0;
    config.pip.hide_original_window = true;
    config.filters.paper_warmth = 65;
    config.filters.acrylic_opacity_percent = 72;
    config.spotlight.circle_radius_px = 180;
    config.spotlight.dim_opacity_percent = 65;

    let mut toolbar = HoverToolbarOverlay::new();
    let trigger_pt = rect_center(
        compute_trigger_hotzone(target_a.id(), ToolbarTriggerMode::CenterArrow).expect("hotzone"),
    );

    // Expand main capsule.
    expand_via_cue_click(
        &mut toolbar,
        &mut d2d,
        100,
        trigger_pt,
        Some(target_a.id()),
        &config,
        &registry,
        |_| OverlayFeatureFlags {
            pip_active: true,
            pip_interact: true,
            ..OverlayFeatureFlags::default()
        },
    );
    assert!(toolbar.is_expanded());

    // Hover Pip button -> open Pip sub-panel and click all 3 controls.
    let pip_btn_pt = rect_center(
        toolbar
            .button_screen_rect(ToolbarButtonId::Pip)
            .expect("Pip button"),
    );
    toolbar
        .tick_with_cursor(
            &mut d2d,
            140,
            pip_btn_pt,
            Some(target_a.id()),
            false,
            &config,
            &registry,
            |_| OverlayFeatureFlags {
                pip_active: true,
                pip_interact: true,
                ..OverlayFeatureFlags::default()
            },
        )
        .expect("hover Pip button");
    assert_eq!(
        toolbar.active_subpanel_kind(),
        Some(ToolbarSubPanelKind::Pip)
    );

    let sub_raw = hwnd_from_id(toolbar.subpanel_hwnd().expect("subpanel hwnd"));
    let sub_rect = toolbar.subpanel_screen_rect().expect("pip subpanel rect");

    let crop_rect = toolbar
        .subpanel_pip_item_screen_rect(PipSubPanelItem::StartCrop)
        .expect("StartCrop row");
    let interact_rect = toolbar
        .subpanel_pip_item_screen_rect(PipSubPanelItem::ToggleInteract)
        .expect("ToggleInteract row");
    let hide_orig_rect = toolbar
        .subpanel_pip_item_screen_rect(PipSubPanelItem::ToggleHideOriginal)
        .expect("ToggleHideOriginal row");

    for r in [crop_rect, interact_rect, hide_orig_rect] {
        let (sx, sy) = rect_center(r);
        send_left_click_client(sub_raw, sx - sub_rect.left, sy - sub_rect.top);
    }

    let pip_cmds = toolbar
        .tick_with_cursor(
            &mut d2d,
            180,
            rect_center(interact_rect),
            Some(target_a.id()),
            false,
            &config,
            &registry,
            |_| OverlayFeatureFlags {
                pip_active: true,
                pip_interact: true,
                ..OverlayFeatureFlags::default()
            },
        )
        .expect("dispatch Pip sub-panel clicks");

    assert_eq!(
        pip_cmds,
        vec![
            ToolbarCommand::Window {
                hwnd: target_a.id(),
                action: WindowAction::StartPipCrop,
            },
            ToolbarCommand::Window {
                hwnd: target_a.id(),
                action: WindowAction::TogglePipInteract,
            },
            ToolbarCommand::SetPipHideOriginal(false),
        ]
    );

    // Hover Dark ("视觉滤镜") button -> switch to Filters sub-panel, click Monochrome + Acrylic, and drag slider.
    let dark_btn_pt = rect_center(
        toolbar
            .button_screen_rect(ToolbarButtonId::Dark)
            .expect("Dark button"),
    );
    let acrylic_flags = OverlayFeatureFlags {
        acrylic_active: true,
        ..OverlayFeatureFlags::default()
    };
    toolbar
        .tick_with_cursor(
            &mut d2d,
            220,
            dark_btn_pt,
            Some(target_a.id()),
            false,
            &config,
            &registry,
            |_| acrylic_flags,
        )
        .expect("hover Dark button");
    assert_eq!(
        toolbar.active_subpanel_kind(),
        Some(ToolbarSubPanelKind::Filters)
    );

    let filters_sub_rect = toolbar
        .subpanel_screen_rect()
        .expect("filters subpanel rect");
    let mono_row = toolbar
        .subpanel_filter_item_screen_rect(FilterSubPanelItem::Monochrome)
        .expect("Monochrome chip");
    let paper_row = toolbar
        .subpanel_filter_item_screen_rect(FilterSubPanelItem::PaperTint)
        .expect("PaperTint chip");
    for r in [mono_row, paper_row] {
        let (sx, sy) = rect_center(r);
        send_left_click_client(
            sub_raw,
            sx - filters_sub_rect.left,
            sy - filters_sub_rect.top,
        );
    }
    let filter_click_cmds = toolbar
        .tick_with_cursor(
            &mut d2d,
            240,
            rect_center(paper_row),
            Some(target_a.id()),
            false,
            &config,
            &registry,
            |_| acrylic_flags,
        )
        .expect("dispatch Filters sub-panel clicks");
    assert_eq!(
        filter_click_cmds,
        vec![
            ToolbarCommand::Window {
                hwnd: target_a.id(),
                action: WindowAction::ToggleWindowFilter(WindowFilterToggleKind::Monochrome),
            },
            ToolbarCommand::Window {
                hwnd: target_a.id(),
                action: WindowAction::ToggleWindowFilter(WindowFilterToggleKind::PaperTint),
            },
        ]
    );

    // When acrylic_active=true, dragging the Filters slider updates AcrylicOpacity (35..=95%).
    let slider_track = toolbar
        .subpanel_slider_track_screen_rect()
        .expect("filters slider track");
    let slider_cy = (slider_track.top + slider_track.bottom) / 2 - filters_sub_rect.top;
    let slider_left_cx = slider_track.left - filters_sub_rect.left;
    let slider_mid_cx = (slider_track.left + slider_track.right) / 2 - filters_sub_rect.left;
    let slider_right_cx = slider_track.right - filters_sub_rect.left;

    unsafe {
        SendMessageW(
            sub_raw,
            WM_LBUTTONDOWN,
            WPARAM(1),
            pack_signed_lparam_xy(slider_left_cx as i16, slider_cy as i16),
        );
        SendMessageW(
            sub_raw,
            WM_MOUSEMOVE,
            WPARAM(1),
            pack_signed_lparam_xy(slider_mid_cx as i16, slider_cy as i16),
        );
        SendMessageW(
            sub_raw,
            WM_MOUSEMOVE,
            WPARAM(1),
            pack_signed_lparam_xy(slider_right_cx as i16, slider_cy as i16),
        );
        SendMessageW(
            sub_raw,
            WM_LBUTTONUP,
            WPARAM(0),
            pack_signed_lparam_xy(slider_right_cx as i16, slider_cy as i16),
        );
    }

    let acrylic_cmds = toolbar
        .tick_with_cursor(
            &mut d2d,
            260,
            rect_center(slider_track),
            Some(target_a.id()),
            false,
            &config,
            &registry,
            |_| acrylic_flags,
        )
        .expect("drag Filters acrylic opacity slider");
    assert_eq!(acrylic_cmds.len(), 3);
    assert_eq!(
        acrylic_cmds[0],
        ToolbarCommand::SetAcrylicOpacity(ACRYLIC_OPACITY_MIN_PERCENT)
    );
    match acrylic_cmds[1] {
        ToolbarCommand::SetAcrylicOpacity(pct) => {
            assert!(
                (62..=68).contains(&pct),
                "expected midpoint acrylic opacity ~65%, got {pct}"
            );
        }
        ref other => panic!("unexpected midpoint acrylic command: {other:?}"),
    }
    assert_eq!(
        acrylic_cmds[2],
        ToolbarCommand::SetAcrylicOpacity(ACRYLIC_OPACITY_MAX_PERCENT)
    );
    config.filters.acrylic_opacity_percent = ACRYLIC_OPACITY_MAX_PERCENT;

    // Hover Spotlight button -> switch to Spotlight sub-panel, click ShapeReadingRuler, and drag CircleRadius & DimOpacity sliders.
    let spt_btn_pt = rect_center(
        toolbar
            .button_screen_rect(ToolbarButtonId::Spotlight)
            .expect("Spotlight button"),
    );
    let spt_flags = OverlayFeatureFlags {
        spotlight_active: true,
        ..OverlayFeatureFlags::default()
    };
    toolbar
        .tick_with_cursor(
            &mut d2d,
            280,
            spt_btn_pt,
            Some(target_a.id()),
            false,
            &config,
            &registry,
            |_| spt_flags,
        )
        .expect("hover Spotlight button");
    assert_eq!(
        toolbar.active_subpanel_kind(),
        Some(ToolbarSubPanelKind::Spotlight)
    );
    let spt_sub_rect = toolbar
        .subpanel_screen_rect()
        .expect("spotlight subpanel rect");
    let ruler_btn = toolbar
        .subpanel_spotlight_item_screen_rect(SpotlightSubPanelItem::ShapeReadingRuler)
        .expect("ShapeReadingRuler button");
    let (rx, ry) = rect_center(ruler_btn);
    send_left_click_client(sub_raw, rx - spt_sub_rect.left, ry - spt_sub_rect.top);
    let spt_click_cmds = toolbar
        .tick_with_cursor(
            &mut d2d,
            290,
            (rx, ry),
            Some(target_a.id()),
            false,
            &config,
            &registry,
            |_| spt_flags,
        )
        .expect("click ShapeReadingRuler");
    assert_eq!(
        spt_click_cmds,
        vec![ToolbarCommand::SetSpotlightShape(
            SpotlightShape::ReadingRuler
        )]
    );

    let radius_track = toolbar
        .subpanel_slider_track_screen_rect()
        .expect("spotlight radius track");
    let dim_track = toolbar
        .subpanel_spotlight_dim_track_screen_rect()
        .expect("spotlight dim opacity track");
    assert!(dim_track.top > radius_track.bottom);

    let r_cy = (radius_track.top + radius_track.bottom) / 2 - spt_sub_rect.top;
    unsafe {
        SendMessageW(
            sub_raw,
            WM_LBUTTONDOWN,
            WPARAM(1),
            pack_signed_lparam_xy((radius_track.left - spt_sub_rect.left) as i16, r_cy as i16),
        );
        SendMessageW(
            sub_raw,
            WM_MOUSEMOVE,
            WPARAM(1),
            pack_signed_lparam_xy((radius_track.right - spt_sub_rect.left) as i16, r_cy as i16),
        );
        SendMessageW(
            sub_raw,
            WM_LBUTTONUP,
            WPARAM(0),
            pack_signed_lparam_xy((radius_track.right - spt_sub_rect.left) as i16, r_cy as i16),
        );
    }
    let radius_cmds = toolbar
        .tick_with_cursor(
            &mut d2d,
            305,
            rect_center(radius_track),
            Some(target_a.id()),
            false,
            &config,
            &registry,
            |_| spt_flags,
        )
        .expect("drag Spotlight radius slider");
    assert_eq!(
        radius_cmds,
        vec![
            ToolbarCommand::SetSpotlightCircleRadius(SPOTLIGHT_CIRCLE_RADIUS_MIN_PX),
            ToolbarCommand::SetSpotlightCircleRadius(SPOTLIGHT_CIRCLE_RADIUS_MAX_PX),
        ]
    );
    config.spotlight.circle_radius_px = SPOTLIGHT_CIRCLE_RADIUS_MAX_PX;

    // Verify on_target_location_changed translates both capsule & sub-panel with 0-pixel redraw!
    let capsule_before = toolbar.capsule_screen_rect().expect("capsule before move");
    let sub_before = toolbar
        .subpanel_screen_rect()
        .expect("subpanel before move");
    let redraws_before = (
        toolbar.capsule_redraw_count(),
        toolbar.subpanel_redraw_count(),
    );

    unsafe {
        SetWindowPos(
            target_a.hwnd,
            HWND::default(),
            240,
            190,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        )
        .expect("translate target window");
    }
    pump_messages();

    toolbar
        .on_target_location_changed(&mut d2d, target_a.id(), &config, &registry)
        .expect("on_target_location_changed");

    let capsule_after = toolbar.capsule_screen_rect().expect("capsule after move");
    let sub_after = toolbar.subpanel_screen_rect().expect("subpanel after move");
    assert_eq!(capsule_after.left - capsule_before.left, 60);
    assert_eq!(capsule_after.top - capsule_before.top, 40);
    assert_eq!(sub_after.left - sub_before.left, 60);
    assert_eq!(sub_after.top - sub_before.top, 40);
    assert_eq!(
        (
            toolbar.capsule_redraw_count(),
            toolbar.subpanel_redraw_count()
        ),
        redraws_before,
        "pure target window translation must reposition capsule & sub-panel with 0 Direct2D redraws"
    );

    // Move cursor far away outside all safe zones -> stays open during grace period, collapses after grace.
    let tb_raw = hwnd_from_id(toolbar.toolbar_hwnd().expect("toolbar hwnd"));
    toolbar
        .tick_with_cursor(
            &mut d2d,
            1_000,
            (5, 5),
            Some(target_a.id()),
            false,
            &config,
            &registry,
            |_| OverlayFeatureFlags::default(),
        )
        .expect("start leave grace");
    assert!(toolbar.is_expanded());

    toolbar
        .tick_with_cursor(
            &mut d2d,
            1_000 + TOOLBAR_GRACE_PERIOD_MS - 40,
            (5, 5),
            Some(target_a.id()),
            false,
            &config,
            &registry,
            |_| OverlayFeatureFlags::default(),
        )
        .expect("still within grace");
    assert!(toolbar.is_expanded());

    toolbar
        .tick_with_cursor(
            &mut d2d,
            1_000 + TOOLBAR_GRACE_PERIOD_MS + 20,
            (5, 5),
            Some(target_a.id()),
            false,
            &config,
            &registry,
            |_| OverlayFeatureFlags::default(),
        )
        .expect("collapse past grace");
    assert!(!toolbar.is_expanded());
    assert_eq!(toolbar.active_subpanel_kind(), None);
    assert!(!unsafe { IsWindowVisible(tb_raw).as_bool() });
    assert!(!unsafe { IsWindowVisible(sub_raw).as_bool() });

    // Re-expand and verify fullscreen_paused = true immediately collapses both windows.
    let moved_trigger_pt = rect_center(
        compute_trigger_hotzone(target_a.id(), ToolbarTriggerMode::CenterArrow)
            .expect("moved hotzone"),
    );
    expand_via_cue_click(
        &mut toolbar,
        &mut d2d,
        2_000,
        moved_trigger_pt,
        Some(target_a.id()),
        &config,
        &registry,
        |_| OverlayFeatureFlags::default(),
    );
    assert!(toolbar.is_expanded());

    toolbar
        .tick_with_cursor(
            &mut d2d,
            2_050,
            moved_trigger_pt,
            Some(target_a.id()),
            true,
            &config,
            &registry,
            |_| OverlayFeatureFlags::default(),
        )
        .expect("collapse on fullscreen pause");
    assert!(!toolbar.is_expanded());
    assert!(!unsafe { IsWindowVisible(tb_raw).as_bool() });

    // Re-expand and verify disabling all visible buttons collapses immediately and stops periodic tick.
    expand_via_cue_click(
        &mut toolbar,
        &mut d2d,
        2_070,
        moved_trigger_pt,
        Some(target_a.id()),
        &config,
        &registry,
        |_| OverlayFeatureFlags::default(),
    );
    assert!(toolbar.is_expanded());

    let mut all_hidden_cfg = config.clone();
    for item in &mut all_hidden_cfg.hover_toolbar.buttons {
        item.visible = false;
    }
    assert!(!toolbar.needs_periodic_tick(&all_hidden_cfg));
    toolbar
        .tick(
            &mut d2d,
            2_080,
            Some(target_a.id()),
            false,
            &all_hidden_cfg,
            &registry,
            |_| OverlayFeatureFlags::default(),
        )
        .expect("collapse via GetCursorPos tick when all buttons hidden");
    assert!(!toolbar.is_expanded());
    assert!(!unsafe { IsWindowVisible(tb_raw).as_bool() });

    // Re-expand and verify target destruction cleans up active target & hides windows.
    expand_via_cue_click(
        &mut toolbar,
        &mut d2d,
        2_100,
        moved_trigger_pt,
        Some(target_a.id()),
        &config,
        &registry,
        |_| OverlayFeatureFlags::default(),
    );
    assert!(toolbar.is_expanded());

    let destroyed_id = target_a.id();
    target_a.destroy_now();
    toolbar.on_target_destroyed(destroyed_id);
    assert!(!toolbar.is_expanded());
    assert_eq!(toolbar.active_target_hwnd(), None);
    assert!(!unsafe { IsWindowVisible(tb_raw).as_bool() });

    toolbar.shutdown_all();
    assert!(!unsafe { IsWindow(tb_raw).as_bool() });
    assert!(!unsafe { IsWindow(sub_raw).as_bool() });
}

#[test]
fn slider_drag_pins_active_subpanel_across_other_buttons_and_resets_state_on_switch() {
    let _guard = TOOLBAR_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    ensure_dpi_aware();

    let target = TestTargetWindow::create(
        RectI32::new(160, 140, 760, 520),
        "Slider Drag Pinning & Reset Target",
        false,
    );

    let mut d2d = D2dContext::new().expect("D2dContext::new");
    let registry = WindowStateRegistry::with_in_memory_ledger();
    let mut config = AppConfig::default();
    config.hover_toolbar.trigger_mode = ToolbarTriggerMode::CenterArrow;
    config.hover_toolbar.hover_delay_ms = 0;

    let mut toolbar = HoverToolbarOverlay::new();
    let trigger_pt = rect_center(
        compute_trigger_hotzone(target.id(), ToolbarTriggerMode::CenterArrow).expect("hotzone"),
    );

    // Expand toolbar and hover Opacity button to open Opacity sub-panel.
    expand_via_cue_click(
        &mut toolbar,
        &mut d2d,
        100,
        trigger_pt,
        Some(target.id()),
        &config,
        &registry,
        |_| OverlayFeatureFlags::default(),
    );

    let opacity_pt = rect_center(
        toolbar
            .button_screen_rect(ToolbarButtonId::Opacity)
            .expect("Opacity button"),
    );
    let pip_rect = toolbar
        .button_screen_rect(ToolbarButtonId::Pip)
        .expect("Pip button");
    let pip_pt = rect_center(pip_rect);

    toolbar
        .tick_with_cursor(
            &mut d2d,
            120,
            opacity_pt,
            Some(target.id()),
            false,
            &config,
            &registry,
            |_| OverlayFeatureFlags::default(),
        )
        .expect("open Opacity sub-panel");
    assert_eq!(
        toolbar.active_subpanel_kind(),
        Some(ToolbarSubPanelKind::Opacity)
    );

    let tb_raw = hwnd_from_id(toolbar.toolbar_hwnd().expect("toolbar hwnd"));
    let sub_raw = hwnd_from_id(toolbar.subpanel_hwnd().expect("subpanel hwnd"));
    let sub_rect = toolbar.subpanel_screen_rect().expect("subpanel rect");
    let track_rect = toolbar
        .subpanel_slider_track_screen_rect()
        .expect("opacity track");
    let track_cy = (track_rect.top + track_rect.bottom) / 2 - sub_rect.top;
    let track_left_cx = track_rect.left - sub_rect.left;
    let track_mid_cx = (track_rect.left + track_rect.right) / 2 - sub_rect.left;
    let track_right_cx = track_rect.right - sub_rect.left;

    // Begin dragging Opacity slider (MouseDown without MouseUp) and move cursor upward onto Pip button!
    unsafe {
        SendMessageW(
            sub_raw,
            WM_LBUTTONDOWN,
            WPARAM(1),
            pack_signed_lparam_xy(track_left_cx as i16, track_cy as i16),
        );
        SendMessageW(
            sub_raw,
            WM_MOUSEMOVE,
            WPARAM(1),
            pack_signed_lparam_xy(track_mid_cx as i16, track_cy as i16),
        );
    }

    let mid_drag_cmds = toolbar
        .tick_with_cursor(
            &mut d2d,
            150,
            pip_pt,
            Some(target.id()),
            false,
            &config,
            &registry,
            |_| OverlayFeatureFlags::default(),
        )
        .expect("mid-drag across Pip button");

    assert_eq!(
        toolbar.active_subpanel_kind(),
        Some(ToolbarSubPanelKind::Opacity),
        "active slider drag must keep Opacity sub-panel pinned even when cursor crosses Pip button"
    );
    assert_eq!(mid_drag_cmds.len(), 2);
    assert_eq!(
        mid_drag_cmds[0],
        ToolbarCommand::Window {
            hwnd: target.id(),
            action: WindowAction::SetOpacityAlpha(percent_to_alpha(3)),
        }
    );

    // Release MouseUp on subpanel while cursor remains on Pip button -> drag ends and next tick opens Pip!
    unsafe {
        SendMessageW(
            sub_raw,
            WM_LBUTTONUP,
            WPARAM(0),
            pack_signed_lparam_xy(track_right_cx as i16, track_cy as i16),
        );
    }
    let release_cmds = toolbar
        .tick_with_cursor(
            &mut d2d,
            180,
            pip_pt,
            Some(target.id()),
            false,
            &config,
            &registry,
            |_| OverlayFeatureFlags::default(),
        )
        .expect("release slider drag while over Pip button");
    assert_eq!(
        release_cmds,
        vec![ToolbarCommand::Window {
            hwnd: target.id(),
            action: WindowAction::SetOpacityAlpha(percent_to_alpha(100)),
        }]
    );
    assert_eq!(
        toolbar.active_subpanel_kind(),
        Some(ToolbarSubPanelKind::Pip),
        "after MouseUp ends drag, hovering Pip button must switch cleanly to Pip sub-panel"
    );

    // Verify pressed discrete control state resets cleanly across sub-panel switches:
    // Press MouseDown on Pip StartCrop row (no MouseUp), switch to Opacity, switch back to Pip, send orphan MouseUp.
    let pip_sub_rect = toolbar.subpanel_screen_rect().expect("pip subpanel rect");
    let crop_rect = toolbar
        .subpanel_pip_item_screen_rect(PipSubPanelItem::StartCrop)
        .expect("StartCrop row");
    let (crop_sx, crop_sy) = rect_center(crop_rect);
    let crop_cx = crop_sx - pip_sub_rect.left;
    let crop_cy = crop_sy - pip_sub_rect.top;

    unsafe {
        SendMessageW(
            sub_raw,
            WM_LBUTTONDOWN,
            WPARAM(1),
            pack_signed_lparam_xy(crop_cx as i16, crop_cy as i16),
        );
    }
    toolbar
        .tick_with_cursor(
            &mut d2d,
            210,
            opacity_pt,
            Some(target.id()),
            false,
            &config,
            &registry,
            |_| OverlayFeatureFlags::default(),
        )
        .expect("switch from Pip to Opacity while pressed");
    assert_eq!(
        toolbar.active_subpanel_kind(),
        Some(ToolbarSubPanelKind::Opacity)
    );

    // Also verify starting an Opacity drag, crossing onto Pip button, and releasing WM_LBUTTONUP on toolbar_hwnd clears drag!
    let opacity_sub_rect = toolbar
        .subpanel_screen_rect()
        .expect("opacity subpanel rect");
    let opacity_track = toolbar
        .subpanel_slider_track_screen_rect()
        .expect("opacity track 2");
    unsafe {
        SendMessageW(
            sub_raw,
            WM_LBUTTONDOWN,
            WPARAM(1),
            pack_signed_lparam_xy(
                (opacity_track.left - opacity_sub_rect.left) as i16,
                ((opacity_track.top + opacity_track.bottom) / 2 - opacity_sub_rect.top) as i16,
            ),
        );
    }
    toolbar
        .tick_with_cursor(
            &mut d2d,
            230,
            pip_pt,
            Some(target.id()),
            false,
            &config,
            &registry,
            |_| OverlayFeatureFlags::default(),
        )
        .expect("drag pinned on Opacity while over Pip");
    assert_eq!(
        toolbar.active_subpanel_kind(),
        Some(ToolbarSubPanelKind::Opacity)
    );

    let capsule_rect = toolbar.capsule_screen_rect().expect("capsule rect");
    unsafe {
        SendMessageW(
            tb_raw,
            WM_LBUTTONUP,
            WPARAM(0),
            pack_signed_lparam_xy(
                (pip_pt.0 - capsule_rect.left) as i16,
                (pip_pt.1 - capsule_rect.top) as i16,
            ),
        );
    }
    let toolbar_up_cmds = toolbar
        .tick_with_cursor(
            &mut d2d,
            250,
            pip_pt,
            Some(target.id()),
            false,
            &config,
            &registry,
            |_| OverlayFeatureFlags::default(),
        )
        .expect("release drag over main toolbar");
    assert!(
        toolbar_up_cmds.is_empty(),
        "releasing drag over main toolbar must not trigger Pip click"
    );
    assert_eq!(
        toolbar.active_subpanel_kind(),
        Some(ToolbarSubPanelKind::Pip),
        "releasing drag over main toolbar must clear active_drag and switch to Pip"
    );

    // Send orphan MouseUp on Pip StartCrop row -> must NOT fire stale pressed_subpanel_control!
    let pip_sub_rect_2 = toolbar.subpanel_screen_rect().expect("pip subpanel rect 2");
    let crop_rect_2 = toolbar
        .subpanel_pip_item_screen_rect(PipSubPanelItem::StartCrop)
        .expect("StartCrop row 2");
    let (crop_sx2, crop_sy2) = rect_center(crop_rect_2);
    unsafe {
        SendMessageW(
            sub_raw,
            WM_LBUTTONUP,
            WPARAM(0),
            pack_signed_lparam_xy(
                (crop_sx2 - pip_sub_rect_2.left) as i16,
                (crop_sy2 - pip_sub_rect_2.top) as i16,
            ),
        );
    }
    let orphan_cmds = toolbar
        .tick_with_cursor(
            &mut d2d,
            270,
            (crop_sx2, crop_sy2),
            Some(target.id()),
            false,
            &config,
            &registry,
            |_| OverlayFeatureFlags::default(),
        )
        .expect("orphan MouseUp after subpanel switch");
    assert!(
        orphan_cmds.is_empty(),
        "switching sub-panels must reset pressed_subpanel_control so orphan MouseUp emits nothing"
    );

    toolbar.shutdown_all();
}

#[test]
fn location_change_invalidates_stale_bitmap_on_state_mutation_while_preserving_zero_redraw_translation(
) {
    let _guard = TOOLBAR_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    ensure_dpi_aware();

    let target = TestTargetWindow::create(
        RectI32::new(150, 130, 750, 510),
        "Cache Validation On Location Change",
        false,
    );

    let mut d2d = D2dContext::new().expect("D2dContext::new");
    let mut registry = WindowStateRegistry::with_in_memory_ledger();
    let mut config = AppConfig::default();
    config.hover_toolbar.trigger_mode = ToolbarTriggerMode::CenterArrow;
    config.hover_toolbar.hover_delay_ms = 0;

    let mut toolbar = HoverToolbarOverlay::new();
    let active_flags = OverlayFeatureFlags {
        pip_active: true,
        pip_interact: true,
        shader_effects: WindowShaderEffects {
            smart_dark: true,
            ..WindowShaderEffects::default()
        },
        acrylic_active: false,
        anchor_active: true,
        ..OverlayFeatureFlags::default()
    };

    let trigger_pt = rect_center(
        compute_trigger_hotzone(target.id(), ToolbarTriggerMode::CenterArrow).expect("hotzone"),
    );
    expand_via_cue_click(
        &mut toolbar,
        &mut d2d,
        100,
        trigger_pt,
        Some(target.id()),
        &config,
        &registry,
        |_| active_flags,
    );

    let opacity_pt = rect_center(
        toolbar
            .button_screen_rect(ToolbarButtonId::Opacity)
            .expect("Opacity button"),
    );
    toolbar
        .tick_with_cursor(
            &mut d2d,
            120,
            opacity_pt,
            Some(target.id()),
            false,
            &config,
            &registry,
            |_| active_flags,
        )
        .expect("open Opacity sub-panel");

    let redraws_initial = (
        toolbar.capsule_redraw_count(),
        toolbar.subpanel_redraw_count(),
    );

    // 1. Pure translation with unchanged registry/config & preserved OverlayFeatureFlags -> 0 redraws!
    unsafe {
        SetWindowPos(
            target.hwnd,
            HWND::default(),
            170,
            145,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        )
        .expect("translate 1");
    }
    pump_messages();
    toolbar
        .on_target_location_changed(&mut d2d, target.id(), &config, &registry)
        .expect("location changed pure translation 1");
    assert_eq!(
        (
            toolbar.capsule_redraw_count(),
            toolbar.subpanel_redraw_count()
        ),
        redraws_initial,
        "pure translation with preserved OverlayFeatureFlags must perform 0 Direct2D redraws"
    );

    // 2. Mutate target state in registry (topmost + opacity + click-through) before location change -> MUST redraw both!
    registry
        .set_topmost(target.id(), true, true)
        .expect("enable topmost");
    registry
        .set_opacity_alpha(target.id(), percent_to_alpha(55))
        .expect("set 55% opacity");
    registry
        .set_click_through(target.id(), true)
        .expect("set click-through");

    unsafe {
        SetWindowPos(
            target.hwnd,
            HWND::default(),
            195,
            165,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        )
        .expect("translate 2");
    }
    pump_messages();
    toolbar
        .on_target_location_changed(&mut d2d, target.id(), &config, &registry)
        .expect("location changed after registry state mutation");
    assert_eq!(
        toolbar.capsule_redraw_count(),
        redraws_initial.0 + 1,
        "toggling topmost/opacity must invalidate main capsule cache on location change"
    );
    assert_eq!(
        toolbar.subpanel_redraw_count(),
        redraws_initial.1 + 1,
        "changing opacity/click-through must invalidate Opacity sub-panel cache on location change"
    );

    // 3. Subsequent pure translation without state mutation -> 0 additional redraws!
    unsafe {
        SetWindowPos(
            target.hwnd,
            HWND::default(),
            215,
            180,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        )
        .expect("translate 3");
    }
    pump_messages();
    toolbar
        .on_target_location_changed(&mut d2d, target.id(), &config, &registry)
        .expect("location changed pure translation 3");
    assert_eq!(
        (
            toolbar.capsule_redraw_count(),
            toolbar.subpanel_redraw_count()
        ),
        (redraws_initial.0 + 1, redraws_initial.1 + 1)
    );

    // 4. Explicit OverlayFeatureFlags mutation via on_target_location_changed_with_flags -> invalidates capsule cache!
    let updated_flags = OverlayFeatureFlags {
        pip_active: false,
        ..active_flags
    };
    toolbar
        .on_target_location_changed_with_flags(
            &mut d2d,
            target.id(),
            &config,
            &registry,
            updated_flags,
        )
        .expect("location changed with updated OverlayFeatureFlags");
    assert_eq!(
        toolbar.capsule_redraw_count(),
        redraws_initial.0 + 2,
        "changing active OverlayFeatureFlags must redraw main capsule on location change"
    );

    let _ = registry.restore_window(target.id());
    toolbar.shutdown_all();
}

#[test]
fn opacity_slider_drag_survives_mouse_leave_and_clears_on_capture_lost() {
    let _guard = TOOLBAR_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    ensure_dpi_aware();

    let target = TestTargetWindow::create(
        RectI32::new(180, 140, 800, 540),
        "LumaPane Slider Capture Target",
        false,
    );
    let mut d2d = D2dContext::new().expect("D2dContext");
    let registry = WindowStateRegistry::with_in_memory_ledger();
    let mut config = AppConfig::default();
    config.hover_toolbar.trigger_mode = ToolbarTriggerMode::CenterArrow;
    config.hover_toolbar.hover_delay_ms = 50;

    let mut toolbar = HoverToolbarOverlay::new();
    let trigger = compute_trigger_hotzone(target.id(), ToolbarTriggerMode::CenterArrow)
        .expect("trigger hotzone");
    let tc = rect_center(trigger);

    expand_via_cue_click(
        &mut toolbar,
        &mut d2d,
        0,
        tc,
        Some(target.id()),
        &config,
        &registry,
        |_| OverlayFeatureFlags::default(),
    );

    let op_btn = toolbar
        .button_screen_rect(ToolbarButtonId::Opacity)
        .expect("opacity button");
    let op_center = rect_center(op_btn);
    toolbar
        .tick_with_cursor(
            &mut d2d,
            80,
            op_center,
            Some(target.id()),
            false,
            &config,
            &registry,
            |_| OverlayFeatureFlags::default(),
        )
        .expect("open opacity subpanel");

    let sub_hwnd = hwnd_from_id(toolbar.subpanel_hwnd().expect("subpanel hwnd"));
    let sub_rect = toolbar.subpanel_screen_rect().expect("subpanel rect");
    let track_rect = toolbar
        .subpanel_slider_track_screen_rect()
        .expect("slider track");
    let start_client_x = (track_rect.left + track_rect.width() / 2 - sub_rect.left) as i16;
    let start_client_y = (track_rect.top + track_rect.height() / 2 - sub_rect.top) as i16;

    // Press slider, emit WM_MOUSELEAVE (cursor drifts vertically outside subpanel), then drag left!
    unsafe {
        let _ = SendMessageW(
            sub_hwnd,
            WM_LBUTTONDOWN,
            WPARAM(0),
            pack_signed_lparam_xy(start_client_x, start_client_y),
        );
        let _ = SendMessageW(sub_hwnd, WM_MOUSELEAVE, WPARAM(0), LPARAM(0));
        let _ = SendMessageW(
            sub_hwnd,
            WM_MOUSEMOVE,
            WPARAM(0),
            pack_signed_lparam_xy(0, start_client_y + 40),
        );
    }

    let cmds = toolbar
        .tick_with_cursor(
            &mut d2d,
            100,
            (sub_rect.left, sub_rect.bottom + 40),
            Some(target.id()),
            false,
            &config,
            &registry,
            |_| OverlayFeatureFlags::default(),
        )
        .expect("drag across leave");
    assert!(
        cmds.iter().any(|c| matches!(
            c,
            ToolbarCommand::Window {
                action: WindowAction::SetOpacityAlpha(a),
                ..
            } if alpha_to_percent(*a) == 3
        )),
        "slider drag must survive WM_MOUSELEAVE and clamp cleanly to 3%, got {cmds:?}"
    );

    // WM_CAPTURECHANGED clears active drag so later MouseMove emits nothing.
    unsafe {
        let _ = SendMessageW(sub_hwnd, WM_CAPTURECHANGED, WPARAM(0), LPARAM(0));
        let _ = SendMessageW(
            sub_hwnd,
            WM_MOUSEMOVE,
            WPARAM(0),
            pack_signed_lparam_xy(
                (track_rect.right - sub_rect.left) as i16,
                start_client_y,
            ),
        );
    }
    let after_lost = toolbar
        .tick_with_cursor(
            &mut d2d,
            120,
            op_center,
            Some(target.id()),
            false,
            &config,
            &registry,
            |_| OverlayFeatureFlags::default(),
        )
        .expect("after capture lost");
    assert!(
        after_lost.is_empty(),
        "slider drag must stop after WM_CAPTURECHANGED, got {after_lost:?}"
    );

    toolbar.shutdown_all();
}

#[test]
fn subpanel_override_flags_prevent_50ms_snapback_before_config_roundtrip() {
    let registry = WindowStateRegistry::with_in_memory_ledger();
    let config = AppConfig::default();
    let fake_hwnd = HwndId::from_raw(0x1234);

    let flags = OverlayFeatureFlags {
        pip_hide_original_override: Some(false),
        paper_warmth_override: Some(77),
        acrylic_opacity_override: Some(64),
        spotlight_scope_override: Some(SpotlightScope::Desktop),
        spotlight_shape_override: Some(SpotlightShape::ReadingRuler),
        spotlight_radius_override: Some(240),
        spotlight_dim_opacity_override: Some(78),
        ..OverlayFeatureFlags::default()
    };
    let state = ToolbarTargetState::from_registry_and_overlays(fake_hwnd, &config, &registry, flags);
    assert!(
        !state.pip_hide_original,
        "pip_hide_original_override must take precedence over stale config.pip.hide_original_window"
    );
    assert_eq!(state.paper_warmth, 77);
    assert_eq!(state.acrylic_opacity_percent, 64);
    assert_eq!(state.spotlight_scope, SpotlightScope::Desktop);
    assert_eq!(state.spotlight_shape, SpotlightShape::ReadingRuler);
    assert_eq!(state.spotlight_circle_radius_px, 240);
    assert_eq!(state.spotlight_dim_opacity_percent, 78);

    // Out-of-range overrides clamp strictly to valid ranges.
    let extreme_low = ToolbarTargetState::from_registry_and_overlays(
        fake_hwnd,
        &config,
        &registry,
        OverlayFeatureFlags {
            paper_warmth_override: Some(0),
            acrylic_opacity_override: Some(10),
            spotlight_radius_override: Some(5),
            spotlight_dim_opacity_override: Some(5),
            ..OverlayFeatureFlags::default()
        },
    );
    let extreme_high = ToolbarTargetState::from_registry_and_overlays(
        fake_hwnd,
        &config,
        &registry,
        OverlayFeatureFlags {
            paper_warmth_override: Some(250),
            acrylic_opacity_override: Some(100),
            spotlight_radius_override: Some(999),
            spotlight_dim_opacity_override: Some(100),
            ..OverlayFeatureFlags::default()
        },
    );
    assert_eq!(extreme_low.paper_warmth, PAPER_WARMTH_MIN);
    assert_eq!(extreme_low.acrylic_opacity_percent, ACRYLIC_OPACITY_MIN_PERCENT);
    assert_eq!(
        extreme_low.spotlight_circle_radius_px,
        SPOTLIGHT_CIRCLE_RADIUS_MIN_PX
    );
    assert_eq!(
        extreme_low.spotlight_dim_opacity_percent,
        SPOTLIGHT_DIM_OPACITY_MIN_PERCENT
    );

    assert_eq!(extreme_high.paper_warmth, PAPER_WARMTH_MAX);
    assert_eq!(extreme_high.acrylic_opacity_percent, ACRYLIC_OPACITY_MAX_PERCENT);
    assert_eq!(
        extreme_high.spotlight_circle_radius_px,
        SPOTLIGHT_CIRCLE_RADIUS_MAX_PX
    );
    assert_eq!(
        extreme_high.spotlight_dim_opacity_percent,
        SPOTLIGHT_DIM_OPACITY_MAX_PERCENT
    );
}

#[test]
fn hover_toolbar_triggers_on_unfocused_visible_window_under_cursor() {
    let _guard = TOOLBAR_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    ensure_dpi_aware();

    let fg_target =
        TestTargetWindow::create(RectI32::new(60, 80, 420, 380), "Foreground Target", true);
    let unfocused_target = TestTargetWindow::create(
        RectI32::new(480, 120, 960, 460),
        "Unfocused Hover Target",
        false,
    );
    // Keep unfocused_target above unrelated desktop windows without stealing foreground focus.
    unsafe {
        let _ = SetWindowPos(
            unfocused_target.hwnd,
            windows::Win32::UI::WindowsAndMessaging::HWND_TOPMOST,
            0,
            0,
            0,
            0,
            windows::Win32::UI::WindowsAndMessaging::SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
    pump_messages();

    let fg_before = unsafe { GetForegroundWindow() };
    let mut d2d = D2dContext::new().expect("D2dContext::new");
    let registry = WindowStateRegistry::with_in_memory_ledger();
    let mut toolbar = HoverToolbarOverlay::new();
    let mut config = AppConfig::default();
    config.hover_toolbar.hover_delay_ms = 0;
    config.hover_toolbar.trigger_mode = ToolbarTriggerMode::CenterArrow;

    let unfocused_hotzone =
        compute_trigger_hotzone(unfocused_target.id(), ToolbarTriggerMode::CenterArrow)
            .expect("unfocused hotzone");
    let trigger_pt = rect_center(unfocused_hotzone);

    expand_via_cue_click(
        &mut toolbar,
        &mut d2d,
        100,
        trigger_pt,
        Some(fg_target.id()),
        &config,
        &registry,
        |_| OverlayFeatureFlags::default(),
    );

    assert!(
        toolbar.is_expanded(),
        "toolbar should expand when clicking the pull-down cue on an unfocused visible window"
    );
    assert_eq!(toolbar.active_target_hwnd(), Some(unfocused_target.id()));
    assert_eq!(
        unsafe { GetForegroundWindow() },
        fg_before,
        "expanding toolbar on unfocused window must never steal foreground focus"
    );

    toolbar.shutdown_all();
}

#[test]
fn center_arrow_shows_collapsed_indicator_before_expand_and_positions_capsule_below_titlebar() {
    let _guard = TOOLBAR_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    ensure_dpi_aware();

    let target = TestTargetWindow::create(
        RectI32::new(140, 120, 1040, 560),
        "CenterArrow Adaptive Central Band Target",
        false,
    );
    let bounds = get_extended_frame_bounds(target.id()).expect("bounds");
    let dpi = get_dpi_for_hwnd(target.id());

    let mut d2d = D2dContext::new().expect("D2dContext::new");
    let registry = WindowStateRegistry::with_in_memory_ledger();
    let mut toolbar = HoverToolbarOverlay::new();
    let mut config = AppConfig::default();
    config.hover_toolbar.trigger_mode = ToolbarTriggerMode::CenterArrow;
    config.hover_toolbar.hover_delay_ms = 180;

    let hotzone =
        compute_trigger_hotzone(target.id(), ToolbarTriggerMode::CenterArrow).expect("hotzone");
    let window_cx = bounds.left + bounds.width() / 2;
    assert!(
        hotzone.width() >= bounds.width() * 35 / 100,
        "CenterArrow band width ({}) should scale proportionally with window width ({})",
        hotzone.width(),
        bounds.width()
    );

    // 1) Hovering far-left outside the adaptive central band must NOT trigger CenterArrow.
    let far_left_pt = (bounds.left + scale_dip_to_px(24.0, dpi), bounds.top + 2);
    assert!(!hotzone.contains_point(far_left_pt.0, far_left_pt.1));
    toolbar
        .tick_with_cursor(
            &mut d2d,
            50,
            far_left_pt,
            Some(target.id()),
            false,
            &config,
            &registry,
            |_| OverlayFeatureFlags::default(),
        )
        .expect("far left tick");
    assert!(!toolbar.is_clickable_cue_visible());
    assert!(!toolbar.is_expanded());

    // 2) Hovering off-center inside the adaptive central band immediately shows clickable cue
    //    (with IDC_HAND cursor) and does NOT auto-expand even past hoverDelayMs.
    let left_of_center_pt = (hotzone.left + scale_dip_to_px(32.0, dpi), bounds.top - 2);
    assert!(hotzone.contains_point(left_of_center_pt.0, left_of_center_pt.1));
    toolbar
        .tick_with_cursor(
            &mut d2d,
            100,
            left_of_center_pt,
            Some(target.id()),
            false,
            &config,
            &registry,
            |_| OverlayFeatureFlags::default(),
        )
        .expect("center band hover");
    assert!(toolbar.is_clickable_cue_visible());
    assert!(!toolbar.is_expanded());
    assert_eq!(toolbar.cue_cursor_kind(), Some(OverlayCursorKind::Hand));

    // Even after 300ms (>= 180ms), hovering alone does not auto-expand; it awaits a click.
    toolbar
        .tick_with_cursor(
            &mut d2d,
            400,
            left_of_center_pt,
            Some(target.id()),
            false,
            &config,
            &registry,
            |_| OverlayFeatureFlags::default(),
        )
        .expect("center band dwell");
    assert!(toolbar.is_clickable_cue_visible());
    assert!(!toolbar.is_expanded());

    // 3) Gliding smoothly rightward inside the adaptive central band moves the cue off-center.
    let right_of_center_pt = (hotzone.right - scale_dip_to_px(32.0, dpi), bounds.top - 2);
    toolbar
        .tick_with_cursor(
            &mut d2d,
            550,
            right_of_center_pt,
            Some(target.id()),
            false,
            &config,
            &registry,
            |_| OverlayFeatureFlags::default(),
        )
        .expect("glide inside central band");
    let cue_rect = toolbar
        .collapsed_indicator_screen_rect()
        .expect("clickable cue inside central band");
    let cue_cx = cue_rect.left + cue_rect.width() / 2;
    assert!(
        cue_cx > window_cx + scale_dip_to_px(50.0, dpi),
        "CenterArrow cue ({cue_cx}) should follow hovered right-of-center spot inside adaptive band instead of locking to center ({window_cx})"
    );

    // 4) Clicking the cue expands the full toolbar directly beneath the clicked cue position.
    let cue_hwnd = hwnd_from_id(toolbar.cue_hwnd().expect("cue hwnd"));
    send_left_click_client(cue_hwnd, cue_rect.width() / 2, cue_rect.height() / 2);
    toolbar
        .tick_with_cursor(
            &mut d2d,
            580,
            rect_center(cue_rect),
            Some(target.id()),
            false,
            &config,
            &registry,
            |_| OverlayFeatureFlags::default(),
        )
        .expect("click cue to expand");
    assert!(toolbar.is_expanded());
    assert_eq!(toolbar.collapsed_indicator_screen_rect(), None);

    let capsule = toolbar.capsule_screen_rect().expect("capsule rect");
    let capsule_cx = capsule.left + capsule.width() / 2;
    assert!(
        capsule.top >= cue_rect.bottom,
        "CenterArrow expanded capsule top ({}) must appear beneath clicked cue bottom ({})",
        capsule.top,
        cue_rect.bottom
    );
    assert!(
        capsule_cx > window_cx + scale_dip_to_px(40.0, dpi),
        "CenterArrow expanded capsule ({capsule_cx}) must align with clicked spot rather than locking to center ({window_cx})"
    );

    toolbar.shutdown_all();
}

#[test]
fn minimize_mode_positions_capsule_below_caption_buttons_without_overlap() {
    let _guard = TOOLBAR_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    ensure_dpi_aware();

    let target = TestTargetWindow::create(
        RectI32::new(160, 120, 760, 520),
        "MinimizeButton Non-Overlap Target",
        false,
    );
    let mut d2d = D2dContext::new().expect("D2dContext::new");
    let registry = WindowStateRegistry::with_in_memory_ledger();
    let mut toolbar = HoverToolbarOverlay::new();
    let mut config = AppConfig::default();
    config.hover_toolbar.trigger_mode = ToolbarTriggerMode::MinimizeButton;
    config.hover_toolbar.hover_delay_ms = 0;

    let min_zone =
        compute_trigger_hotzone(target.id(), ToolbarTriggerMode::MinimizeButton).expect("min zone");
    toolbar
        .tick_with_cursor(
            &mut d2d,
            100,
            rect_center(min_zone),
            Some(target.id()),
            false,
            &config,
            &registry,
            |_| OverlayFeatureFlags::default(),
        )
        .expect("expand minimize mode");

    assert!(toolbar.is_expanded());
    let capsule = toolbar.capsule_screen_rect().expect("capsule rect");
    assert!(
        capsule.top >= min_zone.bottom,
        "MinimizeButton capsule top ({}) must sit below caption minimize zone bottom ({}) without overlapping caption buttons",
        capsule.top,
        min_zone.bottom
    );

    toolbar.shutdown_all();
}

#[test]
fn hovering_toolbar_button_displays_chinese_tooltip_after_delay() {
    let _guard = TOOLBAR_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    ensure_dpi_aware();

    let target = TestTargetWindow::create(
        RectI32::new(160, 120, 760, 520),
        "Tooltip Hover Target",
        false,
    );
    let mut d2d = D2dContext::new().expect("D2dContext::new");
    let registry = WindowStateRegistry::with_in_memory_ledger();
    let mut toolbar = HoverToolbarOverlay::new();
    let mut config = AppConfig::default();
    config.hover_toolbar.trigger_mode = ToolbarTriggerMode::CenterArrow;
    config.hover_toolbar.hover_delay_ms = 0;

    let hotzone =
        compute_trigger_hotzone(target.id(), ToolbarTriggerMode::CenterArrow).expect("hotzone");
    expand_via_cue_click(
        &mut toolbar,
        &mut d2d,
        100,
        rect_center(hotzone),
        Some(target.id()),
        &config,
        &registry,
        |_| OverlayFeatureFlags::default(),
    );

    let topmost_btn = toolbar
        .button_screen_rect(ToolbarButtonId::Topmost)
        .expect("topmost button");
    let btn_pt = rect_center(topmost_btn);

    // At t=200 (0ms on button) -> tooltip not visible yet.
    toolbar
        .tick_with_cursor(
            &mut d2d,
            200,
            btn_pt,
            Some(target.id()),
            false,
            &config,
            &registry,
            |_| OverlayFeatureFlags::default(),
        )
        .expect("hover start");
    assert_eq!(toolbar.active_tooltip_text(), None);

    // At t=500 (300ms >= 260ms delay) -> Chinese tooltip is visible.
    toolbar
        .tick_with_cursor(
            &mut d2d,
            500,
            btn_pt,
            Some(target.id()),
            false,
            &config,
            &registry,
            |_| OverlayFeatureFlags::default(),
        )
        .expect("hover after delay");
    assert_eq!(toolbar.active_tooltip_text(), Some("置顶窗口"));
    assert!(toolbar.tooltip_screen_rect().is_some());

    // Moving cursor off the button hides tooltip immediately.
    toolbar
        .tick_with_cursor(
            &mut d2d,
            550,
            rect_center(hotzone),
            Some(target.id()),
            false,
            &config,
            &registry,
            |_| OverlayFeatureFlags::default(),
        )
        .expect("hover leave button");
    assert_eq!(toolbar.active_tooltip_text(), None);

    toolbar.shutdown_all();
}

#[test]
fn top_edge_click_default_mode_triggers_across_top_edge_and_resize_border_with_hand_cursor_and_click_expand() {
    let _guard = TOOLBAR_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    ensure_dpi_aware();

    let target = TestTargetWindow::create(
        RectI32::new(140, 120, 860, 560),
        "TopEdgeClick Default Target",
        false,
    );
    let bounds = get_extended_frame_bounds(target.id()).expect("bounds");
    let dpi = get_dpi_for_hwnd(target.id());

    let config = AppConfig::default();
    assert_eq!(
        config.hover_toolbar.trigger_mode,
        ToolbarTriggerMode::TopEdgeClick,
        "TopEdgeClick must be the default trigger mode"
    );

    let hotzone =
        compute_trigger_hotzone(target.id(), ToolbarTriggerMode::TopEdgeClick).expect("hotzone");
    assert!(
        hotzone.top <= bounds.top - scale_dip_to_px(TOP_EDGE_OUTER_RESIZE_DIP, dpi).max(6),
        "TopEdgeClick hotzone must cover top resize border above bounds.top"
    );
    assert!(
        hotzone.width() > scale_dip_to_px(240.0, dpi),
        "TopEdgeClick hotzone must span broadly across the top edge, got width={}",
        hotzone.width()
    );

    let mut d2d = D2dContext::new().expect("D2dContext::new");
    let registry = WindowStateRegistry::with_in_memory_ledger();
    let mut toolbar = HoverToolbarOverlay::new();

    // Hover off-center on the LEFT side right on the outer top resize border (bounds.top - 4).
    let left_resize_pt = (hotzone.left + scale_dip_to_px(40.0, dpi), bounds.top - 4);
    assert!(hotzone.contains_point(left_resize_pt.0, left_resize_pt.1));

    // TopEdgeClick reveals the clickable pull-down cue immediately (0ms delay) and activates
    // 60 FPS high-frequency gliding while leaving the 3px top resize line unobstructed.
    toolbar
        .tick_with_cursor(
            &mut d2d,
            100,
            left_resize_pt,
            Some(target.id()),
            false,
            &config,
            &registry,
            |_| OverlayFeatureFlags::default(),
        )
        .expect("immediate reveal clickable cue");
    assert!(toolbar.is_clickable_cue_visible());
    assert!(toolbar.needs_high_freq_tick());
    assert!(!toolbar.is_expanded());
    assert_eq!(toolbar.cue_target_hwnd(), Some(target.id()));
    assert_eq!(toolbar.cue_cursor_kind(), Some(OverlayCursorKind::Hand));

    let cue_rect = toolbar
        .collapsed_indicator_screen_rect()
        .expect("clickable cue rect");
    assert!(
        cue_rect.top >= bounds.top + scale_dip_to_px(3.0, dpi).max(3),
        "floating-window pull-down cue top ({}) must leave >= 3px top resize clearance below bounds.top ({})",
        cue_rect.top,
        bounds.top
    );
    let cue_cx = cue_rect.left + cue_rect.width() / 2;
    let window_cx = bounds.left + bounds.width() / 2;
    assert!(
        (cue_cx - left_resize_pt.0).abs() <= scale_dip_to_px(24.0, dpi),
        "cue center ({cue_cx}) should follow hovered left X ({}) instead of staying centered ({window_cx})",
        left_resize_pt.0
    );
    assert!(
        cue_cx < window_cx - scale_dip_to_px(80.0, dpi),
        "cue center ({cue_cx}) must be clearly off-center to the left of window center ({window_cx})"
    );

    // Slide smoothly rightward at 16ms intervals -> cue glides continuously without collapsing.
    let right_slide_x = hotzone.right - scale_dip_to_px(48.0, dpi);
    let mut prev_cx = cue_cx;
    for step in 1..=8 {
        toolbar
            .tick_with_cursor(
                &mut d2d,
                100 + step * 16,
                (right_slide_x, bounds.top - 2),
                Some(target.id()),
                false,
                &config,
                &registry,
                |_| OverlayFeatureFlags::default(),
            )
            .expect("smooth glide step");
        assert!(
            toolbar.is_clickable_cue_visible(),
            "cue must stay continuously visible while gliding horizontally along top edge"
        );
        let cur_rect = toolbar
            .collapsed_indicator_screen_rect()
            .expect("gliding cue rect");
        let cur_cx = cur_rect.left + cur_rect.width() / 2;
        assert!(
            cur_cx >= prev_cx,
            "cue X must advance monotonically rightward ({cur_cx} >= {prev_cx})"
        );
        prev_cx = cur_cx;
    }
    assert!(
        (prev_cx - right_slide_x).abs() <= scale_dip_to_px(10.0, dpi),
        "after smooth 60 FPS gliding, cue center ({prev_cx}) should converge smoothly to cursor X ({right_slide_x})"
    );

    // Glide back to the left side to test clicking and off-center capsule alignment.
    toolbar
        .tick_with_cursor(
            &mut d2d,
            400,
            left_resize_pt,
            Some(target.id()),
            false,
            &config,
            &registry,
            |_| OverlayFeatureFlags::default(),
        )
        .expect("snap back left");
    let cue_rect = toolbar
        .collapsed_indicator_screen_rect()
        .expect("left cue rect");

    // Verify cue window is interactive (non-click-through), non-activating, and returns Hand cursor.
    let cue_hwnd = hwnd_from_id(toolbar.cue_hwnd().expect("cue hwnd"));
    let cue_ex = unsafe { GetWindowLongPtrW(cue_hwnd, GWL_EXSTYLE) } as u32;
    assert_ne!(cue_ex & WS_EX_NOACTIVATE.0, 0);
    assert_ne!(cue_ex & WS_EX_TOOLWINDOW.0, 0);
    assert_ne!(cue_ex & WS_EX_LAYERED.0, 0);
    assert_ne!(cue_ex & WS_EX_TOPMOST.0, 0);
    assert_eq!(
        cue_ex & WS_EX_TRANSPARENT.0,
        0,
        "TopEdgeClick pull-down cue must be clickable (non-WS_EX_TRANSPARENT)"
    );
    let ma = unsafe { SendMessageW(cue_hwnd, WM_MOUSEACTIVATE, WPARAM(0), LPARAM(0)) };
    assert_eq!(ma.0, MA_NOACTIVATE as isize);
    let set_cursor_res = unsafe {
        SendMessageW(
            cue_hwnd,
            WM_SETCURSOR,
            WPARAM(cue_hwnd.0 as usize),
            LPARAM(HTCLIENT as isize),
        )
    };
    assert_eq!(
        set_cursor_res.0, 1,
        "WM_SETCURSOR on clickable cue must handle HTCLIENT with IDC_HAND"
    );

    // Click the pull-down cue -> expands the full toolbar directly beneath the clicked cue without stealing focus.
    let fg_before = unsafe { GetForegroundWindow() };
    send_left_click_client(cue_hwnd, cue_rect.width() / 2, cue_rect.height() / 2);
    toolbar
        .tick_with_cursor(
            &mut d2d,
            370,
            rect_center(cue_rect),
            Some(target.id()),
            false,
            &config,
            &registry,
            |_| OverlayFeatureFlags::default(),
        )
        .expect("click cue to expand");

    assert!(toolbar.is_expanded());
    assert!(!toolbar.is_clickable_cue_visible());
    assert_eq!(toolbar.active_target_hwnd(), Some(target.id()));
    assert_eq!(
        unsafe { GetForegroundWindow() },
        fg_before,
        "clicking pull-down cue must never steal foreground focus"
    );

    let capsule = toolbar.capsule_screen_rect().expect("expanded capsule");
    let capsule_cx = capsule.left + capsule.width() / 2;
    assert!(
        capsule.top >= cue_rect.bottom,
        "expanded capsule top ({}) must appear beneath clicked cue bottom ({})",
        capsule.top,
        cue_rect.bottom
    );
    assert!(
        capsule_cx < window_cx - scale_dip_to_px(40.0, dpi),
        "expanded capsule ({capsule_cx}) must follow clicked left cue position instead of centering at {window_cx}"
    );

    // Move away past grace period -> collapses cleanly.
    toolbar
        .tick_with_cursor(
            &mut d2d,
            500,
            (bounds.left + 20, bounds.bottom - 20),
            Some(target.id()),
            false,
            &config,
            &registry,
            |_| OverlayFeatureFlags::default(),
        )
        .expect("leave start");
    toolbar
        .tick_with_cursor(
            &mut d2d,
            500 + TOOLBAR_GRACE_PERIOD_MS + 20,
            (bounds.left + 20, bounds.bottom - 20),
            Some(target.id()),
            false,
            &config,
            &registry,
            |_| OverlayFeatureFlags::default(),
        )
        .expect("collapse past grace");
    assert!(!toolbar.is_expanded());

    toolbar.shutdown_all();
}

#[test]
fn top_edge_click_suppresses_cue_while_resizing_and_probes_unfocused_window_under_topmost_border() {
    let _guard = TOOLBAR_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    ensure_dpi_aware();

    let target = TestTargetWindow::create_with_ex_style(
        RectI32::new(180, 140, 820, 520),
        "Resize & Border Probe Target",
        false,
        WS_EX_TOPMOST,
    );
    let bounds = get_extended_frame_bounds(target.id()).expect("bounds");
    let dpi = get_dpi_for_hwnd(target.id());
    let hotzone =
        compute_trigger_hotzone(target.id(), ToolbarTriggerMode::TopEdgeClick).expect("hotzone");

    let mut d2d = D2dContext::new().expect("D2dContext::new");
    let registry = WindowStateRegistry::with_in_memory_ledger();
    let mut borders = BorderOverlayManager::new();
    let mut config = AppConfig::default();
    config.hover_toolbar.hover_delay_ms = 0;

    // Mount a live TopmostBorder around the target window right along its top edge.
    borders
        .sync_window_border(&mut d2d, target.id(), true, &config.topmost)
        .expect("show topmost border");

    let mut toolbar = HoverToolbarOverlay::new();
    let resize_edge_pt = (hotzone.right - scale_dip_to_px(32.0, dpi), bounds.top - 2);
    assert!(hotzone.contains_point(resize_edge_pt.0, resize_edge_pt.1));

    // Holding left mouse button (actively dragging/resizing) must suppress the pull-down cue.
    toolbar
        .tick_with_cursor_and_buttons(
            &mut d2d,
            100,
            resize_edge_pt,
            true,
            None,
            false,
            &config,
            &registry,
            |_| OverlayFeatureFlags::default(),
        )
        .expect("suppressed while dragging");
    assert!(!toolbar.is_clickable_cue_visible());
    assert!(!toolbar.is_expanded());

    // Releasing mouse button on the outer top resize border (with foreground_hwnd = None and
    // LumaPane.TopmostBorder present) must still probe the target window via Z-order and show cue.
    toolbar
        .tick_with_cursor_and_buttons(
            &mut d2d,
            160,
            resize_edge_pt,
            false,
            None,
            false,
            &config,
            &registry,
            |_| OverlayFeatureFlags::default(),
        )
        .expect("probe unfocused resize edge");
    assert!(
        toolbar.is_clickable_cue_visible(),
        "Z-order top-edge probe must detect unfocused topmost target on outer top resize border even with TopmostBorder"
    );
    assert_eq!(toolbar.cue_target_hwnd(), Some(target.id()));

    borders.shutdown_all();
    toolbar.shutdown_all();
}

fn is_hwnd_strictly_above(upper: HWND, lower: HWND) -> bool {
    let mut cur = lower;
    for _ in 0..128 {
        cur = match unsafe { GetWindow(cur, GW_HWNDPREV) } {
            Ok(prev) if !prev.0.is_null() => prev,
            _ => return false,
        };
        if cur == upper {
            return true;
        }
    }
    false
}

#[test]
fn pinned_topmost_target_keeps_pull_down_cue_toolbar_and_subpanel_strictly_above_target() {
    let _guard = TOOLBAR_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    ensure_dpi_aware();

    let initial_target = TestTargetWindow::create(
        RectI32::new(140, 120, 740, 500),
        "Initial Non-Topmost Target",
        false,
    );
    let mut d2d = D2dContext::new().expect("D2dContext::new");
    let registry = WindowStateRegistry::with_in_memory_ledger();
    let config = AppConfig::default();
    let mut toolbar = HoverToolbarOverlay::new();

    // First materialize cue, main toolbar, and sub-panel HWNDs on a normal window.
    let init_zone =
        compute_trigger_hotzone(initial_target.id(), ToolbarTriggerMode::TopEdgeClick).expect("hz");
    let init_pt = rect_center(init_zone);
    toolbar
        .tick_with_cursor(
            &mut d2d,
            100,
            init_pt,
            Some(initial_target.id()),
            false,
            &config,
            &registry,
            |_| OverlayFeatureFlags::default(),
        )
        .expect("materialize cue");
    let cue_hwnd = hwnd_from_id(toolbar.cue_hwnd().expect("cue hwnd"));
    let cue_rect = toolbar.collapsed_indicator_screen_rect().expect("cue rect");
    send_left_click_client(cue_hwnd, cue_rect.width() / 2, cue_rect.height() / 2);
    toolbar
        .tick_with_cursor(
            &mut d2d,
            140,
            rect_center(cue_rect),
            Some(initial_target.id()),
            false,
            &config,
            &registry,
            |_| OverlayFeatureFlags::default(),
        )
        .expect("materialize toolbar");
    let opacity_btn = toolbar
        .button_screen_rect(ToolbarButtonId::Opacity)
        .expect("opacity btn");
    toolbar
        .tick_with_cursor(
            &mut d2d,
            180,
            rect_center(opacity_btn),
            Some(initial_target.id()),
            false,
            &config,
            &registry,
            |_| OverlayFeatureFlags::default(),
        )
        .expect("materialize subpanel");
    toolbar.hide_all().expect("hide before pinned target");

    // Now create a pinned WS_EX_TOPMOST target AFTER the overlay HWNDs already exist so the
    // pinned target initially sits strictly ABOVE the previously created overlay HWNDs.
    let pinned_target = TestTargetWindow::create_with_ex_style(
        RectI32::new(200, 150, 860, 560),
        "Pinned Topmost Target",
        false,
        WS_EX_TOPMOST,
    );
    let pinned_zone =
        compute_trigger_hotzone(pinned_target.id(), ToolbarTriggerMode::TopEdgeClick).expect("hz");
    let pinned_pt = rect_center(pinned_zone);

    // 1) Hover pinned target -> pull-down cue must raise strictly ABOVE pinned_target.
    toolbar
        .tick_with_cursor(
            &mut d2d,
            300,
            pinned_pt,
            Some(pinned_target.id()),
            false,
            &config,
            &registry,
            |_| OverlayFeatureFlags::default(),
        )
        .expect("show cue on pinned target");
    assert!(toolbar.is_clickable_cue_visible());
    let cue_hwnd = hwnd_from_id(toolbar.cue_hwnd().expect("cue hwnd"));
    assert!(
        is_hwnd_strictly_above(cue_hwnd, pinned_target.hwnd),
        "HoverToolbarCue must stay strictly above pinned WS_EX_TOPMOST target window"
    );

    // 2) Click cue -> expanded toolbar must raise strictly ABOVE pinned_target.
    let pinned_cue_rect = toolbar
        .collapsed_indicator_screen_rect()
        .expect("pinned cue rect");
    send_left_click_client(
        cue_hwnd,
        pinned_cue_rect.width() / 2,
        pinned_cue_rect.height() / 2,
    );
    toolbar
        .tick_with_cursor(
            &mut d2d,
            340,
            rect_center(pinned_cue_rect),
            Some(pinned_target.id()),
            false,
            &config,
            &registry,
            |_| OverlayFeatureFlags::default(),
        )
        .expect("expand toolbar on pinned target");
    assert!(toolbar.is_expanded());
    let tb_hwnd = hwnd_from_id(toolbar.toolbar_hwnd().expect("toolbar hwnd"));
    assert!(
        is_hwnd_strictly_above(tb_hwnd, pinned_target.hwnd),
        "HoverToolbar capsule must stay strictly above pinned WS_EX_TOPMOST target window"
    );

    // 3) Hover Opacity button -> secondary sub-panel must raise strictly ABOVE pinned_target.
    let pinned_opacity = toolbar
        .button_screen_rect(ToolbarButtonId::Opacity)
        .expect("pinned opacity btn");
    toolbar
        .tick_with_cursor(
            &mut d2d,
            380,
            rect_center(pinned_opacity),
            Some(pinned_target.id()),
            false,
            &config,
            &registry,
            |_| OverlayFeatureFlags::default(),
        )
        .expect("open subpanel on pinned target");
    let sub_hwnd = hwnd_from_id(toolbar.subpanel_hwnd().expect("subpanel hwnd"));
    assert!(
        is_hwnd_strictly_above(sub_hwnd, pinned_target.hwnd),
        "HoverToolbarSubPanel must stay strictly above pinned WS_EX_TOPMOST target window"
    );

    toolbar.shutdown_all();
}

#[test]
fn topmost_tool_window_and_layered_sticker_block_underlying_foreground_toolbar_trigger() {
    let _guard = TOOLBAR_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    ensure_dpi_aware();

    let underlying_fg = TestTargetWindow::create(
        RectI32::new(140, 140, 900, 620),
        "Underlying Foreground Target",
        true,
    );
    let fg_zone =
        compute_trigger_hotzone(underlying_fg.id(), ToolbarTriggerMode::TopEdgeClick).expect("hz");

    // Simulate a topmost screenshot sticker (WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED)
    // straddling the center portion of the underlying foreground window's top edge.
    let sticker_left = (fg_zone.left + fg_zone.right) / 2 - 170;
    let sticker = TestTargetWindow::create_with_styles(
        RectI32::new(
            sticker_left,
            fg_zone.top - 16,
            sticker_left + 343,
            fg_zone.top + 29,
        ),
        "Topmost Pinned Sticker",
        false,
        WS_POPUP,
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_NOACTIVATE,
        None,
    );
    let sticker_bounds = get_extended_frame_bounds(sticker.id()).expect("sticker bounds");

    let mut d2d = D2dContext::new().expect("D2dContext::new");
    let registry = WindowStateRegistry::with_in_memory_ledger();
    let config = AppConfig::default();
    let mut toolbar = HoverToolbarOverlay::new();

    // 1) Hovering inside the sticker over the occluded portion of underlying_fg's top edge
    //    must NOT trigger the sticker itself and must NOT bleed through to underlying_fg.
    let occluded_pt = (
        (sticker_bounds.left + sticker_bounds.right) / 2,
        (fg_zone.top + fg_zone.bottom) / 2,
    );
    assert!(sticker_bounds.contains_point(occluded_pt.0, occluded_pt.1));
    assert!(fg_zone.contains_point(occluded_pt.0, occluded_pt.1));

    toolbar
        .tick_with_cursor(
            &mut d2d,
            100,
            occluded_pt,
            Some(underlying_fg.id()),
            false,
            &config,
            &registry,
            |_| OverlayFeatureFlags::default(),
        )
        .expect("tick on occluded sticker area");
    assert!(
        !toolbar.is_clickable_cue_visible(),
        "pull-down cue must NOT bleed through a topmost opaque sticker onto underlying foreground window"
    );
    assert!(!toolbar.is_expanded());

    // 2) Hovering the unoccluded left portion of underlying_fg's top edge shows the cue normally.
    let unoccluded_pt = (fg_zone.left + 24, (fg_zone.top + fg_zone.bottom) / 2);
    assert!(!sticker_bounds.contains_point(unoccluded_pt.0, unoccluded_pt.1));
    assert!(fg_zone.contains_point(unoccluded_pt.0, unoccluded_pt.1));

    toolbar
        .tick_with_cursor(
            &mut d2d,
            150,
            unoccluded_pt,
            Some(underlying_fg.id()),
            false,
            &config,
            &registry,
            |_| OverlayFeatureFlags::default(),
        )
        .expect("tick on unoccluded top edge");
    assert!(toolbar.is_clickable_cue_visible());
    assert_eq!(toolbar.cue_target_hwnd(), Some(underlying_fg.id()));

    // 3) Gliding horizontally from the unoccluded top edge directly onto the topmost sticker
    //    must collapse the cue immediately rather than sliding it onto the sticker.
    toolbar
        .tick_with_cursor(
            &mut d2d,
            190,
            occluded_pt,
            Some(underlying_fg.id()),
            false,
            &config,
            &registry,
            |_| OverlayFeatureFlags::default(),
        )
        .expect("glide onto topmost sticker");
    assert!(
        !toolbar.is_clickable_cue_visible(),
        "gliding onto an occluding topmost sticker must immediately hide the pull-down cue"
    );

    toolbar.shutdown_all();
}

#[test]
fn borderless_topmost_mini_sticker_without_toolwindow_flag_is_ignored_and_blocks_underneath() {
    let _guard = TOOLBAR_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    ensure_dpi_aware();

    let underlying_fg = TestTargetWindow::create(
        RectI32::new(160, 160, 880, 620),
        "Underlying Window Behind Frameless Sticker",
        true,
    );
    let fg_zone =
        compute_trigger_hotzone(underlying_fg.id(), ToolbarTriggerMode::TopEdgeClick).expect("hz");

    // Simulate a Qt/frameless topmost sticker that omits WS_EX_TOOLWINDOW and GW_OWNER.
    let sticker = TestTargetWindow::create_with_styles(
        RectI32::new(
            fg_zone.left + 80,
            fg_zone.top - 10,
            fg_zone.left + 80 + 343,
            fg_zone.top + 35,
        ),
        "Frameless Topmost Pin",
        false,
        WS_POPUP,
        WS_EX_TOPMOST | WS_EX_NOACTIVATE,
        None,
    );
    let sticker_bounds = get_extended_frame_bounds(sticker.id()).expect("sticker bounds");
    let sticker_top_pt = (
        (sticker_bounds.left + sticker_bounds.right) / 2,
        sticker_bounds.top + 4,
    );
    let bleed_pt = (
        (sticker_bounds.left + sticker_bounds.right) / 2,
        (fg_zone.top + fg_zone.bottom) / 2,
    );
    assert!(fg_zone.contains_point(bleed_pt.0, bleed_pt.1));

    let mut d2d = D2dContext::new().expect("D2dContext::new");
    let registry = WindowStateRegistry::with_in_memory_ledger();
    let config = AppConfig::default();
    let mut toolbar = HoverToolbarOverlay::new();

    for (now_ms, pt) in [(100, sticker_top_pt), (160, bleed_pt)] {
        toolbar
            .tick_with_cursor(
                &mut d2d,
                now_ms,
                pt,
                Some(underlying_fg.id()),
                false,
                &config,
                &registry,
                |_| OverlayFeatureFlags::default(),
            )
            .expect("tick on frameless topmost sticker");
        assert!(
            !toolbar.is_clickable_cue_visible(),
            "frameless topmost sticker must neither trigger for itself nor bleed through to underlying window"
        );
        assert!(!toolbar.is_expanded());
    }

    toolbar.shutdown_all();
}
