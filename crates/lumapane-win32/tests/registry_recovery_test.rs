use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Once;
use std::time::{SystemTime, UNIX_EPOCH};

use lumapane_core::{
    HwndId, OriginalWindowSnapshot, RecoveryLedger, RecoveryLedgerStore, RectI32,
    WindowShaderEffects,
};
use lumapane_win32::dpi::{get_virtual_screen_bounds, hwnd_from_id, id_from_hwnd};
use lumapane_win32::error::Win32Error;
use lumapane_win32::registry::{
    alpha_to_percent, percent_to_alpha, reconcile_crash_ledger_on_startup, WindowStateRegistry,
};
use lumapane_win32::window::{get_window_process_info, get_window_rect_raw, is_window_visible};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetGuiResources, GR_GDIOBJECTS, GR_USEROBJECTS,
};
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetLayeredWindowAttributes,
    GetWindowLongPtrW, PeekMessageW, RegisterClassW, SetLayeredWindowAttributes, SetWindowLongPtrW,
    SetWindowPos, ShowWindow, TranslateMessage, UnregisterClassW, CS_HREDRAW, CS_VREDRAW,
    GWL_EXSTYLE, LAYERED_WINDOW_ATTRIBUTES_FLAGS, LWA_ALPHA, MSG, PM_REMOVE, SWP_FRAMECHANGED,
    SWP_NOACTIVATE, SWP_NOZORDER, SW_SHOWNOACTIVATE, WINDOW_EX_STYLE, WINDOW_STYLE, WNDCLASSW,
    WS_EX_APPWINDOW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_OVERLAPPEDWINDOW,
};

static DPI_INIT: Once = Once::new();
static CLASS_SEQ: AtomicU64 = AtomicU64::new(1);
static TEMP_DIR_SEQ: AtomicU64 = AtomicU64::new(1);

fn ensure_dpi_aware() {
    DPI_INIT.call_once(|| unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    });
}

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe extern "system" fn test_wnd_proc(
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

struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    fn new(prefix: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let seq = TEMP_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "lumapane_win32_reg_{prefix}_{}_{}_{}",
            std::process::id(),
            nanos,
            seq
        ));
        fs::create_dir_all(&path).expect("create temporary ledger test directory");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }

    fn ledger_store(&self) -> RecoveryLedgerStore {
        RecoveryLedgerStore::new(self.path().join("recovery_ledger.json"))
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

struct TestWindow {
    hwnd: HWND,
    class_wide: Vec<u16>,
    hinstance: HINSTANCE,
}

impl TestWindow {
    fn create_overlapped(title: &str, extra_ex_style: WINDOW_EX_STYLE, bounds: RectI32) -> Self {
        Self::create(
            "LumaPaneRegTest",
            title,
            WS_OVERLAPPEDWINDOW,
            WS_EX_NOACTIVATE | extra_ex_style,
            bounds,
            true,
        )
    }

    fn create(
        class_prefix: &str,
        title: &str,
        style: WINDOW_STYLE,
        ex_style: WINDOW_EX_STYLE,
        bounds: RectI32,
        show: bool,
    ) -> Self {
        ensure_dpi_aware();
        let seq = CLASS_SEQ.fetch_add(1, Ordering::Relaxed);
        let class_name = format!("{class_prefix}_{}_{}", std::process::id(), seq);
        let class_wide = to_wide_null(&class_name);
        let title_wide = to_wide_null(title);

        let hinstance = unsafe {
            let module = GetModuleHandleW(PCWSTR::null()).expect("GetModuleHandleW failed");
            HINSTANCE(module.0)
        };

        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(test_wnd_proc),
            hInstance: hinstance,
            lpszClassName: PCWSTR(class_wide.as_ptr()),
            ..Default::default()
        };

        let atom = unsafe { RegisterClassW(&wc) };
        assert_ne!(atom, 0, "RegisterClassW failed for class {class_name}");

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

        if show {
            unsafe {
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                let _ = SetWindowPos(
                    hwnd,
                    HWND::default(),
                    bounds.left,
                    bounds.top,
                    bounds.width(),
                    bounds.height(),
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            pump_messages();
        }

        Self {
            hwnd,
            class_wide,
            hinstance,
        }
    }

    fn id(&self) -> HwndId {
        id_from_hwnd(self.hwnd)
    }

    fn ex_style(&self) -> u32 {
        (unsafe { GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE) }) as u32
    }

    fn has_ex_flag(&self, flag: WINDOW_EX_STYLE) -> bool {
        (self.ex_style() & flag.0) != 0
    }

    fn layered_alpha(&self) -> Option<u8> {
        let mut cr_key = COLORREF(0);
        let mut alpha: u8 = 0;
        let mut flags = LAYERED_WINDOW_ATTRIBUTES_FLAGS(0);
        let res = unsafe {
            GetLayeredWindowAttributes(
                self.hwnd,
                Some(&mut cr_key),
                Some(&mut alpha),
                Some(&mut flags),
            )
        };
        if res.is_ok() && (flags.0 & LWA_ALPHA.0) != 0 {
            Some(alpha)
        } else {
            None
        }
    }
}

impl Drop for TestWindow {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
            pump_messages();
            let _ = UnregisterClassW(PCWSTR(self.class_wide.as_ptr()), self.hinstance);
        }
    }
}

#[test]
fn alpha_percentage_helpers_clamp_and_round_accurately() {
    assert_eq!(percent_to_alpha(0), 8);
    assert_eq!(percent_to_alpha(3), 8);
    assert_eq!(percent_to_alpha(10), 26);
    assert_eq!(percent_to_alpha(60), 153);
    assert_eq!(percent_to_alpha(75), 191);
    assert_eq!(percent_to_alpha(100), 255);
    assert_eq!(percent_to_alpha(200), 255);

    assert_eq!(alpha_to_percent(0), 3);
    assert_eq!(alpha_to_percent(8), 3);
    assert_eq!(alpha_to_percent(26), 10);
    assert_eq!(alpha_to_percent(153), 60);
    assert_eq!(alpha_to_percent(191), 75);
    assert_eq!(alpha_to_percent(255), 100);
}

#[test]
fn invalid_window_handle_returns_typed_error() {
    let temp = TempDirGuard::new("invalid_hwnd");
    let mut registry = WindowStateRegistry::new(temp.ledger_store()).expect("initialize registry");
    let bogus = HwndId::from_raw(0);

    assert!(matches!(
        registry.set_topmost(bogus, true, true),
        Err(Win32Error::InvalidWindow(id)) if id == bogus
    ));
    assert!(matches!(
        registry.set_opacity_alpha(bogus, 180),
        Err(Win32Error::InvalidWindow(id)) if id == bogus
    ));
    assert!(matches!(
        registry.set_click_through(bogus, true),
        Err(Win32Error::InvalidWindow(id)) if id == bogus
    ));
    assert!(matches!(
        registry.enter_pip_keepalive_hide(bogus),
        Err(Win32Error::InvalidWindow(id)) if id == bogus
    ));
}

#[test]
fn topmost_toggle_maximize_autopause_resume_and_untop_all() {
    let temp = TempDirGuard::new("topmost_autopause");
    let store = temp.ledger_store();
    let mut registry = WindowStateRegistry::new(store.clone()).expect("initialize registry");

    let win = TestWindow::create_overlapped(
        "LumaPane TopMost Test",
        WINDOW_EX_STYLE(0),
        RectI32::new(100, 100, 620, 440),
    );
    let id = win.id();
    assert!(!win.has_ex_flag(WS_EX_TOPMOST));

    // Enable topmost via toggle
    let before_ex = win.ex_style();
    let effective = registry
        .toggle_topmost(id, true)
        .expect("enable topmost succeeds");
    let after_ex = win.ex_style();
    assert!(effective);
    assert!(
        win.has_ex_flag(WS_EX_TOPMOST),
        "expected WS_EX_TOPMOST (0x{:X}) in after_ex=0x{:X} (before_ex=0x{:X})",
        WS_EX_TOPMOST.0,
        after_ex,
        before_ex
    );

    let entry = registry.entry(id).expect("entry registered");
    assert!(entry.topmost_enabled);
    assert!(!entry.topmost_paused_by_maximize);
    assert!(entry.is_effectively_topmost());
    assert!(!entry.original.had_topmost);

    let on_disk = store.load_or_empty().expect("read disk ledger");
    assert_eq!(on_disk.entries.len(), 1);
    assert_eq!(on_disk.entries[0].hwnd, id.as_i64());

    // Maximize auto-pause clears WS_EX_TOPMOST while preserving topmost_enabled
    let transition = registry
        .apply_maximized_state(id, true, true)
        .expect("apply maximize pause");
    assert_eq!(transition, Some(false));
    assert!(!win.has_ex_flag(WS_EX_TOPMOST));

    let paused_entry = registry
        .entry(id)
        .expect("entry remains managed while paused");
    assert!(paused_entry.topmost_enabled);
    assert!(paused_entry.topmost_paused_by_maximize);
    assert!(!paused_entry.is_effectively_topmost());

    // Idempotent when already paused
    assert_eq!(
        registry
            .apply_maximized_state(id, true, true)
            .expect("repeat maximize state"),
        None
    );

    // Un-maximize auto-resume restores WS_EX_TOPMOST
    let resumed = registry
        .apply_maximized_state(id, false, true)
        .expect("resume after restore from maximize");
    assert_eq!(resumed, Some(true));
    assert!(win.has_ex_flag(WS_EX_TOPMOST));
    assert!(registry.entry(id).unwrap().is_effectively_topmost());

    // Real IsZoomed check on unmaximized window produces no transition
    assert_eq!(
        registry
            .on_window_maximize_check(id, true)
            .expect("real IsZoomed check"),
        None
    );

    // Disable topmost prunes entry from registry and disk ledger
    let after_off = registry
        .toggle_topmost(id, true)
        .expect("disable topmost succeeds");
    assert!(!after_off);
    assert!(!win.has_ex_flag(WS_EX_TOPMOST));
    assert!(registry.entry(id).is_none());
    assert!(store.load_or_empty().unwrap().entries.is_empty());

    // Verify untop_all_windows across multiple windows (including a natively topmost window)
    let native_top = TestWindow::create_overlapped(
        "LumaPane Native TopMost Test",
        WS_EX_TOPMOST,
        RectI32::new(140, 140, 600, 460),
    );
    assert!(native_top.has_ex_flag(WS_EX_TOPMOST));

    registry.set_topmost(id, true, true).unwrap();
    registry.set_topmost(native_top.id(), true, true).unwrap();

    let mut affected = registry.untop_all_windows();
    affected.sort();
    let mut expected = vec![id, native_top.id()];
    expected.sort();
    assert_eq!(affected, expected);

    assert!(!win.has_ex_flag(WS_EX_TOPMOST));
    assert!(
        native_top.has_ex_flag(WS_EX_TOPMOST),
        "window that originally had WS_EX_TOPMOST must preserve it when LumaPane topmost is disabled"
    );
    assert_eq!(registry.stats().managed_window_count, 0);
}

#[test]
fn native_ws_ex_layered_preserved_and_plain_window_stripped_on_disable() {
    let temp = TempDirGuard::new("layered_preservation");
    let store = temp.ledger_store();
    let mut registry = WindowStateRegistry::new(store.clone()).expect("initialize registry");

    // 1) Pre-configured WS_EX_LAYERED window with initial_alpha = 210 BEFORE registry touches it
    let pre_layered = TestWindow::create_overlapped(
        "LumaPane Native Layered Window",
        WINDOW_EX_STYLE(0),
        RectI32::new(130, 130, 640, 450),
    );
    unsafe {
        let cur = GetWindowLongPtrW(pre_layered.hwnd, GWL_EXSTYLE);
        SetWindowLongPtrW(
            pre_layered.hwnd,
            GWL_EXSTYLE,
            cur | (WS_EX_LAYERED.0 as isize),
        );
        SetLayeredWindowAttributes(pre_layered.hwnd, COLORREF(0), 210, LWA_ALPHA)
            .expect("pre-configure initial alpha 210");
    }
    assert!(pre_layered.has_ex_flag(WS_EX_LAYERED));
    assert_eq!(pre_layered.layered_alpha(), Some(210));

    // Apply LumaPane 60% opacity (alpha 153)
    let alpha_60 = percent_to_alpha(60);
    registry
        .set_opacity_alpha(pre_layered.id(), alpha_60)
        .expect("apply 60% opacity");
    assert!(pre_layered.has_ex_flag(WS_EX_LAYERED));
    assert_eq!(pre_layered.layered_alpha(), Some(alpha_60));

    let entry = registry.entry(pre_layered.id()).expect("entry tracked");
    assert!(entry.original.had_layered);
    assert_eq!(entry.original.initial_alpha, 210);
    assert!(entry.opacity_enabled);
    assert_eq!(entry.target_alpha, alpha_60);

    // 16ms hover interpolation updates live alpha without rewriting disk ledger
    let ledger_before_tick = fs::read_to_string(store.ledger_path()).expect("read raw ledger");
    registry
        .apply_hover_interpolated_alpha(pre_layered.id(), 245, true)
        .expect("hover interpolated tick");
    assert_eq!(pre_layered.layered_alpha(), Some(245));
    assert_eq!(registry.entry(pre_layered.id()).unwrap().current_alpha, 245);
    assert!(registry.entry(pre_layered.id()).unwrap().hover_restored);
    let ledger_after_tick = fs::read_to_string(store.ledger_path()).expect("read raw ledger");
    assert_eq!(
        ledger_before_tick, ledger_after_tick,
        "16ms hover animation ticks must not rewrite recovery_ledger.json on disk"
    );

    // Disable LumaPane opacity -> WS_EX_LAYERED MUST remain set and alpha restored to 210
    registry
        .set_opacity_alpha(pre_layered.id(), 255)
        .expect("disable LumaPane opacity override");
    assert!(
        pre_layered.has_ex_flag(WS_EX_LAYERED),
        "native WS_EX_LAYERED must be preserved"
    );
    assert_eq!(
        pre_layered.layered_alpha(),
        Some(210),
        "initial alpha 210 must be restored"
    );
    assert!(registry.entry(pre_layered.id()).is_none());
    assert!(store.load_or_empty().unwrap().entries.is_empty());

    // 2) Plain window without initial WS_EX_LAYERED -> disabling opacity strips WS_EX_LAYERED & prunes
    let plain = TestWindow::create_overlapped(
        "LumaPane Plain Window",
        WINDOW_EX_STYLE(0),
        RectI32::new(160, 160, 680, 480),
    );
    assert!(!plain.has_ex_flag(WS_EX_LAYERED));

    let preset_on = registry
        .toggle_opacity_preset(plain.id(), 75)
        .expect("enable preset opacity");
    assert!(preset_on);
    assert!(plain.has_ex_flag(WS_EX_LAYERED));
    assert_eq!(plain.layered_alpha(), Some(percent_to_alpha(75)));

    // Below-3% alpha clamps safely to 8 (MIN_EFFECTIVE_ALPHA)
    registry
        .set_opacity_alpha(plain.id(), 5)
        .expect("clamp low alpha");
    assert_eq!(plain.layered_alpha(), Some(8));

    // Step-based opacity adjustment supports coarse/fine deltas and respects the 3%..=100% floor/ceiling
    let raised = registry
        .adjust_opacity_percent(plain.id(), 2)
        .expect("fine step opacity up from 3% to 5%");
    assert_eq!(raised, 5);
    assert_eq!(plain.layered_alpha(), Some(percent_to_alpha(5)));

    let floored = registry
        .adjust_opacity_percent(plain.id(), -10)
        .expect("coarse step opacity down clamps to 3%");
    assert_eq!(floored, 3);
    assert_eq!(plain.layered_alpha(), Some(8));

    // Disable opacity -> WS_EX_LAYERED stripped and entry pruned
    registry
        .set_opacity_alpha(plain.id(), 255)
        .expect("reset plain window opacity");
    assert!(
        !plain.has_ex_flag(WS_EX_LAYERED),
        "WS_EX_LAYERED must be stripped from originally non-layered window"
    );
    assert!(registry.entry(plain.id()).is_none());
    assert!(store.load_or_empty().unwrap().entries.is_empty());
}

#[test]
fn click_through_sets_layered_and_transparent_and_restore_all_resets_everything() {
    let temp = TempDirGuard::new("click_through_restore_all");
    let store = temp.ledger_store();
    let mut registry = WindowStateRegistry::new(store.clone()).expect("initialize registry");

    let win_a = TestWindow::create_overlapped(
        "LumaPane ClickThrough A",
        WINDOW_EX_STYLE(0),
        RectI32::new(100, 120, 560, 420),
    );
    let win_b = TestWindow::create_overlapped(
        "LumaPane ClickThrough B",
        WINDOW_EX_STYLE(0),
        RectI32::new(200, 180, 680, 480),
    );
    let win_c = TestWindow::create_overlapped(
        "LumaPane Ephemeral C",
        WINDOW_EX_STYLE(0),
        RectI32::new(240, 220, 620, 460),
    );

    // Enable click-through on win_a -> must set BOTH WS_EX_TRANSPARENT and WS_EX_LAYERED + LWA_ALPHA 255
    assert!(registry.toggle_click_through(win_a.id()).unwrap());
    assert!(win_a.has_ex_flag(WS_EX_TRANSPARENT));
    assert!(win_a.has_ex_flag(WS_EX_LAYERED));
    assert_eq!(win_a.layered_alpha(), Some(255));
    registry.set_topmost(win_a.id(), true, true).unwrap();
    registry
        .set_shader_effects(
            win_a.id(),
            WindowShaderEffects {
                smart_dark: true,
                ..Default::default()
            },
        )
        .unwrap();

    // Combine opacity + click-through + manual anchor on win_b
    registry.set_opacity_alpha(win_b.id(), 140).unwrap();
    registry.set_click_through(win_b.id(), true).unwrap();
    registry.set_manual_anchor(win_b.id(), true).unwrap();
    assert!(win_b.has_ex_flag(WS_EX_TRANSPARENT));
    assert!(win_b.has_ex_flag(WS_EX_LAYERED));
    assert_eq!(win_b.layered_alpha(), Some(140));

    // Disabling click-through while opacity is still active keeps WS_EX_LAYERED & alpha 140
    assert!(!registry.set_click_through(win_b.id(), false).unwrap());
    assert!(!win_b.has_ex_flag(WS_EX_TRANSPARENT));
    assert!(win_b.has_ex_flag(WS_EX_LAYERED));
    assert_eq!(win_b.layered_alpha(), Some(140));
    registry.set_click_through(win_b.id(), true).unwrap();

    // Destroy win_c externally and verify on_window_destroyed cleans up without touching dead HWND
    let id_c = win_c.id();
    registry.set_acrylic_mode(id_c, true, 78).unwrap();
    assert_eq!(registry.stats().managed_window_count, 3);
    drop(win_c);
    assert!(registry.on_window_destroyed(id_c));
    assert!(!registry.on_window_destroyed(id_c));

    let stats = registry.stats();
    assert_eq!(stats.managed_window_count, 2);
    assert_eq!(stats.topmost_window_count, 1);
    assert_eq!(stats.opaque_modified_count, 1);
    assert_eq!(stats.click_through_count, 2);
    assert_eq!(stats.anchor_count, 1);
    assert_eq!(stats.filter_overlay_count, 1);

    // Full restore resets all windows 100% to baseline and clears recovery_ledger.json
    let restored = registry.restore_all_windows();
    assert_eq!(restored, 2);

    assert!(!win_a.has_ex_flag(WS_EX_TOPMOST));
    assert!(!win_a.has_ex_flag(WS_EX_TRANSPARENT));
    assert!(!win_a.has_ex_flag(WS_EX_LAYERED));

    assert!(!win_b.has_ex_flag(WS_EX_TRANSPARENT));
    assert!(!win_b.has_ex_flag(WS_EX_LAYERED));

    assert_eq!(registry.entries().count(), 0);
    assert!(store.load_or_empty().unwrap().entries.is_empty());
}

#[test]
fn crash_recovery_reconciles_matching_identity_and_skips_recycled_hwnd() {
    let temp = TempDirGuard::new("crash_reconciliation");
    let store = temp.ledger_store();

    // Scenario A: (hwnd, pid, exe_name) all match -> residual transparent/layered/topmost restored
    let win_match = TestWindow::create_overlapped(
        "LumaPane Crash Victim",
        WINDOW_EX_STYLE(0),
        RectI32::new(110, 130, 550, 430),
    );
    let id_match = win_match.id();
    let proc_info = get_window_process_info(id_match).expect("resolve live process info");

    unsafe {
        let cur = GetWindowLongPtrW(win_match.hwnd, GWL_EXSTYLE);
        SetWindowLongPtrW(
            win_match.hwnd,
            GWL_EXSTYLE,
            cur | ((WS_EX_TRANSPARENT.0 | WS_EX_LAYERED.0) as isize),
        );
        SetLayeredWindowAttributes(win_match.hwnd, COLORREF(0), 120, LWA_ALPHA)
            .expect("dirty alpha");
    }
    assert!(win_match.has_ex_flag(WS_EX_TRANSPARENT));
    assert!(win_match.has_ex_flag(WS_EX_LAYERED));

    let mut crash_ledger = RecoveryLedger::default();
    crash_ledger.record_first_touch(OriginalWindowSnapshot {
        hwnd: id_match.as_i64(),
        pid: proc_info.pid,
        exe_name: proc_info.exe_name.clone(),
        had_topmost: false,
        had_layered: false,
        had_transparent: false,
        had_toolwindow: Some(false),
        had_appwindow: Some(false),
        initial_alpha: 255,
        saved_rect: None,
        taskbar_removed: false,
    });
    store
        .save(&crash_ledger)
        .expect("write simulated crash ledger");

    let recovered =
        reconcile_crash_ledger_on_startup(&store).expect("reconcile matching crash ledger");
    assert_eq!(recovered, 1);
    assert!(!win_match.has_ex_flag(WS_EX_TRANSPARENT));
    assert!(!win_match.has_ex_flag(WS_EX_LAYERED));
    assert!(store.load_or_empty().unwrap().entries.is_empty());

    // Scenario B: mismatched exe_name simulating OS HWND recycling -> MUST NOT touch window
    let win_recycled = TestWindow::create_overlapped(
        "LumaPane Unrelated Reused Handle",
        WINDOW_EX_STYLE(0),
        RectI32::new(150, 170, 590, 470),
    );
    unsafe {
        let cur = GetWindowLongPtrW(win_recycled.hwnd, GWL_EXSTYLE);
        SetWindowLongPtrW(
            win_recycled.hwnd,
            GWL_EXSTYLE,
            cur | ((WS_EX_TRANSPARENT.0 | WS_EX_LAYERED.0) as isize),
        );
        SetLayeredWindowAttributes(win_recycled.hwnd, COLORREF(0), 180, LWA_ALPHA)
            .expect("app's own layered style");
    }
    let before_ex_style = win_recycled.ex_style();

    let mut mismatched_ledger = RecoveryLedger::default();
    mismatched_ledger.record_first_touch(OriginalWindowSnapshot {
        hwnd: win_recycled.id().as_i64(),
        pid: proc_info.pid,
        exe_name: "reused_other_app.exe".to_string(),
        had_topmost: false,
        had_layered: false,
        had_transparent: false,
        had_toolwindow: Some(false),
        had_appwindow: Some(false),
        initial_alpha: 255,
        saved_rect: None,
        taskbar_removed: false,
    });
    store
        .save(&mismatched_ledger)
        .expect("write mismatched crash ledger");

    let recovered_mismatch =
        reconcile_crash_ledger_on_startup(&store).expect("reconcile mismatched crash ledger");
    assert_eq!(recovered_mismatch, 0);
    assert_eq!(
        win_recycled.ex_style(),
        before_ex_style,
        "recycled HWND belonging to a different executable must not have GWL_EXSTYLE mutated"
    );
    assert!(store.load_or_empty().unwrap().entries.is_empty());
}

#[test]
fn pip_keepalive_hide_preserves_visibility_moves_to_corner_and_restores_exact_rect() {
    let temp = TempDirGuard::new("pip_keepalive");
    let store = temp.ledger_store();
    let mut registry = WindowStateRegistry::new(store.clone()).expect("initialize registry");

    let target_rect = RectI32::new(120, 140, 520, 440);
    let win = TestWindow::create_overlapped(
        "LumaPane PiP Source Window",
        WINDOW_EX_STYLE(0),
        target_rect,
    );
    let id = win.id();

    unsafe {
        SetWindowPos(
            hwnd_from_id(id),
            HWND::default(),
            target_rect.left,
            target_rect.top,
            target_rect.width(),
            target_rect.height(),
            SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        )
        .expect("position window accurately");
    }
    pump_messages();
    assert_eq!(get_window_rect_raw(id).unwrap(), target_rect);
    assert!(!win.has_ex_flag(WS_EX_TOOLWINDOW));

    let saved_first = registry
        .enter_pip_keepalive_hide(id)
        .expect("enter pip keepalive hide");
    assert_eq!(saved_first, target_rect);

    // Double-call idempotency: must return original saved_rect, never corner coords
    let saved_second = registry
        .enter_pip_keepalive_hide(id)
        .expect("repeat enter pip keepalive hide");
    assert_eq!(saved_second, target_rect);

    assert!(
        is_window_visible(id),
        "PiP source window must remain IsWindowVisible (non-SW_HIDE) so DWM keeps composing frames"
    );
    assert!(win.has_ex_flag(WS_EX_TOOLWINDOW));

    let vscreen = get_virtual_screen_bounds();
    let hidden_rect = get_window_rect_raw(id).expect("query hidden raw rect");
    assert_eq!(hidden_rect.left, vscreen.right - 2);
    assert_eq!(hidden_rect.top, vscreen.bottom - 2);

    let ledger_on_disk = store.load_or_empty().expect("load ledger during pip");
    assert_eq!(ledger_on_disk.entries.len(), 1);
    assert_eq!(ledger_on_disk.entries[0].saved_rect, Some(target_rect));

    // Restore window back to original coordinates and clear temporary toolwindow flag
    registry.exit_pip_restore(id).expect("exit pip restore");
    pump_messages();

    assert_eq!(get_window_rect_raw(id).unwrap(), target_rect);
    assert!(!win.has_ex_flag(WS_EX_TOOLWINDOW));
    assert!(registry.entry(id).is_none());
    assert!(store.load_or_empty().unwrap().entries.is_empty());
}

#[test]
fn restore_window_overlay_flags_and_pip_crash_reconciliation_preserve_baseline() {
    let temp = TempDirGuard::new("restore_single_and_pip_crash");
    let store = temp.ledger_store();
    let mut registry = WindowStateRegistry::new(store.clone()).expect("initialize registry");

    // 1) Originally topmost window paused by maximize -> restore_window must re-apply WS_EX_TOPMOST
    let native_top = TestWindow::create_overlapped(
        "LumaPane Originally Topmost Paused",
        WS_EX_TOPMOST,
        RectI32::new(140, 140, 580, 440),
    );
    let top_id = native_top.id();
    assert!(native_top.has_ex_flag(WS_EX_TOPMOST));

    registry.set_topmost(top_id, true, true).unwrap();
    assert_eq!(
        registry.apply_maximized_state(top_id, true, true).unwrap(),
        Some(false)
    );
    assert!(!native_top.has_ex_flag(WS_EX_TOPMOST));

    // Overlay flags + baseline idempotency
    let stacked_effects = WindowShaderEffects {
        smart_dark: true,
        paper_tint: true,
        ..Default::default()
    };
    registry
        .set_shader_effects(top_id, stacked_effects)
        .expect("set shader effects");
    registry
        .set_spotlight_enabled(top_id, true)
        .expect("set spotlight enabled");
    registry
        .set_manual_anchor(top_id, true)
        .expect("set manual anchor");
    assert_eq!(registry.shader_effects(top_id), stacked_effects);
    assert!(registry.is_spotlight_enabled(top_id));
    assert!(registry.is_manual_anchor(top_id));
    assert!(registry.entry(top_id).unwrap().original.had_topmost);

    assert!(registry
        .restore_window(top_id)
        .expect("restore single window"));
    assert!(
        native_top.has_ex_flag(WS_EX_TOPMOST),
        "restore_window must restore native WS_EX_TOPMOST even after maximize-pause cleared it"
    );
    assert!(registry.entry(top_id).is_none());
    assert!(!registry.restore_window(top_id).unwrap());

    // 2) Simulated crash while window was in PiP keep-alive corner -> startup reconciliation restores rect & clears WS_EX_TOOLWINDOW
    let pip_rect = RectI32::new(180, 190, 620, 490);
    let pip_victim =
        TestWindow::create_overlapped("LumaPane PiP Crash Victim", WINDOW_EX_STYLE(0), pip_rect);
    let pip_id = pip_victim.id();
    unsafe {
        SetWindowPos(
            hwnd_from_id(pip_id),
            HWND::default(),
            pip_rect.left,
            pip_rect.top,
            pip_rect.width(),
            pip_rect.height(),
            SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        )
        .unwrap();
    }
    pump_messages();

    registry.enter_pip_keepalive_hide(pip_id).unwrap();
    assert!(pip_victim.has_ex_flag(WS_EX_TOOLWINDOW));
    assert_ne!(get_window_rect_raw(pip_id).unwrap(), pip_rect);

    // Drop registry WITHOUT calling restore_all_windows to simulate an abrupt process crash!
    drop(registry);

    let recovered =
        reconcile_crash_ledger_on_startup(&store).expect("reconcile crashed PiP ledger");
    pump_messages();
    assert_eq!(recovered, 1);
    assert_eq!(get_window_rect_raw(pip_id).unwrap(), pip_rect);
    assert!(!pip_victim.has_ex_flag(WS_EX_TOOLWINDOW));
    assert!(store.load_or_empty().unwrap().entries.is_empty());

    // 3) In-memory ledger mode operates cleanly without disk store
    let mut mem_reg = WindowStateRegistry::with_in_memory_ledger();
    assert!(mem_reg.is_empty());
    mem_reg
        .set_shader_effects(
            pip_id,
            WindowShaderEffects {
                smart_dark: true,
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(mem_reg.len(), 1);
    assert_eq!(mem_reg.ledger().len(), 1);
    mem_reg
        .set_shader_effects(pip_id, WindowShaderEffects::default())
        .unwrap();
    assert!(mem_reg.is_empty());
    assert!(mem_reg.ledger().is_empty());
}

#[test]
fn rollback_on_ledger_io_failure_keeps_entries_and_ledger_consistent() {
    let temp = TempDirGuard::new("rollback_io_error");
    let store = temp.ledger_store();
    let mut registry = WindowStateRegistry::new(store.clone()).expect("initialize registry");

    let initial_rect = RectI32::new(150, 160, 550, 460);
    let win = TestWindow::create_overlapped(
        "LumaPane Rollback Test Window",
        WINDOW_EX_STYLE(0),
        initial_rect,
    );
    let id = win.id();
    unsafe {
        SetWindowPos(
            hwnd_from_id(id),
            HWND::default(),
            initial_rect.left,
            initial_rect.top,
            initial_rect.width(),
            initial_rect.height(),
            SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        )
        .unwrap();
    }
    pump_messages();

    // Obstruct ledger_path with a directory so persist_ledger() fails with an I/O error
    fs::create_dir_all(store.ledger_path()).expect("create directory at ledger path");

    // 1) First-touch failure in ensure_managed_entry must roll back in-memory ledger too
    let first_touch_err = registry.set_topmost(id, true, true);
    assert!(
        first_touch_err.is_err(),
        "set_topmost must fail when recovery_ledger.json cannot be persisted"
    );
    assert!(
        registry.is_empty(),
        "entries map must remain empty after first-touch persistence failure"
    );
    assert!(
        registry.ledger().is_empty(),
        "in-memory ledger must roll back first-touch snapshot when persist_ledger fails"
    );
    assert!(!win.has_ex_flag(WS_EX_TOPMOST));

    // Unblock ledger path and register topmost normally
    fs::remove_dir_all(store.ledger_path()).expect("remove blocking directory");
    assert!(registry.set_topmost(id, true, true).unwrap());
    assert_eq!(registry.len(), 1);
    assert_eq!(registry.ledger().len(), 1);

    // 2) Mid-mutation failure in enter_pip_keepalive_hide on an already-managed window
    // must roll back recorded PiP placement in ledger and leave window untouched
    fs::remove_file(store.ledger_path()).expect("remove valid ledger file");
    fs::create_dir_all(store.ledger_path()).expect("re-create blocking directory at ledger path");

    let pip_err = registry.enter_pip_keepalive_hide(id);
    assert!(
        pip_err.is_err(),
        "enter_pip_keepalive_hide must fail when ledger persistence fails"
    );
    let snap = registry
        .ledger()
        .get_hwnd(id.as_i64())
        .expect("pre-existing topmost baseline snapshot remains");
    assert_eq!(
        snap.saved_rect, None,
        "failed enter_pip_keepalive_hide must clear tentative saved_rect from ledger"
    );
    assert!(!snap.taskbar_removed);
    let entry = registry.entry(id).expect("topmost entry still managed");
    assert!(!entry.pip_hidden_active);
    assert_eq!(entry.saved_rect, None);
    assert!(!win.has_ex_flag(WS_EX_TOOLWINDOW));
    assert_eq!(get_window_rect_raw(id).unwrap(), initial_rect);

    // Clean up cleanly after removing directory obstruction
    fs::remove_dir_all(store.ledger_path()).expect("remove blocking directory");
    assert_eq!(registry.restore_all_windows(), 1);
}

#[test]
fn pip_crash_recovery_faithfully_restores_original_toolwindow_and_appwindow_flags() {
    let temp = TempDirGuard::new("pip_tool_app_fidelity");
    let store = temp.ledger_store();
    let mut registry = WindowStateRegistry::new(store.clone()).expect("initialize registry");

    // Case 1: Window originally had WS_EX_APPWINDOW -> PiP strips it -> crash recovery MUST restore WS_EX_APPWINDOW
    let app_rect = RectI32::new(140, 150, 540, 430);
    let app_win = TestWindow::create_overlapped(
        "LumaPane AppWindow PiP Victim",
        WS_EX_APPWINDOW,
        app_rect,
    );
    let app_id = app_win.id();
    assert!(app_win.has_ex_flag(WS_EX_APPWINDOW));
    assert!(!app_win.has_ex_flag(WS_EX_TOOLWINDOW));

    // Case 2: Window originally had WS_EX_TOOLWINDOW -> PiP keeps TOOLWINDOW -> crash recovery MUST preserve WS_EX_TOOLWINDOW
    let tool_rect = RectI32::new(190, 200, 560, 460);
    let tool_win = TestWindow::create_overlapped(
        "LumaPane ToolWindow PiP Victim",
        WS_EX_TOOLWINDOW,
        tool_rect,
    );
    let tool_id = tool_win.id();
    assert!(tool_win.has_ex_flag(WS_EX_TOOLWINDOW));
    assert!(!tool_win.has_ex_flag(WS_EX_APPWINDOW));

    registry.enter_pip_keepalive_hide(app_id).unwrap();
    registry.enter_pip_keepalive_hide(tool_id).unwrap();
    assert!(app_win.has_ex_flag(WS_EX_TOOLWINDOW));
    assert!(!app_win.has_ex_flag(WS_EX_APPWINDOW));

    // Verify persisted snapshot carries explicit had_toolwindow / had_appwindow baseline bits
    let disk_ledger = store.load_or_empty().expect("load persisted ledger");
    let app_snap = disk_ledger
        .get_hwnd(app_id.as_i64())
        .expect("app snapshot persisted");
    assert_eq!(app_snap.had_toolwindow, Some(false));
    assert_eq!(app_snap.had_appwindow, Some(true));
    let tool_snap = disk_ledger
        .get_hwnd(tool_id.as_i64())
        .expect("tool snapshot persisted");
    assert_eq!(tool_snap.had_toolwindow, Some(true));
    assert_eq!(tool_snap.had_appwindow, Some(false));

    // Simulate crash by dropping registry without calling restore_all_windows
    drop(registry);

    let recovered =
        reconcile_crash_ledger_on_startup(&store).expect("reconcile crashed PiP ledger");
    pump_messages();
    assert_eq!(recovered, 2);
    assert!(
        app_win.has_ex_flag(WS_EX_APPWINDOW) && !app_win.has_ex_flag(WS_EX_TOOLWINDOW),
        "crash recovery must restore original WS_EX_APPWINDOW and clear temporary WS_EX_TOOLWINDOW"
    );
    assert!(
        tool_win.has_ex_flag(WS_EX_TOOLWINDOW) && !tool_win.has_ex_flag(WS_EX_APPWINDOW),
        "crash recovery must preserve original WS_EX_TOOLWINDOW instead of blindly stripping it"
    );
    assert!(store.load_or_empty().unwrap().entries.is_empty());
}

#[test]
fn restore_all_windows_also_recovers_orphan_retained_ledger_entries() {
    let temp = TempDirGuard::new("orphan_ledger_restore_all");
    let store = temp.ledger_store();

    let win = TestWindow::create_overlapped(
        "LumaPane Orphan Ledger Victim",
        WINDOW_EX_STYLE(0),
        RectI32::new(160, 170, 560, 440),
    );
    let id = win.id();
    let proc_info = get_window_process_info(id).expect("resolve process info");

    unsafe {
        let cur = GetWindowLongPtrW(win.hwnd, GWL_EXSTYLE);
        SetWindowLongPtrW(
            win.hwnd,
            GWL_EXSTYLE,
            cur | ((WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0) as isize),
        );
        SetLayeredWindowAttributes(win.hwnd, COLORREF(0), 140, LWA_ALPHA).expect("dirty alpha");
    }
    assert!(win.has_ex_flag(WS_EX_TRANSPARENT));

    // Seed an orphan snapshot on disk (as if retained from an earlier crash before this registry opened)
    let mut seeded = RecoveryLedger::default();
    seeded.record_first_touch(OriginalWindowSnapshot {
        hwnd: id.as_i64(),
        pid: proc_info.pid,
        exe_name: proc_info.exe_name,
        had_topmost: false,
        had_layered: false,
        had_transparent: false,
        had_toolwindow: Some(false),
        had_appwindow: Some(false),
        initial_alpha: 255,
        saved_rect: None,
        taskbar_removed: false,
    });
    store.save(&seeded).expect("seed orphan ledger");

    let mut registry = WindowStateRegistry::new(store.clone()).expect("open registry");
    assert!(registry.is_empty(), "orphan entry is only in ledger, not live entries");
    assert_eq!(registry.ledger().len(), 1);

    let restored = registry.restore_all_windows();
    pump_messages();
    assert_eq!(restored, 1);
    assert!(!win.has_ex_flag(WS_EX_TRANSPARENT));
    assert!(!win.has_ex_flag(WS_EX_LAYERED));
    assert!(registry.ledger().is_empty());
    assert!(store.load_or_empty().unwrap().entries.is_empty());
}

#[test]
fn multi_cycle_window_mutation_soak_has_zero_gdi_user_handle_leak() {
    let temp = TempDirGuard::new("registry_soak_50");
    let store = temp.ledger_store();
    let mut registry = WindowStateRegistry::new(store.clone()).expect("initialize registry");

    let initial_rect = RectI32::new(130, 140, 530, 420);
    let win = TestWindow::create_overlapped(
        "LumaPane Registry Soak Window",
        WINDOW_EX_STYLE(0),
        initial_rect,
    );
    let id = win.id();
    pump_messages();

    // Warm up COM / shell / registry paths once before measuring handle baseline
    registry.set_topmost(id, true, true).unwrap();
    registry.set_opacity_alpha(id, percent_to_alpha(70)).unwrap();
    registry.set_click_through(id, true).unwrap();
    registry.enter_pip_keepalive_hide(id).unwrap();
    assert_eq!(registry.restore_all_windows(), 1);
    pump_messages();

    let proc_handle = unsafe { GetCurrentProcess() };
    let gdi_baseline = unsafe { GetGuiResources(proc_handle, GR_GDIOBJECTS) };
    let user_baseline = unsafe { GetGuiResources(proc_handle, GR_USEROBJECTS) };

    for cycle in 0..50_u32 {
        assert!(registry.set_topmost(id, true, true).unwrap());
        registry
            .set_opacity_alpha(id, percent_to_alpha(60 + ((cycle % 3) as u8) * 10))
            .unwrap();
        assert!(registry.set_click_through(id, true).unwrap());
        registry.enter_pip_keepalive_hide(id).unwrap();

        if cycle % 2 == 0 {
            registry.exit_pip_restore(id).unwrap();
            assert!(!registry.set_click_through(id, false).unwrap());
            registry.set_opacity_alpha(id, 255).unwrap();
            assert!(!registry.set_topmost(id, false, true).unwrap());
        } else {
            assert_eq!(registry.restore_all_windows(), 1);
        }
        pump_messages();
    }

    assert!(registry.is_empty());
    assert!(registry.ledger().is_empty());
    assert!(store.load_or_empty().unwrap().entries.is_empty());
    assert!(!win.has_ex_flag(WS_EX_TOPMOST));
    assert!(!win.has_ex_flag(WS_EX_LAYERED));
    assert!(!win.has_ex_flag(WS_EX_TRANSPARENT));
    assert!(!win.has_ex_flag(WS_EX_TOOLWINDOW));

    let gdi_after = unsafe { GetGuiResources(proc_handle, GR_GDIOBJECTS) };
    let user_after = unsafe { GetGuiResources(proc_handle, GR_USEROBJECTS) };
    assert!(
        gdi_after <= gdi_baseline,
        "50-cycle registry mutation soak leaked GDI objects: baseline={gdi_baseline}, after={gdi_after}"
    );
    assert!(
        user_after <= user_baseline,
        "50-cycle registry mutation soak leaked USER objects: baseline={user_baseline}, after={user_after}"
    );
}

#[test]
fn acrylic_shader_mutual_exclusion_custom_opacity_and_crash_recovery() {
    let temp = TempDirGuard::new("acrylic_mutual_exclusion");
    let store = temp.ledger_store();
    let mut registry = WindowStateRegistry::new(store.clone()).expect("initialize registry");

    // 1) Plain window: Acrylic applies host alpha without setting opacity_enabled = true
    let plain = TestWindow::create_overlapped(
        "LumaPane Acrylic Plain",
        WINDOW_EX_STYLE(0),
        RectI32::new(120, 120, 520, 420),
    );
    let plain_id = plain.id();
    assert!(!plain.has_ex_flag(WS_EX_LAYERED));

    assert!(registry.set_acrylic_mode(plain_id, true, 78).unwrap());
    assert!(plain.has_ex_flag(WS_EX_LAYERED));
    assert_eq!(plain.layered_alpha(), Some(percent_to_alpha(78)));
    let entry = registry.entry(plain_id).expect("acrylic entry tracked");
    assert!(entry.acrylic_mode);
    assert!(entry.acrylic_host_alpha_applied);
    assert!(!entry.opacity_enabled);
    assert_eq!(registry.stats().opaque_modified_count, 0);
    assert_eq!(registry.stats().filter_overlay_count, 1);

    // Live Acrylic opacity slider update while !opacity_enabled
    registry
        .update_acrylic_opacity_if_applied(plain_id, 60)
        .unwrap();
    assert_eq!(plain.layered_alpha(), Some(percent_to_alpha(60)));

    // Click-through preserves Acrylic alpha while enabled and after disabling
    assert!(registry.set_click_through(plain_id, true).unwrap());
    assert_eq!(plain.layered_alpha(), Some(percent_to_alpha(60)));
    assert!(!registry.set_click_through(plain_id, false).unwrap());
    assert_eq!(plain.layered_alpha(), Some(percent_to_alpha(60)));

    // Enabling shader effects clears Acrylic and restores WS_EX_LAYERED to original
    let effects = WindowShaderEffects {
        smart_dark: true,
        paper_tint: true,
        ..Default::default()
    };
    assert_eq!(registry.set_shader_effects(plain_id, effects).unwrap(), effects);
    assert!(!registry.is_acrylic_mode(plain_id));
    assert!(!registry.entry(plain_id).unwrap().acrylic_host_alpha_applied);
    assert!(!plain.has_ex_flag(WS_EX_LAYERED));

    // Re-enabling Acrylic clears shader_effects and re-applies host alpha
    assert!(registry.set_acrylic_mode(plain_id, true, 70).unwrap());
    assert_eq!(registry.shader_effects(plain_id), WindowShaderEffects::default());
    assert!(plain.has_ex_flag(WS_EX_LAYERED));
    assert_eq!(plain.layered_alpha(), Some(percent_to_alpha(70)));

    // Disabling Acrylic restores WS_EX_LAYERED and prunes entry + ledger
    assert!(!registry.set_acrylic_mode(plain_id, false, 70).unwrap());
    assert!(!plain.has_ex_flag(WS_EX_LAYERED));
    assert!(registry.entry(plain_id).is_none());
    assert!(store.load_or_empty().unwrap().entries.is_empty());

    // 2) Pre-layered window + custom opacity precedence + crash recovery
    let pre_layered = TestWindow::create_overlapped(
        "LumaPane Acrylic PreLayered",
        WINDOW_EX_STYLE(0),
        RectI32::new(160, 160, 560, 460),
    );
    unsafe {
        let cur = GetWindowLongPtrW(pre_layered.hwnd, GWL_EXSTYLE);
        SetWindowLongPtrW(
            pre_layered.hwnd,
            GWL_EXSTYLE,
            cur | (WS_EX_LAYERED.0 as isize),
        );
        SetLayeredWindowAttributes(pre_layered.hwnd, COLORREF(0), 210, LWA_ALPHA)
            .expect("pre-configure alpha 210");
    }
    let pre_id = pre_layered.id();

    registry.set_acrylic_mode(pre_id, true, 80).unwrap();
    assert_eq!(pre_layered.layered_alpha(), Some(percent_to_alpha(80)));

    // Custom opacity takes over and suppresses acrylic_host_alpha_applied updates
    registry
        .set_opacity_alpha(pre_id, percent_to_alpha(50))
        .unwrap();
    assert_eq!(pre_layered.layered_alpha(), Some(percent_to_alpha(50)));
    assert!(registry.entry(pre_id).unwrap().opacity_enabled);
    assert!(!registry.entry(pre_id).unwrap().acrylic_host_alpha_applied);
    registry.update_acrylic_opacity_if_applied(pre_id, 90).unwrap();
    assert_eq!(pre_layered.layered_alpha(), Some(percent_to_alpha(50)));

    // Spotlight tracking updates stats and prunes cleanly
    assert!(registry.set_spotlight_enabled(pre_id, true).unwrap());
    assert!(registry.stats().spotlight_active);
    assert_eq!(registry.stats().spotlight_count, 1);
    assert!(!registry.set_spotlight_enabled(pre_id, false).unwrap());
    assert!(!registry.stats().spotlight_active);
    assert_eq!(registry.stats().spotlight_count, 0);

    // Simulate crash -> startup recovery restores original WS_EX_LAYERED & initial_alpha 210
    drop(registry);
    let recovered =
        reconcile_crash_ledger_on_startup(&store).expect("reconcile crashed acrylic window");
    pump_messages();
    assert_eq!(recovered, 1);
    assert!(pre_layered.has_ex_flag(WS_EX_LAYERED));
    assert_eq!(pre_layered.layered_alpha(), Some(210));
    assert!(store.load_or_empty().unwrap().entries.is_empty());
}
