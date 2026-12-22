use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, Once};

use lumapane_core::{HwndId, RectI32, TopmostConfig};
use lumapane_overlay::{BorderOverlayManager, D2dContext};
use lumapane_win32::{
    get_dpi_for_hwnd, get_extended_frame_bounds, get_window_class_name, get_window_rect_raw,
    hwnd_from_id, id_from_hwnd, scale_dip_to_px,
};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetWindow, GetWindowLongPtrW,
    IsWindow, IsWindowVisible, PeekMessageW, RegisterClassW, SetWindowPos, ShowWindow,
    TranslateMessage, UnregisterClassW, CS_HREDRAW, CS_VREDRAW, GWL_EXSTYLE, GW_HWNDNEXT,
    HWND_TOPMOST, MSG, PM_REMOVE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
    SW_MAXIMIZE, SW_MINIMIZE, SW_RESTORE, SW_SHOWNOACTIVATE, WINDOW_EX_STYLE, WNDCLASSW,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
    WS_OVERLAPPEDWINDOW,
};

static DPI_INIT: Once = Once::new();
static TEST_CLASS_SEQ: AtomicU64 = AtomicU64::new(1);
static WIN32_ZORDER_LOCK: Mutex<()> = Mutex::new(());

fn ensure_dpi_aware() {
    DPI_INIT.call_once(|| unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    });
}

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe extern "system" fn target_wnd_proc(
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

struct TopmostTestTarget {
    hwnd: HWND,
    class_wide: Vec<u16>,
    hinstance: HINSTANCE,
}

impl TopmostTestTarget {
    fn create(bounds: RectI32, title: &str) -> Self {
        ensure_dpi_aware();
        let seq = TEST_CLASS_SEQ.fetch_add(1, Ordering::Relaxed);
        let class_name = format!("LumaPaneBorderTargetTest_{}_{}", std::process::id(), seq);
        let class_wide = to_wide_null(&class_name);
        let title_wide = to_wide_null(title);

        let hinstance = unsafe {
            let module = GetModuleHandleW(PCWSTR::null()).expect("GetModuleHandleW failed");
            HINSTANCE(module.0)
        };

        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(target_wnd_proc),
            hInstance: hinstance,
            lpszClassName: PCWSTR(class_wide.as_ptr()),
            ..Default::default()
        };

        let atom = unsafe { RegisterClassW(&wc) };
        assert_ne!(atom, 0, "RegisterClassW failed for {class_name}");

        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST,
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
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            let _ = SetWindowPos(
                hwnd,
                HWND_TOPMOST,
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

    fn destroy_now(&self) {
        unsafe {
            if IsWindow(self.hwnd).as_bool() {
                let _ = DestroyWindow(self.hwnd);
            }
        }
        pump_messages();
    }
}

impl Drop for TopmostTestTarget {
    fn drop(&mut self) {
        self.destroy_now();
        unsafe {
            let _ = UnregisterClassW(PCWSTR(self.class_wide.as_ptr()), self.hinstance);
        }
        pump_messages();
    }
}

fn expected_expanded_rect(target: HwndId, border_width_dip: u8) -> RectI32 {
    let bounds = get_extended_frame_bounds(target).expect("extended frame bounds");
    let dpi = get_dpi_for_hwnd(target);
    let pad = scale_dip_to_px(f32::from(border_width_dip), dpi).max(1);
    RectI32::new(
        bounds.left - pad,
        bounds.top - pad,
        bounds.right + pad,
        bounds.bottom + pad,
    )
}

fn z_order_distance(upper: HWND, lower: HWND) -> Option<usize> {
    let mut current = upper;
    for steps in 1..=256 {
        let next = unsafe { GetWindow(current, GW_HWNDNEXT) }.ok()?;
        if next == lower {
            return Some(steps);
        }
        if next.0.is_null() {
            return None;
        }
        current = next;
    }
    None
}

#[test]
fn outer_geometry_and_window_styles_match_extended_frame_bounds() {
    let _guard = WIN32_ZORDER_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    ensure_dpi_aware();

    let target = TopmostTestTarget::create(RectI32::new(140, 120, 500, 380), "Border Geometry");
    let target_ex_before = unsafe { GetWindowLongPtrW(target.hwnd, GWL_EXSTYLE) };

    let mut d2d = D2dContext::new().expect("D2dContext::new");
    let mut manager = BorderOverlayManager::new();
    let config = TopmostConfig {
        border_enabled: true,
        border_color: "#3B82F6".to_string(),
        border_width: 3,
        border_opacity: 0.9,
        adapt_rounded_corners: true,
        pause_when_maximized: true,
    };

    manager
        .sync_window_border(&mut d2d, target.id(), true, &config)
        .expect("sync_window_border");
    pump_messages();

    let border_id = manager
        .border_hwnd_for(target.id())
        .expect("border hwnd should be created");
    let border_hwnd = hwnd_from_id(border_id);

    assert_eq!(manager.active_visible_count(), 1);
    assert_eq!(manager.redraw_count_for(target.id()), Some(1));
    assert!(unsafe { IsWindow(border_hwnd).as_bool() });
    assert!(unsafe { IsWindowVisible(border_hwnd).as_bool() });
    assert_eq!(get_window_class_name(border_id), "LumaPane.TopmostBorder");

    let ex_style = WINDOW_EX_STYLE(unsafe { GetWindowLongPtrW(border_hwnd, GWL_EXSTYLE) } as u32);
    let required_ex =
        WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_TOPMOST;
    assert_eq!(ex_style & required_ex, required_ex);

    let border_rect = get_window_rect_raw(border_id).expect("border GetWindowRect");
    let expected_rect = expected_expanded_rect(target.id(), config.border_width);
    assert_eq!(border_rect, expected_rect);

    let target_ex_after = unsafe { GetWindowLongPtrW(target.hwnd, GWL_EXSTYLE) };
    assert_eq!(
        target_ex_after, target_ex_before,
        "BorderOverlayManager must never mutate external target GWL_EXSTYLE"
    );

    manager.shutdown_all();
    pump_messages();
    assert!(!unsafe { IsWindow(border_hwnd).as_bool() });
}

#[test]
fn behind_target_z_order_and_multi_window_stacking_place_each_border_directly_behind_its_target() {
    let _guard = WIN32_ZORDER_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    ensure_dpi_aware();

    let target_a = TopmostTestTarget::create(RectI32::new(120, 120, 440, 340), "Topmost A");
    let target_b = TopmostTestTarget::create(RectI32::new(220, 180, 540, 400), "Topmost B");

    // Ensure target_b sits directly above target_a in the TOPMOST band.
    unsafe {
        SetWindowPos(
            target_b.hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        )
        .expect("place B at topmost");
        SetWindowPos(
            target_a.hwnd,
            target_b.hwnd,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        )
        .expect("place A behind B");
    }
    pump_messages();

    let mut d2d = D2dContext::new().expect("D2dContext::new");
    let mut manager = BorderOverlayManager::new();
    let config = TopmostConfig::default();

    manager
        .sync_window_border(&mut d2d, target_b.id(), true, &config)
        .expect("sync B");
    manager
        .sync_window_border(&mut d2d, target_a.id(), true, &config)
        .expect("sync A");
    pump_messages();

    let border_b = hwnd_from_id(manager.border_hwnd_for(target_b.id()).expect("border B"));
    let border_a = hwnd_from_id(manager.border_hwnd_for(target_a.id()).expect("border A"));

    assert_eq!(manager.active_visible_count(), 2);
    assert_eq!(
        unsafe { GetWindow(target_b.hwnd, GW_HWNDNEXT) },
        Ok(border_b),
        "border_b must sit immediately behind target_b"
    );
    assert_eq!(
        unsafe { GetWindow(target_a.hwnd, GW_HWNDNEXT) },
        Ok(border_a),
        "border_a must sit immediately behind target_a"
    );
    assert!(
        z_order_distance(border_b, target_a.hwnd).is_some(),
        "border_b must remain above lower target_a in Z-order"
    );

    // Flip Z-order so target_a is now above target_b, then re-sync without redrawing pixels.
    unsafe {
        SetWindowPos(
            target_a.hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        )
        .expect("promote A above B");
        SetWindowPos(
            target_b.hwnd,
            target_a.hwnd,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        )
        .expect("place B behind A");
    }
    pump_messages();

    manager
        .sync_window_border(&mut d2d, target_a.id(), true, &config)
        .expect("resync A");
    manager
        .sync_window_border(&mut d2d, target_b.id(), true, &config)
        .expect("resync B");
    pump_messages();

    assert_eq!(
        unsafe { GetWindow(target_a.hwnd, GW_HWNDNEXT) },
        Ok(border_a)
    );
    assert_eq!(
        unsafe { GetWindow(target_b.hwnd, GW_HWNDNEXT) },
        Ok(border_b)
    );
    assert!(z_order_distance(border_a, target_b.hwnd).is_some());
    assert_eq!(manager.redraw_count_for(target_a.id()), Some(1));
    assert_eq!(manager.redraw_count_for(target_b.id()), Some(1));

    manager.shutdown_all();
}

#[test]
fn render_cache_reuses_surface_on_translation_and_invalidates_on_style_or_resize() {
    let _guard = WIN32_ZORDER_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    ensure_dpi_aware();

    let target = TopmostTestTarget::create(RectI32::new(150, 140, 470, 360), "Border Cache Target");
    let mut d2d = D2dContext::new().expect("D2dContext::new");
    let mut manager = BorderOverlayManager::new();
    let mut config = TopmostConfig {
        border_enabled: true,
        border_color: "#3B82F6".to_string(),
        border_width: 2,
        border_opacity: 0.9,
        adapt_rounded_corners: true,
        pause_when_maximized: true,
    };

    manager
        .sync_window_border(&mut d2d, target.id(), true, &config)
        .expect("initial sync");
    pump_messages();

    let border_id = manager.border_hwnd_for(target.id()).expect("border hwnd");
    assert_eq!(manager.redraw_count_for(target.id()), Some(1));

    let raw_before = get_window_rect_raw(target.id()).expect("raw rect before move");
    unsafe {
        SetWindowPos(
            target.hwnd,
            HWND::default(),
            raw_before.left + 80,
            raw_before.top + 50,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        )
        .expect("translate target window");
    }
    pump_messages();

    manager
        .sync_window_border(&mut d2d, target.id(), true, &config)
        .expect("sync after pure translation");
    pump_messages();

    assert_eq!(
        manager.redraw_count_for(target.id()),
        Some(1),
        "pure translation must hit render cache with 0 Direct2D redraws"
    );
    assert_eq!(
        get_window_rect_raw(border_id).expect("border rect after translation"),
        expected_expanded_rect(target.id(), config.border_width)
    );
    assert_eq!(
        unsafe { GetWindow(target.hwnd, GW_HWNDNEXT) },
        Ok(hwnd_from_id(border_id))
    );

    // Changing border_width must invalidate render cache and trigger a redraw.
    config.border_width = 5;
    manager
        .sync_window_border(&mut d2d, target.id(), true, &config)
        .expect("sync after border_width change");
    pump_messages();
    assert_eq!(manager.redraw_count_for(target.id()), Some(2));
    assert_eq!(
        get_window_rect_raw(border_id).expect("border rect after width change"),
        expected_expanded_rect(target.id(), config.border_width)
    );

    // Resizing target must invalidate render cache and trigger a redraw.
    let raw_before_resize = get_window_rect_raw(target.id()).expect("raw rect before resize");
    unsafe {
        SetWindowPos(
            target.hwnd,
            HWND::default(),
            0,
            0,
            raw_before_resize.width() + 70,
            raw_before_resize.height() + 45,
            SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
        )
        .expect("resize target window");
    }
    pump_messages();

    manager
        .sync_window_border(&mut d2d, target.id(), true, &config)
        .expect("sync after resize");
    pump_messages();
    assert_eq!(manager.redraw_count_for(target.id()), Some(3));
    assert_eq!(
        get_window_rect_raw(border_id).expect("border rect after resize"),
        expected_expanded_rect(target.id(), config.border_width)
    );

    // Changing color and opacity must also invalidate cache.
    config.border_color = "#10B981".to_string();
    manager
        .sync_window_border(&mut d2d, target.id(), true, &config)
        .expect("sync after color change");
    assert_eq!(manager.redraw_count_for(target.id()), Some(4));

    config.border_opacity = 0.5;
    manager
        .sync_window_border(&mut d2d, target.id(), true, &config)
        .expect("sync after opacity change");
    assert_eq!(manager.redraw_count_for(target.id()), Some(5));

    manager.shutdown_all();
}

#[test]
fn minimize_maximize_config_updates_and_destroy_cleanly_hide_or_prune_borders() {
    let _guard = WIN32_ZORDER_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    ensure_dpi_aware();

    let target = TopmostTestTarget::create(RectI32::new(160, 140, 520, 400), "Lifecycle Target");
    let mut d2d = D2dContext::new().expect("D2dContext::new");
    let mut manager = BorderOverlayManager::new();
    let mut config = TopmostConfig {
        border_enabled: true,
        border_color: "#3B82F6".to_string(),
        border_width: 2,
        border_opacity: 0.9,
        adapt_rounded_corners: true,
        pause_when_maximized: true,
    };

    manager
        .sync_window_border(&mut d2d, target.id(), true, &config)
        .expect("initial sync");
    pump_messages();

    let border_id = manager.border_hwnd_for(target.id()).expect("border hwnd");
    let border_hwnd = hwnd_from_id(border_id);
    assert_eq!(manager.active_visible_count(), 1);

    // Minimize hides the border.
    unsafe {
        let _ = ShowWindow(target.hwnd, SW_MINIMIZE);
    }
    pump_messages();
    manager
        .sync_window_border(&mut d2d, target.id(), true, &config)
        .expect("sync while minimized");
    pump_messages();
    assert_eq!(manager.active_visible_count(), 0);
    assert!(!unsafe { IsWindowVisible(border_hwnd).as_bool() });

    // Restore brings the border back cleanly.
    unsafe {
        let _ = ShowWindow(target.hwnd, SW_RESTORE);
    }
    pump_messages();
    manager
        .sync_window_border(&mut d2d, target.id(), true, &config)
        .expect("sync after restore");
    pump_messages();
    assert_eq!(manager.active_visible_count(), 1);
    assert!(unsafe { IsWindowVisible(border_hwnd).as_bool() });

    // Maximize with pause_when_maximized = true auto-hides the border.
    unsafe {
        let _ = ShowWindow(target.hwnd, SW_MAXIMIZE);
    }
    pump_messages();
    manager
        .sync_window_border(&mut d2d, target.id(), true, &config)
        .expect("sync while maximized with pause enabled");
    pump_messages();
    assert_eq!(manager.active_visible_count(), 0);
    assert!(!unsafe { IsWindowVisible(border_hwnd).as_bool() });

    // Disabling pause_when_maximized allows the border while maximized.
    config.pause_when_maximized = false;
    manager
        .sync_window_border(&mut d2d, target.id(), true, &config)
        .expect("sync while maximized with pause disabled");
    pump_messages();
    assert_eq!(manager.active_visible_count(), 1);

    // Restore window and verify on_config_updated hides all borders when disabled.
    unsafe {
        let _ = ShowWindow(target.hwnd, SW_RESTORE);
    }
    pump_messages();
    config.pause_when_maximized = true;
    config.border_enabled = false;
    manager
        .on_config_updated(&mut d2d, &[target.id()], &config)
        .expect("on_config_updated disabled");
    pump_messages();
    assert_eq!(manager.active_visible_count(), 0);
    assert!(!unsafe { IsWindowVisible(border_hwnd).as_bool() });

    // Re-enable via on_config_updated and verify hide_window_border works explicitly.
    config.border_enabled = true;
    manager
        .on_config_updated(&mut d2d, &[target.id()], &config)
        .expect("on_config_updated re-enabled");
    pump_messages();
    assert_eq!(manager.active_visible_count(), 1);

    manager
        .hide_window_border(target.id())
        .expect("hide_window_border");
    pump_messages();
    assert_eq!(manager.active_visible_count(), 0);

    // Re-show, then remove via stale pruning in on_config_updated.
    manager
        .sync_window_border(&mut d2d, target.id(), true, &config)
        .expect("re-show before stale prune");
    let stale_border_hwnd = hwnd_from_id(manager.border_hwnd_for(target.id()).expect("border"));
    manager
        .on_config_updated(&mut d2d, &[], &config)
        .expect("prune stale border");
    pump_messages();
    assert!(manager.border_hwnd_for(target.id()).is_none());
    assert!(!unsafe { IsWindow(stale_border_hwnd).as_bool() });

    // Recreate border, then destroy target and verify sync_window_border prunes and destroys it.
    manager
        .sync_window_border(&mut d2d, target.id(), true, &config)
        .expect("recreate border before target destroy");
    let old_border_hwnd = hwnd_from_id(manager.border_hwnd_for(target.id()).expect("border"));
    assert!(unsafe { IsWindow(old_border_hwnd).as_bool() });

    target.destroy_now();
    manager
        .sync_window_border(&mut d2d, target.id(), true, &config)
        .expect("sync after target destroyed");
    pump_messages();

    assert!(manager.border_hwnd_for(target.id()).is_none());
    assert_eq!(manager.active_visible_count(), 0);
    assert!(!unsafe { IsWindow(old_border_hwnd).as_bool() });
}
