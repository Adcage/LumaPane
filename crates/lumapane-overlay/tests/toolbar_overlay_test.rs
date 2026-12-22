use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, Once};

use lumapane_core::{
    AppConfig, HwndId, RectI32, ToolbarButtonId, ToolbarButtonItem, ToolbarTheme,
    ToolbarTriggerMode, WindowAction,
};
use lumapane_overlay::{
    compute_trigger_hotzone, D2dContext, HoverToolbarOverlay, OverlayFeatureFlags, PipSubPanelItem,
    ToolbarCommand, ToolbarSubPanelKind, ToolbarTargetState, TOOLBAR_GRACE_PERIOD_MS,
};
use lumapane_win32::{
    alpha_to_percent, get_caption_minimize_rect, get_dpi_for_hwnd, get_extended_frame_bounds,
    get_window_class_name, hwnd_from_id, id_from_hwnd, percent_to_alpha, scale_dip_to_px,
    WindowStateRegistry,
};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetForegroundWindow,
    GetWindowLongPtrW, IsWindow, IsWindowVisible, PeekMessageW, RegisterClassW, SendMessageW,
    SetForegroundWindow, SetWindowPos, ShowWindow, TranslateMessage, UnregisterClassW, CS_HREDRAW,
    CS_VREDRAW, GWL_EXSTYLE, MA_NOACTIVATE, MSG, PM_REMOVE, SWP_NOACTIVATE, SWP_NOSIZE,
    SWP_NOZORDER, SW_SHOW, SW_SHOWNOACTIVATE, WINDOW_EX_STYLE, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_MOUSEWHEEL, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_OVERLAPPEDWINDOW,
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
            .expect("CreateWindowExW")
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
            id: ToolbarButtonId::Glass,
            visible: true,
        },
    ];
    assert!(toolbar.needs_periodic_tick(&config));

    let bounds = get_extended_frame_bounds(target.id()).expect("extended frame bounds");
    let dpi = get_dpi_for_hwnd(target.id());
    let center_hotzone =
        compute_trigger_hotzone(target.id(), ToolbarTriggerMode::CenterArrow).expect("hotzone");
    let expected_cx = bounds.left + bounds.width() / 2;
    assert_eq!(
        center_hotzone.left,
        (expected_cx - scale_dip_to_px(64.0, dpi)).max(bounds.left)
    );
    assert_eq!(
        center_hotzone.right,
        (expected_cx + scale_dip_to_px(64.0, dpi)).min(bounds.right)
    );
    assert_eq!(center_hotzone.top, bounds.top);
    assert_eq!(
        center_hotzone.bottom,
        (bounds.top + scale_dip_to_px(20.0, dpi)).min(bounds.bottom)
    );

    let trigger_pt = rect_center(center_hotzone);

    // Cursor enters trigger zone at t = 100ms -> not yet expanded.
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
    assert!(!toolbar.is_expanded());
    assert_eq!(toolbar.active_target_hwnd(), None);

    // At t = 200ms (elapsed 100ms < 180ms hoverDelayMs) -> still dwelling, not expanded.
    let cmds_200 = toolbar
        .tick_with_cursor(
            &mut d2d,
            200,
            trigger_pt,
            Some(target.id()),
            false,
            &config,
            &registry,
            |_| OverlayFeatureFlags::default(),
        )
        .expect("tick t=200");
    assert!(cmds_200.is_empty());
    assert!(!toolbar.is_expanded());

    // At t = 290ms (elapsed 190ms >= 180ms) -> expands cleanly!
    let cmds_290 = toolbar
        .tick_with_cursor(
            &mut d2d,
            290,
            trigger_pt,
            Some(target.id()),
            false,
            &config,
            &registry,
            |_| OverlayFeatureFlags::default(),
        )
        .expect("tick t=290");
    assert!(cmds_290.is_empty());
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

    // Verify custom button order (Topmost -> Opacity -> Pip -> Glass) and visible=false filtering.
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
    let r_gls = toolbar
        .button_screen_rect(ToolbarButtonId::Glass)
        .expect("Glass visible");
    assert!(r_top.right <= r_opa.left);
    assert!(r_opa.right <= r_pip.left);
    assert!(r_pip.right <= r_gls.left);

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
        ToolbarTheme::Dark,
        ToolbarTheme::Light,
        ToolbarTheme::Accent,
    ]
    .into_iter()
    .enumerate()
    {
        config.hover_toolbar.theme = theme;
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
                    dark_active: false,
                    glass_active: false,
                    anchor_active: false,
                    pip_interact: false,
                },
            )
            .expect("expand toolbar for theme");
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
        (ToolbarButtonId::Glass, WindowAction::ToggleGlass),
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
    config.hover_toolbar.hover_delay_ms = 0;
    let mut toolbar = HoverToolbarOverlay::new();

    // Pass foreground_hwnd = None because target A is WS_EX_TRANSPARENT click-through!
    let trigger_pt = rect_center(
        compute_trigger_hotzone(target_a.id(), ToolbarTriggerMode::CenterArrow).expect("hotzone"),
    );
    toolbar
        .tick_with_cursor(
            &mut d2d,
            100,
            trigger_pt,
            None,
            false,
            &config,
            &registry,
            |_| OverlayFeatureFlags::default(),
        )
        .expect("expand toolbar on click-through ghost window");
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
            action: WindowAction::SetOpacityAlpha(percent_to_alpha(10)),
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
                (53..=57).contains(&pct),
                "expected midpoint percent ~55%, got {pct}%"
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
fn pip_and_glass_subpanels_location_follow_and_auto_collapse() {
    let _guard = TOOLBAR_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    ensure_dpi_aware();

    let target_a = TestTargetWindow::create(
        RectI32::new(180, 150, 780, 530),
        "PiP & Glass SubPanel Target",
        false,
    );

    let mut d2d = D2dContext::new().expect("D2dContext::new");
    let registry = WindowStateRegistry::with_in_memory_ledger();
    let mut config = AppConfig::default();
    config.hover_toolbar.hover_delay_ms = 0;
    config.pip.hide_original_window = true;
    config.filters.glass_blur_radius = 18.0;

    let mut toolbar = HoverToolbarOverlay::new();
    let trigger_pt = rect_center(
        compute_trigger_hotzone(target_a.id(), ToolbarTriggerMode::CenterArrow).expect("hotzone"),
    );

    // Expand main capsule.
    toolbar
        .tick_with_cursor(
            &mut d2d,
            100,
            trigger_pt,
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
        .expect("expand toolbar");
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

    // Hover Glass button -> switch to Glass sub-panel and drag blur radius slider (0.0 ..= 60.0).
    let glass_btn_pt = rect_center(
        toolbar
            .button_screen_rect(ToolbarButtonId::Glass)
            .expect("Glass button"),
    );
    toolbar
        .tick_with_cursor(
            &mut d2d,
            220,
            glass_btn_pt,
            Some(target_a.id()),
            false,
            &config,
            &registry,
            |_| OverlayFeatureFlags {
                glass_active: true,
                ..OverlayFeatureFlags::default()
            },
        )
        .expect("hover Glass button");
    assert_eq!(
        toolbar.active_subpanel_kind(),
        Some(ToolbarSubPanelKind::Glass)
    );

    let glass_sub_rect = toolbar.subpanel_screen_rect().expect("glass subpanel rect");
    let blur_track = toolbar
        .subpanel_slider_track_screen_rect()
        .expect("glass blur slider track");
    let blur_cy = (blur_track.top + blur_track.bottom) / 2 - glass_sub_rect.top;
    let blur_left_cx = blur_track.left - glass_sub_rect.left;
    let blur_mid_cx = (blur_track.left + blur_track.right) / 2 - glass_sub_rect.left;
    let blur_right_cx = blur_track.right - glass_sub_rect.left;

    unsafe {
        SendMessageW(
            sub_raw,
            WM_LBUTTONDOWN,
            WPARAM(1),
            pack_signed_lparam_xy(blur_left_cx as i16, blur_cy as i16),
        );
        SendMessageW(
            sub_raw,
            WM_MOUSEMOVE,
            WPARAM(1),
            pack_signed_lparam_xy(blur_mid_cx as i16, blur_cy as i16),
        );
        SendMessageW(
            sub_raw,
            WM_MOUSEMOVE,
            WPARAM(1),
            pack_signed_lparam_xy(blur_right_cx as i16, blur_cy as i16),
        );
        SendMessageW(
            sub_raw,
            WM_LBUTTONUP,
            WPARAM(0),
            pack_signed_lparam_xy(blur_right_cx as i16, blur_cy as i16),
        );
    }

    let glass_cmds = toolbar
        .tick_with_cursor(
            &mut d2d,
            260,
            rect_center(blur_track),
            Some(target_a.id()),
            false,
            &config,
            &registry,
            |_| OverlayFeatureFlags {
                glass_active: true,
                ..OverlayFeatureFlags::default()
            },
        )
        .expect("drag Glass blur slider");

    assert_eq!(glass_cmds.len(), 3);
    assert_eq!(glass_cmds[0], ToolbarCommand::SetGlassBlurRadius(0.0));
    match glass_cmds[1] {
        ToolbarCommand::SetGlassBlurRadius(r) => {
            assert!(
                (28.0..=32.0).contains(&r),
                "expected midpoint blur ~30.0px, got {r}"
            );
        }
        ref other => panic!("unexpected midpoint glass command: {other:?}"),
    }
    assert_eq!(glass_cmds[2], ToolbarCommand::SetGlassBlurRadius(60.0));
    config.filters.glass_blur_radius = 60.0;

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
    toolbar
        .tick_with_cursor(
            &mut d2d,
            2_000,
            moved_trigger_pt,
            Some(target_a.id()),
            false,
            &config,
            &registry,
            |_| OverlayFeatureFlags::default(),
        )
        .expect("re-expand before fullscreen pause");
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
    toolbar
        .tick_with_cursor(
            &mut d2d,
            2_070,
            moved_trigger_pt,
            Some(target_a.id()),
            false,
            &config,
            &registry,
            |_| OverlayFeatureFlags::default(),
        )
        .expect("re-expand before hiding all buttons");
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
    toolbar
        .tick_with_cursor(
            &mut d2d,
            2_100,
            moved_trigger_pt,
            Some(target_a.id()),
            false,
            &config,
            &registry,
            |_| OverlayFeatureFlags::default(),
        )
        .expect("re-expand before destroy");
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
    config.hover_toolbar.hover_delay_ms = 0;

    let mut toolbar = HoverToolbarOverlay::new();
    let trigger_pt = rect_center(
        compute_trigger_hotzone(target.id(), ToolbarTriggerMode::CenterArrow).expect("hotzone"),
    );

    // Expand toolbar and hover Opacity button to open Opacity sub-panel.
    toolbar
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
        .expect("expand toolbar");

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
            action: WindowAction::SetOpacityAlpha(percent_to_alpha(10)),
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
    config.hover_toolbar.hover_delay_ms = 0;

    let mut toolbar = HoverToolbarOverlay::new();
    let active_flags = OverlayFeatureFlags {
        pip_active: true,
        pip_interact: true,
        dark_active: true,
        glass_active: false,
        anchor_active: true,
    };

    let trigger_pt = rect_center(
        compute_trigger_hotzone(target.id(), ToolbarTriggerMode::CenterArrow).expect("hotzone"),
    );
    toolbar
        .tick_with_cursor(
            &mut d2d,
            100,
            trigger_pt,
            Some(target.id()),
            false,
            &config,
            &registry,
            |_| active_flags,
        )
        .expect("expand toolbar with active OverlayFeatureFlags");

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
