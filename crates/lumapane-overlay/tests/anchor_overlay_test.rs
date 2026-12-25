use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, Once};
use std::thread;
use std::time::Duration;

use lumapane_core::{
    AnchorDockPreference, AnchorMouseAction, AnchorTitleDisplayMode, AppConfig, CompiledAppRules,
    HwndId, RectI32,
};
use lumapane_overlay::{
    compute_occlusion_ratio, AnchorCommand, AnchorMenuOption, AnchorOverlayManager,
    AnchorVisualSpec, D2dContext, ANCHOR_DRAG_WAKE_DELAY_MS,
};
use lumapane_win32::{
    enumerate_visible_top_level_windows, get_dpi_for_hwnd, get_monitor_bounds_for_hwnd,
    get_window_class_name, hwnd_from_id, id_from_hwnd, is_window_minimized, scale_dip_to_px,
};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    DRAGDROP_E_ALREADYREGISTERED, DRAGDROP_E_NOTREGISTERED, HINSTANCE, HWND, LPARAM, LRESULT,
    POINTL, WPARAM,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Ole::{
    RegisterDragDrop, RevokeDragDrop, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_NONE,
};
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetGuiResources, GR_GDIOBJECTS, GR_USEROBJECTS,
};
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetWindowDisplayAffinity,
    GetWindowLongPtrW, IsWindow, PeekMessageW, RegisterClassW, SendMessageW, SetWindowPos,
    ShowWindow, TranslateMessage, UnregisterClassW, CS_HREDRAW, CS_VREDRAW, GWL_EXSTYLE, HWND_TOP,
    MA_NOACTIVATE, MSG, PM_REMOVE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_RESTORE,
    SW_SHOWNOACTIVATE, WDA_EXCLUDEFROMCAPTURE, WDA_NONE, WINDOW_EX_STYLE, WM_CAPTURECHANGED, WM_CLOSE,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE,
    WM_RBUTTONDOWN, WM_RBUTTONUP, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_OVERLAPPEDWINDOW,
};

static DPI_INIT: Once = Once::new();
static TEST_CLASS_SEQ: AtomicU64 = AtomicU64::new(1);
static ANCHOR_TEST_LOCK: Mutex<()> = Mutex::new(());
static CLOSE_RECEIVED_MAP: Mutex<Option<HashMap<isize, u32>>> = Mutex::new(None);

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

fn record_close_message(hwnd: HWND) {
    if let Ok(mut guard) = CLOSE_RECEIVED_MAP.lock() {
        let map = guard.get_or_insert_with(HashMap::new);
        *map.entry(hwnd.0 as isize).or_insert(0) += 1;
    }
}

fn close_message_count(hwnd: HWND) -> u32 {
    CLOSE_RECEIVED_MAP
        .lock()
        .ok()
        .and_then(|guard| {
            guard
                .as_ref()
                .and_then(|m| m.get(&(hwnd.0 as isize)).copied())
        })
        .unwrap_or(0)
}

unsafe extern "system" fn test_target_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_CLOSE {
        record_close_message(hwnd);
        return LRESULT(0);
    }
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
    fn create(bounds: RectI32, title: &str) -> Self {
        ensure_dpi_aware();
        let seq = TEST_CLASS_SEQ.fetch_add(1, Ordering::Relaxed);
        let class_name = format!("AnchorTargetTest_{}_{}", std::process::id(), seq);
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
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            let _ = SetWindowPos(
                hwnd,
                HWND_TOP,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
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

    fn raise_to_top_noactivate(&self) {
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                HWND_TOP,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
        pump_messages();
    }

    fn destroy_now(&self) {
        unsafe {
            if IsWindow(self.hwnd).as_bool() {
                let _ = DestroyWindow(self.hwnd);
            }
        }
        if let Ok(mut guard) = CLOSE_RECEIVED_MAP.lock() {
            if let Some(map) = guard.as_mut() {
                map.remove(&(self.hwnd.0 as isize));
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

fn live_z_order_subset(targets: &[HwndId]) -> Vec<HwndId> {
    let all = enumerate_visible_top_level_windows(None);
    all.into_iter().filter(|id| targets.contains(id)).collect()
}

fn send_left_click_client(hwnd: HWND, x: i32, y: i32) {
    let lp = pack_signed_lparam_xy(x as i16, y as i16);
    unsafe {
        SendMessageW(hwnd, WM_MOUSEMOVE, WPARAM(0), lp);
        SendMessageW(hwnd, WM_LBUTTONDOWN, WPARAM(1), lp);
        SendMessageW(hwnd, WM_LBUTTONUP, WPARAM(0), lp);
    }
}

fn send_right_click_client(hwnd: HWND, x: i32, y: i32) {
    let lp = pack_signed_lparam_xy(x as i16, y as i16);
    unsafe {
        SendMessageW(hwnd, WM_MOUSEMOVE, WPARAM(0), lp);
        SendMessageW(hwnd, WM_RBUTTONDOWN, WPARAM(2), lp);
        SendMessageW(hwnd, WM_RBUTTONUP, WPARAM(0), lp);
    }
}

fn send_middle_click_client(hwnd: HWND, x: i32, y: i32) {
    let lp = pack_signed_lparam_xy(x as i16, y as i16);
    unsafe {
        SendMessageW(hwnd, WM_MOUSEMOVE, WPARAM(0), lp);
        SendMessageW(hwnd, WM_MBUTTONDOWN, WPARAM(0x10), lp);
        SendMessageW(hwnd, WM_MBUTTONUP, WPARAM(0), lp);
    }
}

#[test]
fn occlusion_grid_16x16_handles_boundaries_unions_and_large_coords() {
    let target = RectI32::new(0, 0, 320, 320);

    // 0%: empty list, disjoint covering rect, and degenerate zero-area target rects.
    assert_eq!(compute_occlusion_ratio(target, &[]), 0.0);
    assert_eq!(
        compute_occlusion_ratio(target, &[RectI32::new(320, 0, 640, 320)]),
        0.0
    );
    assert_eq!(
        compute_occlusion_ratio(RectI32::new(10, 10, 10, 100), &[target]),
        0.0
    );
    assert_eq!(
        compute_occlusion_ratio(RectI32::new(10, 10, 100, 10), &[target]),
        0.0
    );

    // 25%: top-left quadrant [0..160, 0..160] covers 8x8 = 64 of 256 grid centers.
    let q25 = compute_occlusion_ratio(target, &[RectI32::new(0, 0, 160, 160)]);
    assert!(
        (q25 - 0.25).abs() < f32::EPSILON,
        "expected 0.25, got {q25}"
    );

    // 50% exact boundary: left half [0..160, 0..320] covers 8x16 = 128 of 256 grid centers.
    let q50 = compute_occlusion_ratio(target, &[RectI32::new(0, 0, 160, 320)]);
    assert!(
        (q50 - 0.50).abs() < f32::EPSILON,
        "expected 0.50, got {q50}"
    );

    // 75%: union of left half [0..160, 0..320] and top-right quadrant [160..320, 0..160].
    let q75 = compute_occlusion_ratio(
        target,
        &[RectI32::new(0, 0, 160, 320), RectI32::new(160, 0, 320, 160)],
    );
    assert!(
        (q75 - 0.75).abs() < f32::EPSILON,
        "expected 0.75, got {q75}"
    );

    // 100%: union of two overlapping partial covering rects.
    let q100 = compute_occlusion_ratio(
        target,
        &[RectI32::new(0, 0, 200, 320), RectI32::new(120, 0, 320, 320)],
    );
    assert!(
        (q100 - 1.0).abs() < f32::EPSILON,
        "expected 1.0, got {q100}"
    );

    // Overflow safety: huge virtual multi-monitor span exceeding i32*32 intermediate product.
    let huge = RectI32::new(-100_000_000, -50_000_000, 100_000_000, 50_000_000);
    let huge_half = RectI32::new(-100_000_000, -50_000_000, 0, 50_000_000);
    let huge_ratio = compute_occlusion_ratio(huge, &[huge_half]);
    assert!(
        (huge_ratio - 0.50).abs() < f32::EPSILON,
        "i64 intermediate grid math must return exact 0.50 without i32 overflow, got {huge_ratio}"
    );
}

#[test]
fn multi_window_z_order_3d_hierarchy_title_modes_pip_badge_and_max_count() {
    let _guard = ANCHOR_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    ensure_dpi_aware();

    // Stack C (top) over B (middle) over A (bottom) at overlapping coordinates.
    let bounds = RectI32::new(180, 140, 760, 560);
    let win_a = TestTargetWindow::create(bounds, "Anchor Alpha Bottom");
    let win_b = TestTargetWindow::create(bounds, "Anchor Beta Middle");
    let win_c = TestTargetWindow::create(bounds, "Anchor Gamma Top");

    win_a.raise_to_top_noactivate();
    win_b.raise_to_top_noactivate();
    win_c.raise_to_top_noactivate();

    let ex_a_before = unsafe { GetWindowLongPtrW(win_a.hwnd, GWL_EXSTYLE) };
    let ex_b_before = unsafe { GetWindowLongPtrW(win_b.hwnd, GWL_EXSTYLE) };
    let ex_c_before = unsafe { GetWindowLongPtrW(win_c.hwnd, GWL_EXSTYLE) };

    let mut d2d = D2dContext::new().expect("D2dContext::new");
    let mut manager = AnchorOverlayManager::new();

    let mut config = AppConfig::default();
    config.anchors.auto_enabled = true;
    config.anchors.scale_by_z_order = true;
    config.anchors.fade_by_z_order = true;
    config.anchors.highlight_ring_mru = true;
    config.anchors.title_display_mode = AnchorTitleDisplayMode::MultiWindowOnly;
    config.anchors.max_count = 6;
    let rules = CompiledAppRules::compile(&config.app_rules).expect("compile rules");

    let z_order = [win_c.id(), win_b.id(), win_a.id()];
    manager
        .refresh_layout(&mut d2d, Some(&z_order), None, &config, &rules)
        .expect("refresh_layout");

    // C is unoccluded -> no anchor; B (rank 0) and A (rank 1) are occluded >= 50% -> 2 anchors.
    assert_eq!(manager.active_anchor_count(), 2);
    assert!(manager.anchor_hwnd_for(win_c.id()).is_none());

    let spec_b = manager
        .anchor_visual_spec(win_b.id())
        .expect("B visual spec");
    assert_eq!(
        spec_b,
        AnchorVisualSpec {
            rank: 0,
            orb_size_dip: 48,
            master_alpha: 255,
            has_mru_ring: true,
            shows_title: true,
            has_pip_badge: false,
        }
    );

    let spec_a = manager
        .anchor_visual_spec(win_a.id())
        .expect("A visual spec");
    assert_eq!(
        spec_a,
        AnchorVisualSpec {
            rank: 1,
            orb_size_dip: 34,
            master_alpha: 128,
            has_mru_ring: false,
            shows_title: true,
            has_pip_badge: false,
        }
    );

    // Verify floating anchor HWND invariants: class name, non-activating styles, WDA_EXCLUDEFROMCAPTURE.
    let anchor_b_hwnd = hwnd_from_id(manager.anchor_hwnd_for(win_b.id()).expect("anchor B hwnd"));
    assert_eq!(
        get_window_class_name(id_from_hwnd(anchor_b_hwnd)),
        "LumaPane.FloatingAnchor"
    );
    let anchor_ex = unsafe { GetWindowLongPtrW(anchor_b_hwnd, GWL_EXSTYLE) } as u32;
    assert_ne!(anchor_ex & WS_EX_LAYERED.0, 0);
    assert_ne!(anchor_ex & WS_EX_TOOLWINDOW.0, 0);
    assert_ne!(anchor_ex & WS_EX_NOACTIVATE.0, 0);
    assert_ne!(anchor_ex & WS_EX_TOPMOST.0, 0);
    assert_eq!(anchor_ex & WS_EX_TRANSPARENT.0, 0);

    let ma_res = unsafe { SendMessageW(anchor_b_hwnd, WM_MOUSEACTIVATE, WPARAM(0), LPARAM(0)) };
    assert_eq!(ma_res.0, MA_NOACTIVATE as isize);

    let mut affinity: u32 = 0;
    unsafe {
        GetWindowDisplayAffinity(anchor_b_hwnd, &mut affinity)
            .expect("GetWindowDisplayAffinity on anchor");
    }
    assert_eq!(affinity, WDA_NONE.0);

    manager.set_exclude_from_capture(true);
    unsafe {
        GetWindowDisplayAffinity(anchor_b_hwnd, &mut affinity)
            .expect("GetWindowDisplayAffinity on anchor after exclude");
    }
    assert_eq!(affinity, WDA_EXCLUDEFROMCAPTURE.0);

    manager.set_exclude_from_capture(false);
    unsafe {
        GetWindowDisplayAffinity(anchor_b_hwnd, &mut affinity)
            .expect("GetWindowDisplayAffinity on anchor after restore");
    }
    assert_eq!(affinity, WDA_NONE.0);

    // External target windows' GWL_EXSTYLE must remain 100% untouched.
    assert_eq!(
        unsafe { GetWindowLongPtrW(win_a.hwnd, GWL_EXSTYLE) },
        ex_a_before
    );
    assert_eq!(
        unsafe { GetWindowLongPtrW(win_b.hwnd, GWL_EXSTYLE) },
        ex_b_before
    );
    assert_eq!(
        unsafe { GetWindowLongPtrW(win_c.hwnd, GWL_EXSTYLE) },
        ex_c_before
    );

    // Title mode `Never` hides title even with >= 2 same-exe windows.
    config.anchors.title_display_mode = AnchorTitleDisplayMode::Never;
    manager
        .refresh_layout(&mut d2d, Some(&z_order), None, &config, &rules)
        .expect("refresh Never title mode");
    assert!(
        !manager
            .anchor_visual_spec(win_b.id())
            .expect("B spec")
            .shows_title
    );

    // maxCount cap truncates active anchors in Z-order.
    config.anchors.max_count = 1;
    manager
        .refresh_layout(&mut d2d, Some(&z_order), None, &config, &rules)
        .expect("refresh maxCount=1");
    assert_eq!(manager.active_anchor_count(), 1);
    assert!(manager.anchor_hwnd_for(win_b.id()).is_some());
    assert!(manager.anchor_hwnd_for(win_a.id()).is_none());

    // Global macro toggle suspends and resumes anchors.
    assert!(!manager.toggle_global_anchors_macro());
    manager
        .refresh_layout(&mut d2d, Some(&z_order), None, &config, &rules)
        .expect("refresh while suspended");
    assert_eq!(manager.active_anchor_count(), 0);
    assert!(manager.toggle_global_anchors_macro());

    // Manual anchor + PiP minimized anchor when auto_enabled == false, plus solo MultiWindowOnly vs Always.
    config.anchors.auto_enabled = false;
    config.anchors.max_count = 6;
    config.anchors.title_display_mode = AnchorTitleDisplayMode::MultiWindowOnly;
    assert!(manager.toggle_manual_anchor(win_a.id()));
    assert!(manager.is_manually_anchored(win_a.id()));
    manager
        .refresh_layout(&mut d2d, Some(&z_order), None, &config, &rules)
        .expect("refresh manual anchor only");
    assert_eq!(manager.active_anchor_count(), 1);
    assert!(manager.anchor_hwnd_for(win_a.id()).is_some());

    // Solo window in pip_minimized_anchors: same_exe_count == 1 -> MultiWindowOnly hides title, Always shows title.
    assert!(!manager.toggle_manual_anchor(win_a.id()));
    manager.set_pip_anchor_state(win_a.id(), true, true);
    let solo = [win_a.id()];
    manager
        .refresh_layout(&mut d2d, Some(&solo), None, &config, &rules)
        .expect("refresh solo PiP minimized anchor");
    let solo_spec = manager
        .anchor_visual_spec(win_a.id())
        .expect("solo PiP spec");
    assert!(solo_spec.has_pip_badge);
    assert!(!solo_spec.shows_title);

    config.anchors.title_display_mode = AnchorTitleDisplayMode::Always;
    manager
        .refresh_layout(&mut d2d, Some(&solo), None, &config, &rules)
        .expect("refresh solo Always title");
    assert!(
        manager
            .anchor_visual_spec(win_a.id())
            .expect("solo Always spec")
            .shows_title
    );

    // Left-clicking minimized PiP anchor emits AnchorCommand::RestorePip(win_a).
    let pip_anchor_hwnd = hwnd_from_id(
        manager
            .anchor_hwnd_for(win_a.id())
            .expect("pip anchor hwnd"),
    );
    let pip_rect = manager
        .anchor_screen_rect(win_a.id())
        .expect("pip anchor rect");
    send_left_click_client(pip_anchor_hwnd, pip_rect.width() / 2, pip_rect.width() / 2);
    let cmds = manager
        .tick(&mut d2d, 500, Some(&solo), None, &config, &rules)
        .expect("tick RestorePip");
    assert_eq!(cmds, vec![AnchorCommand::RestorePip(win_a.id())]);
    assert_eq!(manager.active_anchor_count(), 0);

    manager.shutdown_all();
}

#[test]
fn left_click_wakeup_right_click_minimize_menu_and_middle_click_close() {
    let _guard = ANCHOR_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    ensure_dpi_aware();

    let bounds = RectI32::new(200, 160, 780, 580);
    let win_a = TestTargetWindow::create(bounds, "Gesture Target A");
    let win_b = TestTargetWindow::create(bounds, "Gesture Target B");
    let win_c = TestTargetWindow::create(bounds, "Gesture Target C");

    win_a.raise_to_top_noactivate();
    win_b.raise_to_top_noactivate();
    win_c.raise_to_top_noactivate();

    let targets = [win_a.id(), win_b.id(), win_c.id()];
    assert_eq!(
        live_z_order_subset(&targets),
        vec![win_c.id(), win_b.id(), win_a.id()]
    );

    let mut d2d = D2dContext::new().expect("D2dContext::new");
    let mut manager = AnchorOverlayManager::new();

    let mut config = AppConfig::default();
    config.anchors.auto_enabled = true;
    config.anchors.right_click_action = AnchorMouseAction::Minimize;
    config.anchors.middle_click_action = AnchorMouseAction::Close;
    let rules = CompiledAppRules::compile(&config.app_rules).expect("compile rules");

    let initial_z = live_z_order_subset(&targets);
    manager
        .refresh_layout(&mut d2d, Some(&initial_z), None, &config, &rules)
        .expect("initial refresh");
    assert!(manager.anchor_hwnd_for(win_a.id()).is_some());
    assert!(manager.anchor_hwnd_for(win_b.id()).is_some());
    assert!(manager.anchor_hwnd_for(win_c.id()).is_none());

    // 1. Left-click A's anchor -> wakes A above C, removes A's anchor, and spawns C's anchor!
    let anchor_a_hwnd = hwnd_from_id(manager.anchor_hwnd_for(win_a.id()).expect("A anchor hwnd"));
    let rect_a = manager
        .anchor_screen_rect(win_a.id())
        .expect("A anchor rect");
    send_left_click_client(anchor_a_hwnd, rect_a.width() / 2, 24);
    manager
        .tick(&mut d2d, 100, Some(&initial_z), None, &config, &rules)
        .expect("tick left click wakeup");
    pump_messages();

    let z_after_wake = live_z_order_subset(&targets);
    assert_eq!(
        z_after_wake[0],
        win_a.id(),
        "left-clicking A's anchor must bring A above C in real Win32 Z-order, got {z_after_wake:?}"
    );
    assert!(
        manager.anchor_hwnd_for(win_a.id()).is_none(),
        "woken foreground window A must no longer have an anchor"
    );
    assert!(
        manager.anchor_hwnd_for(win_c.id()).is_some(),
        "newly covered window C must immediately receive an anchor"
    );

    // 2. Right-click B's anchor (Minimize) -> B minimizes into taskbar and B's anchor disappears.
    let anchor_b_hwnd = hwnd_from_id(manager.anchor_hwnd_for(win_b.id()).expect("B anchor hwnd"));
    let rect_b = manager
        .anchor_screen_rect(win_b.id())
        .expect("B anchor rect");
    send_right_click_client(anchor_b_hwnd, rect_b.width() / 2, 24);
    manager
        .tick(&mut d2d, 200, Some(&z_after_wake), None, &config, &rules)
        .expect("tick right click minimize");
    pump_messages();

    assert!(
        is_window_minimized(win_b.id()),
        "right-click Minimize must minimize background window B"
    );
    assert!(
        manager.anchor_hwnd_for(win_b.id()).is_none(),
        "minimized window B must have its occlusion anchor removed"
    );

    // Restore B behind A & C, then test Right-click inline Menu ("最小化" option).
    unsafe {
        let _ = ShowWindow(win_b.hwnd, SW_RESTORE);
    }
    win_b.raise_to_top_noactivate();
    win_c.raise_to_top_noactivate();
    win_a.raise_to_top_noactivate();

    config.anchors.right_click_action = AnchorMouseAction::Menu;
    let z_restored = live_z_order_subset(&targets);
    manager
        .refresh_layout(&mut d2d, Some(&z_restored), None, &config, &rules)
        .expect("refresh after B restore");
    let anchor_b_menu_hwnd = hwnd_from_id(
        manager
            .anchor_hwnd_for(win_b.id())
            .expect("B anchor for menu"),
    );
    let rect_b_menu = manager
        .anchor_screen_rect(win_b.id())
        .expect("B rect for menu");
    send_right_click_client(anchor_b_menu_hwnd, rect_b_menu.width() / 2, 24);
    manager
        .tick(&mut d2d, 250, Some(&z_restored), None, &config, &rules)
        .expect("tick open inline menu");
    assert!(manager.is_anchor_menu_open(win_b.id()));

    let min_item_rect = manager
        .anchor_menu_item_rect(win_b.id(), AnchorMenuOption::Minimize)
        .expect("Minimize menu item rect");
    send_left_click_client(
        anchor_b_menu_hwnd,
        min_item_rect.left + min_item_rect.width() / 2,
        min_item_rect.top + min_item_rect.height() / 2,
    );
    manager
        .tick(&mut d2d, 280, Some(&z_restored), None, &config, &rules)
        .expect("tick click Minimize in inline menu");
    pump_messages();
    assert!(is_window_minimized(win_b.id()));

    // 3. Middle-click C's anchor (Close) -> C receives WM_CLOSE!
    let z_before_close = live_z_order_subset(&targets);
    manager
        .refresh_layout(&mut d2d, Some(&z_before_close), None, &config, &rules)
        .expect("refresh before middle click close");
    let anchor_c_hwnd = hwnd_from_id(manager.anchor_hwnd_for(win_c.id()).expect("C anchor hwnd"));
    let rect_c = manager
        .anchor_screen_rect(win_c.id())
        .expect("C anchor rect");
    assert_eq!(close_message_count(win_c.hwnd), 0);

    send_middle_click_client(anchor_c_hwnd, rect_c.width() / 2, 24);
    manager
        .tick(&mut d2d, 320, Some(&z_before_close), None, &config, &rules)
        .expect("tick middle click close");
    pump_messages();

    assert_eq!(
        close_message_count(win_c.hwnd),
        1,
        "middle-clicking C's anchor must post WM_CLOSE to background window C"
    );

    manager.shutdown_all();
}

#[test]
fn docking_modes_and_manual_drag_zero_redraw_without_accidental_wakeup() {
    let _guard = ANCHOR_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    ensure_dpi_aware();

    // Probe primary monitor work area via a temporary reference window.
    let probe = TestTargetWindow::create(RectI32::new(150, 150, 650, 500), "Monitor Probe");
    let mon = get_monitor_bounds_for_hwnd(probe.id()).expect("monitor bounds");
    let work = mon.work_rect;
    let dpi = get_dpi_for_hwnd(probe.id());
    let margin_px = scale_dip_to_px(12.0, dpi);
    drop(probe);

    // Create two overlapping windows positioned clearly in the left quarter of work_rect.
    let left_bounds = RectI32::new(
        work.left + 40,
        work.top + 80,
        work.left + 440,
        work.top + 420,
    );
    let win_a = TestTargetWindow::create(left_bounds, "Dock Target A");
    let win_b = TestTargetWindow::create(left_bounds, "Dock Target B");
    let win_top = TestTargetWindow::create(left_bounds, "Dock Cover Top");

    win_a.raise_to_top_noactivate();
    win_b.raise_to_top_noactivate();
    win_top.raise_to_top_noactivate();

    let z_order = [win_top.id(), win_b.id(), win_a.id()];

    let mut d2d = D2dContext::new().expect("D2dContext::new");
    let mut manager = AnchorOverlayManager::new();
    let mut config = AppConfig::default();
    config.anchors.auto_enabled = true;
    config.anchors.title_display_mode = AnchorTitleDisplayMode::Never;
    let rules = CompiledAppRules::compile(&config.app_rules).expect("compile rules");

    // 1. Dock Left + vertical non-overlapping 10dp stack spacing.
    config.anchors.dock_preference = AnchorDockPreference::Left;
    manager
        .refresh_layout(&mut d2d, Some(&z_order), None, &config, &rules)
        .expect("refresh Dock Left");
    let rect_b_left = manager.anchor_screen_rect(win_b.id()).expect("B left rect");
    let rect_a_left = manager.anchor_screen_rect(win_a.id()).expect("A left rect");
    assert_eq!(rect_b_left.left, work.left + margin_px);
    assert_eq!(rect_a_left.left, work.left + margin_px);
    assert!(
        rect_b_left.intersect(&rect_a_left).is_none(),
        "stacked anchors {rect_b_left:?} and {rect_a_left:?} must not overlap"
    );
    let gap_px = scale_dip_to_px(10.0, dpi);
    let vertical_gap = if rect_a_left.top >= rect_b_left.bottom {
        rect_a_left.top - rect_b_left.bottom
    } else {
        rect_b_left.top - rect_a_left.bottom
    };
    assert_eq!(vertical_gap, gap_px);

    // 2. Dock Right.
    config.anchors.dock_preference = AnchorDockPreference::Right;
    manager
        .refresh_layout(&mut d2d, Some(&z_order), None, &config, &rules)
        .expect("refresh Dock Right");
    let rect_b_right = manager
        .anchor_screen_rect(win_b.id())
        .expect("B right rect");
    assert_eq!(rect_b_right.right, work.right - margin_px);

    // 3. Dock MinMovement: left-quarter window picks Left edge; right-quarter window picks Right edge.
    config.anchors.dock_preference = AnchorDockPreference::MinMovement;
    manager
        .refresh_layout(&mut d2d, Some(&z_order), None, &config, &rules)
        .expect("refresh MinMovement left");
    let rect_b_min_left = manager
        .anchor_screen_rect(win_b.id())
        .expect("B min-move left rect");
    assert_eq!(rect_b_min_left.left, work.left + margin_px);

    let right_bounds = RectI32::new(
        work.right - 460,
        work.top + 80,
        work.right - 40,
        work.top + 420,
    );
    let win_right_low = TestTargetWindow::create(right_bounds, "Right Target");
    let win_right_top = TestTargetWindow::create(right_bounds, "Right Cover");
    win_right_low.raise_to_top_noactivate();
    win_right_top.raise_to_top_noactivate();
    let right_z = [win_right_top.id(), win_right_low.id()];
    manager
        .refresh_layout(&mut d2d, Some(&right_z), None, &config, &rules)
        .expect("refresh MinMovement right");
    let rect_min_right = manager
        .anchor_screen_rect(win_right_low.id())
        .expect("right min-move rect");
    assert_eq!(rect_min_right.right, work.right - margin_px);

    // 4. Manual drag by (60, 40) px on left-docked anchor -> 0-pixel redraw and NO accidental wakeup!
    manager
        .refresh_layout(&mut d2d, Some(&z_order), None, &config, &rules)
        .expect("restore z_order for drag test");
    let anchor_b_hwnd = hwnd_from_id(manager.anchor_hwnd_for(win_b.id()).expect("B anchor hwnd"));
    let start_rect = manager
        .anchor_screen_rect(win_b.id())
        .expect("B start rect");
    let redraws_before = manager
        .anchor_redraw_count(win_b.id())
        .expect("B redraw count before drag");

    unsafe {
        SendMessageW(
            anchor_b_hwnd,
            WM_LBUTTONDOWN,
            WPARAM(1),
            pack_signed_lparam_xy(20, 20),
        );
        SendMessageW(
            anchor_b_hwnd,
            WM_MOUSEMOVE,
            WPARAM(1),
            pack_signed_lparam_xy(50, 40),
        );
        SendMessageW(
            anchor_b_hwnd,
            WM_MOUSEMOVE,
            WPARAM(1),
            pack_signed_lparam_xy(80, 60),
        );
        SendMessageW(
            anchor_b_hwnd,
            WM_LBUTTONUP,
            WPARAM(0),
            pack_signed_lparam_xy(80, 60),
        );
    }

    let cmds = manager
        .tick(&mut d2d, 500, Some(&z_order), None, &config, &rules)
        .expect("tick drag reposition");
    pump_messages();
    assert!(cmds.is_empty());

    let dragged_rect = manager
        .anchor_screen_rect(win_b.id())
        .expect("B anchor must remain active after drag (no accidental wakeup)");
    assert_eq!(dragged_rect.left, start_rect.left + 60);
    assert_eq!(dragged_rect.top, start_rect.top + 40);

    let redraws_after = manager
        .anchor_redraw_count(win_b.id())
        .expect("B redraw count after drag");
    assert_eq!(
        redraws_after, redraws_before,
        "manual drag must reposition via 0-pixel SetWindowPos without Direct2D redraw"
    );
    assert_eq!(
        live_z_order_subset(&z_order)[0],
        win_top.id(),
        "manual drag MouseUp must NOT accidentally wake B above win_top"
    );

    // 5. Programmatic set_anchor_position (for Auto-Move) also moves via 0-pixel redraw.
    manager
        .set_anchor_position(win_b.id(), start_rect.left + 120, start_rect.top + 90)
        .expect("set_anchor_position");
    let auto_moved = manager
        .anchor_screen_rect(win_b.id())
        .expect("auto-moved rect");
    assert_eq!(auto_moved.left, start_rect.left + 120);
    assert_eq!(auto_moved.top, start_rect.top + 90);
    assert_eq!(
        manager.anchor_redraw_count(win_b.id()),
        Some(redraws_before)
    );

    manager.shutdown_all();
}

#[test]
fn real_ole_idrop_target_300ms_hover_wakeup_dragleave_cancel_and_clean_teardown() {
    let _guard = ANCHOR_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    ensure_dpi_aware();
    pump_messages();

    let bounds = RectI32::new(220, 160, 780, 560);
    let win_a = TestTargetWindow::create(bounds, "OLE Drop Wake Target A");
    let win_b = TestTargetWindow::create(bounds, "OLE Drop Wake Target B");
    let win_c = TestTargetWindow::create(bounds, "OLE Drop Cover Top C");

    win_a.raise_to_top_noactivate();
    win_b.raise_to_top_noactivate();
    win_c.raise_to_top_noactivate();

    let targets = [win_a.id(), win_b.id(), win_c.id()];

    let mut d2d = D2dContext::new().expect("D2dContext::new");
    let mut config = AppConfig::default();
    config.anchors.auto_enabled = true;
    let rules = CompiledAppRules::compile(&config.app_rules).expect("compile rules");
    let mut manager = AnchorOverlayManager::new();

    let initial_z = live_z_order_subset(&targets);
    manager
        .refresh_layout(&mut d2d, Some(&initial_z), None, &config, &rules)
        .expect("initial refresh");

    let anchor_a_hwnd = hwnd_from_id(manager.anchor_hwnd_for(win_a.id()).expect("A anchor hwnd"));
    let drop_target_a = manager
        .anchor_drop_target(win_a.id())
        .expect("registered IDropTarget for A");

    // Confirm ole32.dll truly bound IDropTarget to anchor_a_hwnd via RegisterDragDrop!
    let dup_reg = unsafe { RegisterDragDrop(anchor_a_hwnd, &drop_target_a) };
    assert_eq!(
        dup_reg
            .expect_err("duplicate RegisterDragDrop must fail")
            .code(),
        DRAGDROP_E_ALREADYREGISTERED
    );

    let pt = POINTL { x: 240, y: 240 };

    // 1. DragEnter followed by DragLeave at 100ms -> timer cancelled, A NOT woken at 360ms!
    let mut effect = DROPEFFECT_NONE;
    unsafe {
        drop_target_a
            .DragEnter(None, MODIFIERKEYS_FLAGS(0), pt, &mut effect)
            .expect("IDropTarget::DragEnter");
    }
    assert_eq!(effect, DROPEFFECT_COPY | DROPEFFECT_LINK);

    let mut over_effect = DROPEFFECT_NONE;
    unsafe {
        drop_target_a
            .DragOver(MODIFIERKEYS_FLAGS(0), pt, &mut over_effect)
            .expect("IDropTarget::DragOver");
    }
    assert_eq!(over_effect, DROPEFFECT_COPY | DROPEFFECT_LINK);

    thread::sleep(Duration::from_millis(100));
    pump_messages();
    manager
        .tick(&mut d2d, 1_100, Some(&initial_z), None, &config, &rules)
        .expect("tick at 100ms");

    unsafe {
        drop_target_a.DragLeave().expect("IDropTarget::DragLeave");
    }

    thread::sleep(Duration::from_millis(260));
    pump_messages();
    manager
        .tick(&mut d2d, 1_360, Some(&initial_z), None, &config, &rules)
        .expect("tick at 360ms after DragLeave");

    assert_eq!(
        live_z_order_subset(&targets)[0],
        win_c.id(),
        "DragLeave before 300ms must cancel hover timer and NOT wake A"
    );
    assert!(
        manager.anchor_hwnd_for(win_a.id()).is_some(),
        "A's anchor must remain visible after cancelled DragLeave"
    );

    // 2. DragEnter held for >= 300ms (pumping real WM_TIMER) -> wakes A to top & hides A's anchor!
    let mut effect2 = DROPEFFECT_NONE;
    unsafe {
        drop_target_a
            .DragEnter(None, MODIFIERKEYS_FLAGS(0), pt, &mut effect2)
            .expect("second DragEnter");
    }
    assert_eq!(effect2, DROPEFFECT_COPY | DROPEFFECT_LINK);
    drop(drop_target_a);

    thread::sleep(Duration::from_millis(ANCHOR_DRAG_WAKE_DELAY_MS + 40));
    pump_messages();
    manager
        .tick(&mut d2d, 1_700, Some(&initial_z), None, &config, &rules)
        .expect("tick after 300ms drag-hover timer");
    pump_messages();

    let z_after_hover_wake = live_z_order_subset(&targets);
    assert_eq!(
        z_after_hover_wake[0],
        win_a.id(),
        "holding drag over A's anchor for >= 300ms must automatically wake A to top, got {z_after_hover_wake:?}"
    );
    assert!(
        manager.anchor_hwnd_for(win_a.id()).is_none(),
        "woken window A's anchor must be hidden and destroyed"
    );
    assert!(
        !unsafe { IsWindow(anchor_a_hwnd).as_bool() },
        "old anchor HWND must be cleanly destroyed after RevokeDragDrop"
    );

    // 3. Verify immediate Drop wakeup on B's anchor returns DROPEFFECT_NONE and wakes B immediately.
    let drop_target_b = manager
        .anchor_drop_target(win_b.id())
        .expect("registered IDropTarget for B");
    let mut drop_effect: DROPEFFECT = DROPEFFECT_COPY;
    unsafe {
        drop_target_b
            .DragEnter(None, MODIFIERKEYS_FLAGS(0), pt, &mut drop_effect)
            .expect("B DragEnter");
        drop_target_b
            .Drop(None, MODIFIERKEYS_FLAGS(0), pt, &mut drop_effect)
            .expect("B Drop");
    }
    assert_eq!(drop_effect, DROPEFFECT_NONE);
    drop(drop_target_b);

    manager
        .tick(
            &mut d2d,
            1_750,
            Some(&z_after_hover_wake),
            None,
            &config,
            &rules,
        )
        .expect("tick after Drop on B");
    pump_messages();
    assert_eq!(live_z_order_subset(&targets)[0], win_b.id());
    assert!(manager.anchor_hwnd_for(win_b.id()).is_none());

    // Verify RevokeDragDrop & handle leak cleanliness across 20 full create + RegisterDragDrop +
    // SHGetFileInfoW + Direct2D render + RevokeDragDrop + DestroyWindow cycles.
    let remaining_c_anchor =
        hwnd_from_id(manager.anchor_hwnd_for(win_c.id()).expect("C anchor hwnd"));
    manager.shutdown_all();
    pump_messages();

    let revoke_after = unsafe { RevokeDragDrop(remaining_c_anchor) };
    assert!(
        revoke_after.is_err(),
        "anchor drop target must already be revoked and window destroyed on shutdown_all"
    );
    let _ = DRAGDROP_E_NOTREGISTERED;

    // Now that one-time thread IME/OLE/shell32 runtime structures are warm, run 20 full
    // create + RegisterDragDrop + SHGetFileInfoW + Direct2D render + RevokeDragDrop + DestroyWindow
    // cycles and verify zero steady-state GDI or USER handle growth.
    let gdi_baseline = unsafe { GetGuiResources(GetCurrentProcess(), GR_GDIOBJECTS) };
    let user_baseline = unsafe { GetGuiResources(GetCurrentProcess(), GR_USEROBJECTS) };

    for _ in 0..20 {
        win_a.raise_to_top_noactivate();
        win_b.raise_to_top_noactivate();
        win_c.raise_to_top_noactivate();
        let z = live_z_order_subset(&targets);
        manager
            .refresh_layout(&mut d2d, Some(&z), None, &config, &rules)
            .expect("cycle refresh");
        assert_eq!(manager.active_anchor_count(), 2);
        manager.shutdown_all();
        pump_messages();
    }

    let gdi_after = unsafe { GetGuiResources(GetCurrentProcess(), GR_GDIOBJECTS) };
    let user_after = unsafe { GetGuiResources(GetCurrentProcess(), GR_USEROBJECTS) };
    drop(manager);
    pump_messages();
    assert!(
        gdi_after <= gdi_baseline + 2,
        "GDI handles leaked across 20 AnchorOverlayManager cycles: baseline={gdi_baseline}, after={gdi_after}"
    );
    assert!(
        user_after <= user_baseline + 2,
        "USER handles leaked across 20 AnchorOverlayManager cycles: baseline={user_baseline}, after={user_after}"
    );
}

#[test]
fn anchor_drag_clears_on_capture_lost_without_sticking_to_cursor() {
    let _guard = ANCHOR_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    ensure_dpi_aware();

    let bounds = RectI32::new(200, 160, 680, 480);
    let win_a = TestTargetWindow::create(bounds, "Anchor Capture Target A");
    let win_b = TestTargetWindow::create(bounds, "Anchor Capture Target B");
    let mut d2d = D2dContext::new().expect("D2dContext");
    let mut config = AppConfig::default();
    config.anchors.auto_enabled = true;
    let rules = CompiledAppRules::compile(&config.app_rules).expect("rules");
    let mut manager = AnchorOverlayManager::new();

    let candidates = [win_b.id(), win_a.id()];
    manager
        .refresh_layout(&mut d2d, Some(&candidates), None, &config, &rules)
        .expect("refresh manual anchor");

    let anc_hwnd = hwnd_from_id(manager.anchor_hwnd_for(win_a.id()).expect("anchor hwnd"));
    let rect_before = manager.anchor_screen_rect(win_a.id()).expect("anchor rect");
    let cx = (rect_before.width() / 2) as i16;
    let cy = (rect_before.height() / 2) as i16;

    // Begin drag, move > drag threshold, then lose capture without WM_LBUTTONUP.
    unsafe {
        let _ = SendMessageW(anc_hwnd, WM_LBUTTONDOWN, WPARAM(0), pack_signed_lparam_xy(cx, cy));
        let _ = SendMessageW(
            anc_hwnd,
            WM_MOUSEMOVE,
            WPARAM(0),
            pack_signed_lparam_xy(cx - 30, cy + 30),
        );
        let _ = SendMessageW(anc_hwnd, WM_CAPTURECHANGED, WPARAM(0), LPARAM(0));
    }
    manager
        .tick(&mut d2d, 50, Some(&candidates), None, &config, &rules)
        .expect("tick after capture lost");
    let rect_after_lost = manager.anchor_screen_rect(win_a.id()).expect("rect after lost");

    // Subsequent plain MouseMove without button held must NOT drag the anchor!
    unsafe {
        let _ = SendMessageW(
            anc_hwnd,
            WM_MOUSEMOVE,
            WPARAM(0),
            pack_signed_lparam_xy(cx + 80, cy + 80),
        );
    }
    manager
        .tick(&mut d2d, 100, Some(&candidates), None, &config, &rules)
        .expect("tick plain mouse move");
    let rect_after_hover = manager
        .anchor_screen_rect(win_a.id())
        .expect("rect after hover");
    assert_eq!(
        rect_after_hover, rect_after_lost,
        "anchor must not stay glued to cursor after WM_CAPTURECHANGED"
    );

    manager.shutdown_all();
}
