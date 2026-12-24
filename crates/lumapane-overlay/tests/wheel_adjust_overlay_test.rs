//! Real Win32 integration tests for zero-hook [`WheelAdjustOverlay`] (visible bubble + hidden
//! invisible-capture mode, hold release, toggle timeout/click, middle-click reset, and VK parsing).

use lumapane_core::{
    parse_and_normalize_hotkey, AppConfig, OverlayConfigMutation, WheelAdjustTarget,
    WheelPrecision, WheelTriggerMode, WindowAction,
};
use lumapane_overlay::{D2dContext, WheelAdjustOverlay};
use lumapane_win32::{
    hwnd_from_id, id_from_hwnd, parsed_hotkey_to_hold_spec, WindowStateRegistry,
};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindowLongPtrW, RegisterClassW,
    SendMessageW, ShowWindow, UnregisterClassW, GWL_EXSTYLE, SW_SHOWNOACTIVATE, WINDOW_EX_STYLE,
    WM_LBUTTONDOWN, WM_MBUTTONDOWN, WM_MOUSEWHEEL, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_OVERLAPPEDWINDOW,
};

struct TargetWinGuard {
    hwnd: HWND,
    class_wide: Vec<u16>,
    hinstance: HINSTANCE,
}

impl TargetWinGuard {
    fn create(title: &str) -> Self {
        let hinstance: HINSTANCE = unsafe { GetModuleHandleW(None).unwrap().into() };
        let class_name = format!(
            "LumaPaneWheelTestTarget_{}_{}",
            std::process::id(),
            title.len()
        );
        let class_wide: Vec<u16> = class_name.encode_utf16().chain(Some(0)).collect();
        let title_wide: Vec<u16> = title.encode_utf16().chain(Some(0)).collect();

        let wc = WNDCLASSW {
            lpfnWndProc: Some(target_wnd_proc),
            hInstance: hinstance,
            lpszClassName: PCWSTR(class_wide.as_ptr()),
            ..Default::default()
        };
        unsafe {
            let _ = RegisterClassW(&wc);
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                PCWSTR(class_wide.as_ptr()),
                PCWSTR(title_wide.as_ptr()),
                WS_OVERLAPPEDWINDOW,
                160,
                160,
                420,
                320,
                HWND::default(),
                None,
                hinstance,
                None,
            )
            .expect("create target window");
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            Self {
                hwnd,
                class_wide,
                hinstance,
            }
        }
    }
}

impl Drop for TargetWinGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
            let _ = UnregisterClassW(PCWSTR(self.class_wide.as_ptr()), self.hinstance);
        }
    }
}

unsafe extern "system" fn target_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

fn wheel_wparam(delta: i16) -> WPARAM {
    WPARAM(((delta as u16) as usize) << 16)
}

#[test]
fn wheel_adjust_overlay_supports_visible_and_hidden_bubble_hold_and_toggle_modes() {
    let parsed_combo = parse_and_normalize_hotkey("Ctrl+Alt+W")
        .unwrap()
        .expect("parse Ctrl+Alt+W");
    let hold_spec = parsed_hotkey_to_hold_spec(&parsed_combo);
    assert_eq!(hold_spec.modifier_vks, vec![0x11, 0x12]);
    assert_eq!(hold_spec.primary_vk, Some(b'W' as u16));

    let parsed_fn = parse_and_normalize_hotkey("F9").unwrap().expect("parse F9");
    let fn_spec = parsed_hotkey_to_hold_spec(&parsed_fn);
    assert!(fn_spec.modifier_vks.is_empty());
    assert_eq!(fn_spec.primary_vk, Some(0x78));

    let target = TargetWinGuard::create("WheelTarget");
    let target_id = id_from_hwnd(target.hwnd);
    let mut d2d = D2dContext::new().expect("init d2d");
    let registry = WindowStateRegistry::with_in_memory_ledger();
    let mut cfg = AppConfig::default();
    cfg.wheel_adjust.show_bubble = true;
    cfg.wheel_adjust.trigger_mode = WheelTriggerMode::Hold;

    let mut overlay = WheelAdjustOverlay::new();
    overlay
        .trigger_session(
            &mut d2d,
            100,
            Some(target_id),
            WheelAdjustTarget::Opacity,
            WheelPrecision::Fine,
            hold_spec.clone(),
            (320, 280),
            &cfg,
            &registry,
        )
        .expect("trigger visible wheel session");
    assert!(overlay.is_active());

    let ov_hwnd = hwnd_from_id(overlay.overlay_hwnd().expect("overlay hwnd created"));
    let ex_style = unsafe { GetWindowLongPtrW(ov_hwnd, GWL_EXSTYLE) } as u32;
    assert_ne!(ex_style & WS_EX_LAYERED.0, 0);
    assert_ne!(ex_style & WS_EX_TOOLWINDOW.0, 0);
    assert_ne!(ex_style & WS_EX_NOACTIVATE.0, 0);

    // Send real WM_MOUSEWHEEL down notch (-120) -> fine step (-2%)
    unsafe {
        let _ = SendMessageW(ov_hwnd, WM_MOUSEWHEEL, wheel_wparam(-120), LPARAM(0));
    }
    let out = overlay
        .tick_with_hold_override(&mut d2d, 116, (320, 280), &cfg, &registry, true)
        .expect("tick wheel down");
    assert_eq!(
        out.window_actions,
        vec![(target_id, WindowAction::AdjustOpacityPercent(-2))]
    );

    // Switch bubble OFF (invisible capture pad) -> WM_MOUSEWHEEL still consumed & middle-click resets!
    cfg.wheel_adjust.show_bubble = false;
    unsafe {
        let _ = SendMessageW(ov_hwnd, WM_MOUSEWHEEL, wheel_wparam(-240), LPARAM(0));
    }
    let out_hidden = overlay
        .tick_with_hold_override(&mut d2d, 132, (325, 285), &cfg, &registry, true)
        .expect("tick hidden bubble wheel");
    assert_eq!(
        out_hidden.window_actions,
        vec![(target_id, WindowAction::AdjustOpacityPercent(-4))]
    );

    unsafe {
        let _ = SendMessageW(ov_hwnd, WM_MBUTTONDOWN, WPARAM(0), LPARAM(0));
    }
    let out_reset = overlay
        .tick_with_hold_override(&mut d2d, 148, (325, 285), &cfg, &registry, true)
        .expect("tick middle click reset");
    assert_eq!(
        out_reset.window_actions,
        vec![(target_id, WindowAction::ResetOpacity)]
    );

    // Releasing hold key dismisses session cleanly
    let _ = overlay
        .tick_with_hold_override(&mut d2d, 164, (325, 285), &cfg, &registry, false)
        .expect("tick hold release");
    assert!(!overlay.is_active());

    // Toggle mode: scroll paper warmth -> emits PaperTint enable + SetPaperWarmth, left click dismisses
    cfg.wheel_adjust.trigger_mode = WheelTriggerMode::Toggle;
    cfg.wheel_adjust.toggle_idle_timeout_ms = 1500;
    overlay
        .trigger_session(
            &mut d2d,
            200,
            Some(target_id),
            WheelAdjustTarget::PaperWarmth,
            WheelPrecision::Coarse,
            hold_spec,
            (320, 280),
            &cfg,
            &registry,
        )
        .expect("trigger toggle paper warmth session");
    assert!(overlay.is_active());

    let ov_hwnd = hwnd_from_id(overlay.overlay_hwnd().expect("overlay hwnd"));
    unsafe {
        let _ = SendMessageW(ov_hwnd, WM_MOUSEWHEEL, wheel_wparam(120), LPARAM(0));
    }
    let out_paper = overlay
        .tick_with_hold_override(&mut d2d, 216, (320, 280), &cfg, &registry, false)
        .expect("tick paper warmth up");
    assert!(out_paper
        .config_mutations
        .contains(&OverlayConfigMutation::SetPaperWarmth(
            cfg.filters.paper_warmth + 10
        )));

    unsafe {
        let _ = SendMessageW(ov_hwnd, WM_LBUTTONDOWN, WPARAM(0), LPARAM(0));
    }
    let _ = overlay
        .tick_with_hold_override(&mut d2d, 232, (320, 280), &cfg, &registry, false)
        .expect("tick toggle click dismiss");
    assert!(!overlay.is_active());

    overlay.shutdown_all();
}
