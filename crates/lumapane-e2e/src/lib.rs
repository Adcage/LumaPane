//! Real Windows desktop end-to-end test harness for LumaPane.
//!
//! Provides controlled Win32 target window contracts, RAII cursor/process/window
//! safety guards, physical `SendInput` mouse click helpers, DWM desktop screen
//! capture + PNG screenshot encoding + region pixel sampling, and process memory /
//! WebView2 session tree inspection isolated under `.tmp/e2e/`.

use std::collections::{HashMap, HashSet, VecDeque};
use std::env;
use std::ffi::c_void;
use std::fs::{self, File};
use std::io::BufWriter;
use std::mem::size_of;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::ptr;
use std::sync::Once;
use std::thread;
use std::time::{Duration, Instant};

use lumapane_core::{
    atomic_write_json, AppConfig, HotkeyAction, HotkeysConfig, HwndId, RectI32,
};
use lumapane_win32::{
    get_window_class_name, get_window_title, hwnd_from_id, id_from_hwnd, is_valid_window,
    is_window_cloaked, is_window_visible,
};
use serde::{Deserialize, Serialize};
use windows::core::{w, PWSTR};
use windows::Win32::Foundation::{
    CloseHandle, BOOL, HANDLE, HWND, LPARAM, POINT, STILL_ACTIVE, WPARAM,
};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Gdi::{
    BitBlt, ClientToScreen, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GdiFlush,
    GetDC, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CAPTUREBLT,
    DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ, SRCCOPY,
};
use windows::Win32::System::ProcessStatus::{
    K32EnumProcesses, K32GetProcessMemoryInfo, K32QueryWorkingSet, PROCESS_MEMORY_COUNTERS,
};
use windows::Win32::System::Threading::{
    AttachThreadInput, GetCurrentThreadId, GetExitCodeProcess, OpenProcess, PROCESS_NAME_WIN32,
    PROCESS_QUERY_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
    PROCESS_VM_READ, QueryFullProcessImageNameW, TerminateProcess, WaitForSingleObject,
};
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_LEFTDOWN,
    MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE,
    MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK, MOUSEINPUT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, EnumWindows, FindWindowExW, GetCursorPos, GetForegroundWindow,
    GetLayeredWindowAttributes, GetPropW, GetSystemMetrics, GetWindow, GetWindowDisplayAffinity,
    GetWindowLongPtrW, GetWindowThreadProcessId, IsWindowVisible, PeekMessageW, PostMessageW,
    SendMessageTimeoutW, SetCursorPos, SetForegroundWindow, SetWindowDisplayAffinity, SetWindowPos,
    ShowWindow, GWL_EXSTYLE, GW_HWNDNEXT, GW_HWNDPREV, HWND_MESSAGE, HWND_TOP,
    LAYERED_WINDOW_ATTRIBUTES_FLAGS, LWA_ALPHA, MSG, PM_REMOVE, SMTO_ABORTIFHUNG,
    SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SWP_NOMOVE,
    SWP_NOSIZE, SW_RESTORE, WDA_NONE, WINDOW_DISPLAY_AFFINITY, WM_APP, WM_CLOSE,
};

static DPI_INIT: Once = Once::new();

/// Win32 window class registered by `lumapane_test_target.exe`.
pub const TARGET_WINDOW_CLASS: &str = "LumaPaneE2eTargetWindow";

/// Win32 `SetPropW` / `GetPropW` property atom storing the live target button click count.
pub const TARGET_CLICK_PROP_NAME: &str = "LumaPaneTargetClicks";

/// Custom query message (`SendMessageTimeoutW`) returning the live `click_count` in `LRESULT`.
pub const WM_TARGET_QUERY_CLICKS: u32 = WM_APP + 42;

/// Deterministic client-area rectangle (`[24, 24, 204, 84]`) of the native clickable `BUTTON`.
pub const TARGET_BUTTON_CLIENT_RECT: RectI32 = RectI32 {
    left: 24,
    top: 24,
    right: 204,
    bottom: 84,
};

/// Deterministic client-area rectangle (`[24, 96, 204, 140]`) of the native `EDIT` control.
pub const TARGET_EDIT_CLIENT_RECT: RectI32 = RectI32 {
    left: 24,
    top: 96,
    right: 204,
    bottom: 140,
};

/// Deterministic client-area rectangle (`[24, 156, 204, 268]`) of the vivid multi-color image block.
pub const TARGET_VIVID_IMAGE_CLIENT_RECT: RectI32 = RectI32 {
    left: 24,
    top: 156,
    right: 204,
    bottom: 268,
};

/// Interior client sub-rectangle of the vivid crimson (`#E11D48`) image tile for shader sampling.
pub const TARGET_CRIMSON_SAMPLE_CLIENT_RECT: RectI32 = RectI32 {
    left: 38,
    top: 168,
    right: 98,
    bottom: 202,
};

/// Interior client sub-rectangle of the vivid emerald (`#10B981`) image tile for shader sampling.
pub const TARGET_EMERALD_SAMPLE_CLIENT_RECT: RectI32 = RectI32 {
    left: 128,
    top: 168,
    right: 188,
    bottom: 202,
};

/// Deterministic client-area rectangle (`[220, 20, 460, 268]`) of the `#FFFFFF` white background card.
pub const TARGET_WHITE_CARD_CLIENT_RECT: RectI32 = RectI32 {
    left: 220,
    top: 20,
    right: 460,
    bottom: 268,
};

/// Pure `#FFFFFF` interior client sub-rectangle (below the black text header) for shader sampling.
pub const TARGET_PURE_WHITE_SAMPLE_CLIENT_RECT: RectI32 = RectI32 {
    left: 250,
    top: 120,
    right: 430,
    bottom: 245,
};

/// Rendering mode supported by `lumapane_test_target.exe`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TargetPatternMode {
    /// Standard target window containing `BUTTON`, `EDIT`, `#FFFFFF` white card, and vivid image tiles.
    #[default]
    Standard,
    /// Full-client backdrop with pure `#F8FAFC` whitespace on the left half and high-contrast
    /// black/white stripes + checkerboard on the right half for `Auto-Move` whitespace avoidance tests.
    RightDenseLeftClean,
}

impl TargetPatternMode {
    /// CLI flag value passed via `--pattern`.
    #[must_use]
    pub const fn as_cli_str(self) -> &'static str {
        match self {
            Self::Standard => "standard",
            Self::RightDenseLeftClean => "right-dense-left-clean",
        }
    }

    /// Parses a `--pattern` CLI value.
    #[must_use]
    pub fn from_cli_str(value: &str) -> Self {
        if value.trim().eq_ignore_ascii_case("right-dense-left-clean") {
            Self::RightDenseLeftClean
        } else {
            Self::Standard
        }
    }
}

/// JSON state snapshot persisted instantly by `lumapane_test_target.exe` when `--state-file` is set.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TargetStateSnapshot {
    pub pid: u32,
    pub hwnd: i64,
    pub title: String,
    pub click_count: u32,
}

/// Returns the crate semantic version compiled into this binary.
#[must_use]
pub fn crate_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// Initializes `PerMonitorV2` DPI awareness once for the calling process so all Win32 screen
/// coordinates match physical monitor pixels 1:1.
pub fn ensure_per_monitor_v2_dpi() {
    DPI_INIT.call_once(|| unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    });
}

/// Pumps pending Win32 messages on the calling thread without blocking.
pub fn pump_local_thread_messages() {
    unsafe {
        let mut msg = MSG::default();
        while PeekMessageW(&mut msg, HWND::default(), 0, 0, PM_REMOVE).as_bool() {
            let _ = windows::Win32::UI::WindowsAndMessaging::TranslateMessage(&msg);
            windows::Win32::UI::WindowsAndMessaging::DispatchMessageW(&msg);
        }
    }
}

/// Sleeps for `duration` in `15ms` slices while pumping thread messages.
pub fn sleep_pumping(duration: Duration) {
    let deadline = Instant::now() + duration;
    while Instant::now() < deadline {
        pump_local_thread_messages();
        let remaining = deadline.saturating_duration_since(Instant::now());
        thread::sleep(remaining.min(Duration::from_millis(15)));
    }
}

/// Polls `predicate` until it returns `Some(T)` or `timeout` elapses.
pub fn wait_until<T, F>(timeout: Duration, poll_interval: Duration, mut predicate: F) -> Option<T>
where
    F: FnMut() -> Option<T>,
{
    let deadline = Instant::now() + timeout;
    loop {
        pump_local_thread_messages();
        if let Some(value) = predicate() {
            return Some(value);
        }
        if Instant::now() >= deadline {
            return None;
        }
        thread::sleep(poll_interval);
    }
}

/// Returns a [`HotkeysConfig`] with all 14 global shortcut bindings cleared (`""`) so isolated
/// test daemons never collide with shortcuts on the host desktop.
#[must_use]
pub fn cleared_hotkeys_config() -> HotkeysConfig {
    let mut cfg = HotkeysConfig::default();
    for action in HotkeyAction::ALL {
        action.set_in_config(&mut cfg, String::new());
    }
    cfg
}

/// Builds a clean baseline [`AppConfig`] with OS autostart, admin elevation, and global hotkeys disabled.
#[must_use]
pub fn isolated_base_config() -> AppConfig {
    let mut cfg = AppConfig::default();
    cfg.general.launch_at_startup = false;
    cfg.general.run_as_admin = false;
    cfg.hotkeys = cleared_hotkeys_config();
    cfg
}

/// Resolves the workspace root directory (`E:\Programme\Project\LumaPane`).
#[must_use]
pub fn workspace_root_dir() -> PathBuf {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    manifest_dir
        .parent()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .unwrap_or(manifest_dir)
}

/// Resolves the shared `.tmp/e2e` root directory and ensures `.tmp/e2e/screenshots` exists.
pub fn ensure_e2e_root_and_screenshots_dir() -> Result<(PathBuf, PathBuf), String> {
    let root = workspace_root_dir().join(".tmp").join("e2e");
    let screenshots = root.join("screenshots");
    fs::create_dir_all(&screenshots)
        .map_err(|err| format!("创建 E2E 临时截图目录失败 ({}): {err}", screenshots.display()))?;
    Ok((root, screenshots))
}

/// Resolves the compiled `lumapane.exe` binary path, preferring `LUMAPANE_BIN` if set, otherwise
/// choosing the newer existing binary between `target/release/lumapane.exe` and `target/debug/lumapane.exe`.
/// Returns `(binary_path, is_release_profile)`.
pub fn resolve_lumapane_exe() -> Result<(PathBuf, bool), String> {
    if let Ok(explicit) = env::var("LUMAPANE_BIN") {
        let trimmed = explicit.trim();
        if !trimmed.is_empty() {
            let path = PathBuf::from(trimmed);
            if path.is_file() {
                let is_rel = path
                    .to_string_lossy()
                    .replace('\\', "/")
                    .contains("/release/");
                return Ok((path, is_rel));
            }
            return Err(format!("LUMAPANE_BIN 指向的可执行文件不存在: {}", path.display()));
        }
    }

    let root = workspace_root_dir();
    let release_bin = root.join("target").join("release").join("lumapane.exe");
    let debug_bin = root.join("target").join("debug").join("lumapane.exe");

    match (release_bin.is_file(), debug_bin.is_file()) {
        (true, true) => {
            let rel_mtime = fs::metadata(&release_bin).and_then(|m| m.modified()).ok();
            let dbg_mtime = fs::metadata(&debug_bin).and_then(|m| m.modified()).ok();
            if rel_mtime >= dbg_mtime {
                Ok((release_bin, true))
            } else {
                Ok((debug_bin, false))
            }
        }
        (true, false) => Ok((release_bin, true)),
        (false, true) => Ok((debug_bin, false)),
        (false, false) => Err(format!(
            "未找到 lumapane.exe（已检查 {} 与 {}），请先执行 cargo build --workspace --bins",
            release_bin.display(),
            debug_bin.display()
        )),
    }
}

/// Resolves the compiled `lumapane_test_target.exe` binary path.
pub fn resolve_test_target_exe() -> Result<PathBuf, String> {
    if let Ok(cargo_bin) = env::var("CARGO_BIN_EXE_lumapane_test_target") {
        let path = PathBuf::from(cargo_bin);
        if path.is_file() {
            return Ok(path);
        }
    }

    let root = workspace_root_dir();
    let debug_bin = root
        .join("target")
        .join("debug")
        .join("lumapane_test_target.exe");
    let release_bin = root
        .join("target")
        .join("release")
        .join("lumapane_test_target.exe");

    match (debug_bin.is_file(), release_bin.is_file()) {
        (true, true) => {
            let dbg_mtime = fs::metadata(&debug_bin).and_then(|m| m.modified()).ok();
            let rel_mtime = fs::metadata(&release_bin).and_then(|m| m.modified()).ok();
            if dbg_mtime >= rel_mtime {
                Ok(debug_bin)
            } else {
                Ok(release_bin)
            }
        }
        (true, false) => Ok(debug_bin),
        (false, true) => Ok(release_bin),
        (false, false) => Err(format!(
            "未找到靶机可执行文件 lumapane_test_target.exe（已检查 {} 与 {}）",
            debug_bin.display(),
            release_bin.display()
        )),
    }
}

/// RAII guard saving the user's physical mouse cursor position on creation and restoring it on `Drop`.
pub struct CursorRestoreGuard {
    initial_pos: Option<POINT>,
}

impl CursorRestoreGuard {
    /// Captures the current screen cursor position via `GetCursorPos`.
    #[must_use]
    pub fn capture() -> Self {
        ensure_per_monitor_v2_dpi();
        let mut pt = POINT::default();
        let initial_pos = unsafe { GetCursorPos(&mut pt) }.ok().map(|()| pt);
        Self { initial_pos }
    }
}

impl Drop for CursorRestoreGuard {
    fn drop(&mut self) {
        if let Some(pt) = self.initial_pos {
            unsafe {
                let _ = SetCursorPos(pt.x, pt.y);
            }
        }
    }
}

/// Mouse button selector for physical `SendInput` click simulation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhysicalMouseButton {
    Left,
    Middle,
    Right,
}

/// Moves the system cursor to `(screen_x, screen_y)` via `SetCursorPos`.
pub fn move_cursor_to(screen_x: i32, screen_y: i32) -> Result<(), String> {
    ensure_per_monitor_v2_dpi();
    unsafe { SetCursorPos(screen_x, screen_y) }
        .map_err(|err| format!("SetCursorPos({screen_x}, {screen_y}) 失败: {err}"))
}

/// Moves the system cursor to `(screen_x, screen_y)` and injects a real Win32 `SendInput`
/// button press + release pair normalized across the full virtual desktop (`MOUSEEVENTF_VIRTUALDESK`).
pub fn send_physical_mouse_click(
    screen_x: i32,
    screen_y: i32,
    button: PhysicalMouseButton,
) -> Result<(), String> {
    move_cursor_to(screen_x, screen_y)?;
    sleep_pumping(Duration::from_millis(25));

    let vx = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
    let vy = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) };
    let vw = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) }.max(1);
    let vh = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) }.max(1);

    let abs_x = ((((i64::from(screen_x) - i64::from(vx)) * 65_536) + 32_768) / i64::from(vw))
        .clamp(0, 65_535) as i32;
    let abs_y = ((((i64::from(screen_y) - i64::from(vy)) * 65_536) + 32_768) / i64::from(vh))
        .clamp(0, 65_535) as i32;
    let abs_pos_flags = MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK;

    let (down_flag, up_flag) = match button {
        PhysicalMouseButton::Left => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
        PhysicalMouseButton::Middle => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP),
        PhysicalMouseButton::Right => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
    };

    let inputs = [
        INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx: abs_x,
                    dy: abs_y,
                    dwFlags: abs_pos_flags | down_flag,
                    ..Default::default()
                },
            },
        },
        INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx: abs_x,
                    dy: abs_y,
                    dwFlags: abs_pos_flags | up_flag,
                    ..Default::default()
                },
            },
        },
    ];

    let sent = unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
    if sent != inputs.len() as u32 {
        return Err(format!(
            "SendInput 未完整投递鼠标点击事件: expected={}, sent={sent}",
            inputs.len()
        ));
    }
    Ok(())
}

/// Converts a client-area point `(client_x, client_y)` on `hwnd` to physical screen coordinates.
pub fn client_point_to_screen(
    hwnd: HwndId,
    client_x: i32,
    client_y: i32,
) -> Result<(i32, i32), String> {
    let mut pt = POINT {
        x: client_x,
        y: client_y,
    };
    let ok = unsafe { ClientToScreen(hwnd_from_id(hwnd), &mut pt) };
    if !ok.as_bool() {
        return Err(format!("ClientToScreen 失败 (hwnd={})", hwnd.as_i64()));
    }
    Ok((pt.x, pt.y))
}

/// Converts a client-area [`RectI32`] on `hwnd` to physical screen coordinates.
pub fn client_rect_to_screen(hwnd: HwndId, rect: RectI32) -> Result<RectI32, String> {
    let (left, top) = client_point_to_screen(hwnd, rect.left, rect.top)?;
    let (right, bottom) = client_point_to_screen(hwnd, rect.right, rect.bottom)?;
    Ok(RectI32::new(left, top, right, bottom))
}

/// Reads the live click counter published on `hwnd` via `GetPropW("LumaPaneTargetClicks")`,
/// falling back to `SendMessageTimeoutW(WM_TARGET_QUERY_CLICKS)` when unset.
#[must_use]
pub fn read_target_window_clicks(hwnd: HwndId) -> u32 {
    if !is_valid_window(hwnd) {
        return 0;
    }
    let raw_hwnd = hwnd_from_id(hwnd);
    let prop: HANDLE = unsafe { GetPropW(raw_hwnd, w!("LumaPaneTargetClicks")) };
    if !prop.0.is_null() {
        return (prop.0 as usize) as u32;
    }

    let mut result: usize = 0;
    let ok = unsafe {
        SendMessageTimeoutW(
            raw_hwnd,
            WM_TARGET_QUERY_CLICKS,
            WPARAM(0),
            LPARAM(0),
            SMTO_ABORTIFHUNG,
            250,
            Some(&mut result),
        )
    };
    if ok.0 != 0 {
        result as u32
    } else {
        0
    }
}

/// Reads the current `GWL_EXSTYLE` bits of `hwnd`.
#[must_use]
pub fn query_window_ex_style(hwnd: HwndId) -> u32 {
    unsafe { GetWindowLongPtrW(hwnd_from_id(hwnd), GWL_EXSTYLE) as u32 }
}

/// Reads the `LWA_ALPHA` layered window alpha value (`0..=255`) for `hwnd`, if layered alpha is active.
pub fn query_layered_alpha(hwnd: HwndId) -> Option<u8> {
    let mut alpha = 0_u8;
    let mut flags = LAYERED_WINDOW_ATTRIBUTES_FLAGS(0);
    unsafe {
        GetLayeredWindowAttributes(
            hwnd_from_id(hwnd),
            None,
            Some(&mut alpha),
            Some(&mut flags),
        )
        .ok()?;
    }
    if (flags & LWA_ALPHA) != LAYERED_WINDOW_ATTRIBUTES_FLAGS(0) {
        Some(alpha)
    } else {
        None
    }
}

/// Reliably raises `hwnd` to become the active Win32 foreground window (`GetForegroundWindow()`).
pub fn activate_window_foreground(hwnd: HwndId) -> bool {
    if !is_valid_window(hwnd) {
        return false;
    }
    let raw = hwnd_from_id(hwnd);
    let cur_tid = unsafe { GetCurrentThreadId() };
    let fg_raw = unsafe { GetForegroundWindow() };
    let fg_tid = if !fg_raw.0.is_null() {
        unsafe { GetWindowThreadProcessId(fg_raw, None) }
    } else {
        0
    };
    let target_tid = unsafe { GetWindowThreadProcessId(raw, None) };

    let attached_fg = if fg_tid != 0 && fg_tid != cur_tid {
        unsafe { AttachThreadInput(cur_tid, fg_tid, BOOL(1)).as_bool() }
    } else {
        false
    };
    let attached_target = if target_tid != 0 && target_tid != cur_tid && target_tid != fg_tid {
        unsafe { AttachThreadInput(cur_tid, target_tid, BOOL(1)).as_bool() }
    } else {
        false
    };

    unsafe {
        let _ = ShowWindow(raw, SW_RESTORE);
        let _ = SetWindowPos(raw, HWND_TOP, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
        let _ = BringWindowToTop(raw);
        let _ = SetForegroundWindow(raw);
    }

    if attached_target {
        unsafe {
            let _ = AttachThreadInput(cur_tid, target_tid, BOOL(0));
        }
    }
    if attached_fg {
        unsafe {
            let _ = AttachThreadInput(cur_tid, fg_tid, BOOL(0));
        }
    }

    wait_until(
        Duration::from_millis(800),
        Duration::from_millis(25),
        || (unsafe { GetForegroundWindow() } == raw).then_some(()),
    )
    .is_some()
}

/// Verifies whether `behind_hwnd` appears AFTER `front_hwnd` in Win32 Z-order (`GW_HWNDNEXT`)
/// and NEVER before `front_hwnd` (`GW_HWNDPREV`).
#[must_use]
pub fn is_window_ordered_behind(front_hwnd: HwndId, behind_hwnd: HwndId) -> bool {
    let front_raw = hwnd_from_id(front_hwnd);
    let behind_raw = hwnd_from_id(behind_hwnd);

    let mut prev_cursor = front_raw;
    for _ in 0..512 {
        let prev = unsafe { GetWindow(prev_cursor, GW_HWNDPREV) }.unwrap_or_default();
        if prev.0.is_null() {
            break;
        }
        if prev == behind_raw {
            return false;
        }
        prev_cursor = prev;
    }

    let mut next_cursor = front_raw;
    for _ in 0..512 {
        let next = unsafe { GetWindow(next_cursor, GW_HWNDNEXT) }.unwrap_or_default();
        if next.0.is_null() {
            break;
        }
        if next == behind_raw {
            return true;
        }
        next_cursor = next;
    }

    false
}

/// Enumerates visible top-level windows matching `expected_class` (optionally restricted to `owner_pid`).
#[must_use]
pub fn find_visible_windows_by_class(expected_class: &str, owner_pid: Option<u32>) -> Vec<HwndId> {
    struct Ctx {
        expected_class: String,
        owner_pid: Option<u32>,
        matches: Vec<HwndId>,
    }

    unsafe extern "system" fn proc_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        catch_unwind(AssertUnwindSafe(|| {
            let Some(ctx) = (unsafe { (lparam.0 as *mut Ctx).as_mut() }) else {
                return BOOL(0);
            };
            if !unsafe { IsWindowVisible(hwnd) }.as_bool() {
                return BOOL(1);
            }
            if let Some(target_pid) = ctx.owner_pid {
                let mut pid = 0_u32;
                unsafe {
                    GetWindowThreadProcessId(hwnd, Some(&mut pid));
                }
                if pid != target_pid {
                    return BOOL(1);
                }
            }
            let id = id_from_hwnd(hwnd);
            if get_window_class_name(id) == ctx.expected_class {
                ctx.matches.push(id);
            }
            BOOL(1)
        }))
        .unwrap_or(BOOL(0))
    }

    let mut ctx = Ctx {
        expected_class: expected_class.to_string(),
        owner_pid,
        matches: Vec::new(),
    };
    let ptr_val = (&mut ctx as *mut Ctx) as isize;
    let _ = unsafe { EnumWindows(Some(proc_cb), LPARAM(ptr_val)) };
    ctx.matches
}

/// Enumerates all top-level windows (visible or hidden) matching `expected_class`.
#[must_use]
pub fn snapshot_all_top_level_windows_by_class(expected_class: &str) -> HashSet<HwndId> {
    struct Ctx {
        expected_class: String,
        set: HashSet<HwndId>,
    }

    unsafe extern "system" fn proc_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        catch_unwind(AssertUnwindSafe(|| {
            let Some(ctx) = (unsafe { (lparam.0 as *mut Ctx).as_mut() }) else {
                return BOOL(0);
            };
            let id = id_from_hwnd(hwnd);
            if get_window_class_name(id).eq_ignore_ascii_case(&ctx.expected_class) {
                ctx.set.insert(id);
            }
            BOOL(1)
        }))
        .unwrap_or(BOOL(0))
    }

    let mut ctx = Ctx {
        expected_class: expected_class.to_string(),
        set: HashSet::new(),
    };
    let ptr_val = (&mut ctx as *mut Ctx) as isize;
    let _ = unsafe { EnumWindows(Some(proc_cb), LPARAM(ptr_val)) };
    ctx.set
}

/// Locates a message-only `HWND_MESSAGE` child window of `expected_class` owned by `owner_pid`.
#[must_use]
pub fn find_message_only_window_for_pid(expected_class: &str, owner_pid: u32) -> Option<HwndId> {
    let wide: Vec<u16> = expected_class
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let class_pcwstr = windows::core::PCWSTR(wide.as_ptr());

    let mut child = HWND::default();
    for _ in 0..256 {
        let Ok(found) = (unsafe { FindWindowExW(HWND_MESSAGE, child, class_pcwstr, None) }) else {
            break;
        };
        if found.0.is_null() {
            break;
        }
        let mut pid = 0_u32;
        unsafe {
            GetWindowThreadProcessId(found, Some(&mut pid));
        }
        if pid == owner_pid {
            return Some(id_from_hwnd(found));
        }
        child = found;
    }
    None
}

/// Locates the visible Settings Center top-level window owned by `daemon_pid`.
#[must_use]
pub fn find_settings_window_for_daemon(daemon_pid: u32) -> Option<HwndId> {
    struct Ctx {
        daemon_pid: u32,
        matched: Option<HwndId>,
    }

    unsafe extern "system" fn proc_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        catch_unwind(AssertUnwindSafe(|| {
            let Some(ctx) = (unsafe { (lparam.0 as *mut Ctx).as_mut() }) else {
                return BOOL(0);
            };
            if !unsafe { IsWindowVisible(hwnd) }.as_bool() {
                return BOOL(1);
            }
            let mut pid = 0_u32;
            unsafe {
                GetWindowThreadProcessId(hwnd, Some(&mut pid));
            }
            if pid != ctx.daemon_pid {
                return BOOL(1);
            }
            let id = id_from_hwnd(hwnd);
            let class_name = get_window_class_name(id);
            if class_name.starts_with("LumaPane.") {
                return BOOL(1);
            }
            let title = get_window_title(id);
            if title.contains("LumaPane") {
                ctx.matched = Some(id);
                return BOOL(0);
            }
            BOOL(1)
        }))
        .unwrap_or(BOOL(0))
    }

    let mut ctx = Ctx {
        daemon_pid,
        matched: None,
    };
    let ptr_val = (&mut ctx as *mut Ctx) as isize;
    let _ = unsafe { EnumWindows(Some(proc_cb), LPARAM(ptr_val)) };
    ctx.matched
}

/// RAII guard that temporarily sets `SetWindowDisplayAffinity(hwnd, WDA_NONE)` on an in-process
/// overlay window so `GetDC(NULL)` + `BitBlt` captures the real DWM-composited overlay surface,
/// restoring the previous display affinity (`WDA_EXCLUDEFROMCAPTURE`) automatically on `Drop`.
pub struct ScopedCaptureAffinityGuard {
    raw_hwnd: HWND,
    original_affinity: u32,
    restorable: bool,
}

impl ScopedCaptureAffinityGuard {
    /// Temporarily disables capture exclusion on `overlay_hwnd` (owned by the current process)
    /// and flushes DWM composition so subsequent desktop `BitBlt` reads include the overlay.
    pub fn temporarily_allow_capture(overlay_hwnd: HwndId) -> Result<Self, String> {
        let raw_hwnd = hwnd_from_id(overlay_hwnd);
        let mut original_affinity = 0_u32;
        unsafe { GetWindowDisplayAffinity(raw_hwnd, &mut original_affinity) }
            .map_err(|err| format!("GetWindowDisplayAffinity 失败: {err}"))?;

        if original_affinity != WDA_NONE.0 {
            unsafe { SetWindowDisplayAffinity(raw_hwnd, WDA_NONE) }
                .map_err(|err| format!("SetWindowDisplayAffinity(WDA_NONE) 失败: {err}"))?;
            let _ = unsafe { DwmFlush() };
            sleep_pumping(Duration::from_millis(45));
            let _ = unsafe { DwmFlush() };
        }

        Ok(Self {
            raw_hwnd,
            original_affinity,
            restorable: original_affinity != WDA_NONE.0,
        })
    }
}

impl Drop for ScopedCaptureAffinityGuard {
    fn drop(&mut self) {
        if self.restorable && is_valid_window(id_from_hwnd(self.raw_hwnd)) {
            let _ = unsafe {
                SetWindowDisplayAffinity(
                    self.raw_hwnd,
                    WINDOW_DISPLAY_AFFINITY(self.original_affinity),
                )
            };
        }
    }
}

/// Captured 32-bpp RGB/BGRA desktop image buffer with pixel sampling and PNG encoding helpers.
#[derive(Debug, Clone)]
pub struct CapturedDesktopImage {
    pub screen_rect: RectI32,
    pub width: u32,
    pub height: u32,
    /// Tightly packed top-down RGBA (`[R, G, B, 255]`) bytes (`width * height * 4`).
    pub rgba: Vec<u8>,
}

/// Aggregated RGB + Rec.709 luminance statistics over a sampled screen sub-rectangle.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RegionColorStats {
    pub avg_r: f32,
    pub avg_g: f32,
    pub avg_b: f32,
    /// Average Rec.709 luminance scaled to `0.0..=255.0`.
    pub avg_luma_255: f32,
    /// Chroma span `max(avg_r, avg_g, avg_b) - min(avg_r, avg_g, avg_b)`.
    pub avg_chroma_255: f32,
    pub pixel_count: usize,
}

impl CapturedDesktopImage {
    /// Captures `screen_rect` directly from the live DWM desktop screen DC (`GetDC(NULL)` + `BitBlt`).
    pub fn capture_screen_rect(screen_rect: RectI32) -> Result<Self, String> {
        ensure_per_monitor_v2_dpi();
        let w_i32 = screen_rect.width();
        let h_i32 = screen_rect.height();
        if w_i32 <= 0 || h_i32 <= 0 {
            return Err(format!("无效屏幕截取区域: {screen_rect:?}"));
        }
        let width = w_i32 as u32;
        let height = h_i32 as u32;

        let screen_dc = unsafe { GetDC(HWND::default()) };
        if screen_dc.is_invalid() || screen_dc.0.is_null() {
            return Err("GetDC(NULL) 失败".to_string());
        }

        struct ScreenDcRelease(HDC);
        impl Drop for ScreenDcRelease {
            fn drop(&mut self) {
                unsafe {
                    let _ = ReleaseDC(HWND::default(), self.0);
                }
            }
        }
        let _release_screen = ScreenDcRelease(screen_dc);

        let mem_dc = unsafe { CreateCompatibleDC(screen_dc) };
        if mem_dc.is_invalid() || mem_dc.0.is_null() {
            return Err("CreateCompatibleDC 失败".to_string());
        }

        struct MemDcDelete(HDC);
        impl Drop for MemDcDelete {
            fn drop(&mut self) {
                unsafe {
                    let _ = DeleteDC(self.0);
                }
            }
        }
        let _delete_mem = MemDcDelete(mem_dc);

        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w_i32,
                biHeight: -h_i32, // top-down DIB
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let mut bits_ptr: *mut c_void = ptr::null_mut();
        let dib: HBITMAP = unsafe {
            CreateDIBSection(
                mem_dc,
                &raw const bmi,
                DIB_RGB_COLORS,
                &raw mut bits_ptr,
                HANDLE::default(),
                0,
            )
        }
        .map_err(|err| format!("CreateDIBSection 失败: {err}"))?;

        if dib.is_invalid() || dib.0.is_null() || bits_ptr.is_null() {
            if !dib.is_invalid() && !dib.0.is_null() {
                unsafe {
                    let _ = DeleteObject(HGDIOBJ(dib.0));
                }
            }
            return Err("CreateDIBSection 返回空位图句柄".to_string());
        }

        struct DibGuard {
            dc: HDC,
            old_obj: HGDIOBJ,
            dib: HBITMAP,
        }
        impl Drop for DibGuard {
            fn drop(&mut self) {
                unsafe {
                    if !self.old_obj.is_invalid() && !self.old_obj.0.is_null() {
                        let _ = SelectObject(self.dc, self.old_obj);
                    }
                    let _ = DeleteObject(HGDIOBJ(self.dib.0));
                }
            }
        }

        let old_obj = unsafe { SelectObject(mem_dc, HGDIOBJ(dib.0)) };
        let _dib_guard = DibGuard {
            dc: mem_dc,
            old_obj,
            dib,
        };

        unsafe {
            BitBlt(
                mem_dc,
                0,
                0,
                w_i32,
                h_i32,
                screen_dc,
                screen_rect.left,
                screen_rect.top,
                SRCCOPY | CAPTUREBLT,
            )
        }
        .map_err(|err| format!("BitBlt 桌面像素采集失败: {err}"))?;

        let _ = unsafe { GdiFlush() };

        let byte_len = (width as usize) * (height as usize) * 4;
        let bgra = unsafe { std::slice::from_raw_parts(bits_ptr as *const u8, byte_len) };
        let mut rgba = Vec::with_capacity(byte_len);
        for px in bgra.as_chunks::<4>().0 {
            rgba.extend_from_slice(&[px[2], px[1], px[0], 255]);
        }

        Ok(Self {
            screen_rect,
            width,
            height,
            rgba,
        })
    }

    /// Saves this captured desktop image as a standard 8-bit RGBA `.png` file.
    pub fn save_png(&self, output_path: &Path) -> Result<(), String> {
        if let Some(parent) = output_path.parent() {
            fs::create_dir_all(parent)
                .map_err(|err| format!("创建截图父目录失败 ({}): {err}", parent.display()))?;
        }
        let file = File::create(output_path)
            .map_err(|err| format!("创建 PNG 文件失败 ({}): {err}", output_path.display()))?;
        let writer = BufWriter::new(file);

        let mut encoder = png::Encoder::new(writer, self.width, self.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut png_writer = encoder
            .write_header()
            .map_err(|err| format!("写入 PNG Header 失败: {err}"))?;
        png_writer
            .write_image_data(&self.rgba)
            .map_err(|err| format!("写入 PNG 图像数据失败: {err}"))?;
        Ok(())
    }

    /// Computes average RGB, Rec.709 luminance (`0..=255`), and chroma across `sub_screen_rect`.
    pub fn sample_sub_rect(&self, sub_screen_rect: RectI32) -> Result<RegionColorStats, String> {
        let Some(clipped) = self.screen_rect.intersect(&sub_screen_rect) else {
            return Err(format!(
                "采样区域 {:?} 与截图区域 {:?} 无交集",
                sub_screen_rect, self.screen_rect
            ));
        };
        if clipped.width() <= 0 || clipped.height() <= 0 {
            return Err(format!("裁剪后采样区域为空: {clipped:?}"));
        }

        let mut sum_r = 0.0_f64;
        let mut sum_g = 0.0_f64;
        let mut sum_b = 0.0_f64;
        let mut count = 0_usize;

        let x0 = (clipped.left - self.screen_rect.left) as u32;
        let y0 = (clipped.top - self.screen_rect.top) as u32;
        let x1 = (clipped.right - self.screen_rect.left) as u32;
        let y1 = (clipped.bottom - self.screen_rect.top) as u32;

        for y in y0..y1 {
            for x in x0..x1 {
                let idx = ((y * self.width + x) * 4) as usize;
                sum_r += f64::from(self.rgba[idx]);
                sum_g += f64::from(self.rgba[idx + 1]);
                sum_b += f64::from(self.rgba[idx + 2]);
                count += 1;
            }
        }

        let denom = (count.max(1)) as f64;
        let avg_r = (sum_r / denom) as f32;
        let avg_g = (sum_g / denom) as f32;
        let avg_b = (sum_b / denom) as f32;
        let avg_luma_255 = 0.2126 * avg_r + 0.7152 * avg_g + 0.0722 * avg_b;
        let max_c = avg_r.max(avg_g).max(avg_b);
        let min_c = avg_r.min(avg_g).min(avg_b);

        Ok(RegionColorStats {
            avg_r,
            avg_g,
            avg_b,
            avg_luma_255,
            avg_chroma_255: max_c - min_c,
            pixel_count: count,
        })
    }
}

/// Captures `screen_rect` from the desktop, writes it to `png_path`, and verifies non-zero file size.
pub fn capture_and_save_desktop_png(
    screen_rect: RectI32,
    png_path: &Path,
) -> Result<CapturedDesktopImage, String> {
    let img = CapturedDesktopImage::capture_screen_rect(screen_rect)?;
    img.save_png(png_path)?;
    let meta = fs::metadata(png_path)
        .map_err(|err| format!("校验截图文件元数据失败 ({}): {err}", png_path.display()))?;
    if meta.len() < 128 {
        return Err(format!(
            "生成的 PNG 截图文件异常过小 ({} bytes): {}",
            meta.len(),
            png_path.display()
        ));
    }
    Ok(img)
}

struct WinHandleGuard(HANDLE);
impl Drop for WinHandleGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() && !self.0.0.is_null() {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

/// Returns `true` if `pid` currently exists and has not exited (`STILL_ACTIVE`).
#[must_use]
pub fn is_process_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    let Ok(handle) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, BOOL(0), pid) }) else {
        return false;
    };
    let _guard = WinHandleGuard(handle);
    let mut exit_code = 0_u32;
    if unsafe { GetExitCodeProcess(handle, &mut exit_code) }.is_err() {
        return false;
    }
    exit_code == (STILL_ACTIVE.0 as u32)
}

/// Live working-set memory snapshot for a Win32 process.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessMemorySnapshot {
    /// Total `WorkingSetSize` in bytes from `K32GetProcessMemoryInfo` (includes shared OS/GPU DLLs).
    pub working_set_bytes: usize,
    /// Private working-set bytes (`Shared == 0` 4 KiB pages via `K32QueryWorkingSet`, matching Win11 Task Manager).
    pub private_working_set_bytes: usize,
}

/// Queries both total `WorkingSetSize` (`K32GetProcessMemoryInfo`) and private working-set memory
/// (`K32QueryWorkingSet`) for `pid`.
pub fn query_process_memory_snapshot(pid: u32) -> Result<ProcessMemorySnapshot, String> {
    let handle = unsafe {
        OpenProcess(
            PROCESS_QUERY_INFORMATION | PROCESS_VM_READ,
            BOOL(0),
            pid,
        )
        .or_else(|_| OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, BOOL(0), pid))
    }
    .map_err(|err| format!("OpenProcess(pid={pid}) 失败: {err}"))?;
    let _guard = WinHandleGuard(handle);

    let mut counters = PROCESS_MEMORY_COUNTERS {
        cb: size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        ..Default::default()
    };
    let ok = unsafe {
        K32GetProcessMemoryInfo(
            handle,
            &raw mut counters,
            size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        )
    };
    if !ok.as_bool() {
        return Err(format!("K32GetProcessMemoryInfo(pid={pid}) 返回失败"));
    }

    let mut ws_buf = vec![0_usize; 32_768];
    let mut query_ok = unsafe {
        K32QueryWorkingSet(
            handle,
            ws_buf.as_mut_ptr().cast::<c_void>(),
            (ws_buf.len() * size_of::<usize>()) as u32,
        )
    };
    if !query_ok.as_bool() && ws_buf[0] > 0 && ws_buf[0] < 1_048_576 {
        ws_buf.resize(ws_buf[0] + 2_048, 0);
        query_ok = unsafe {
            K32QueryWorkingSet(
                handle,
                ws_buf.as_mut_ptr().cast::<c_void>(),
                (ws_buf.len() * size_of::<usize>()) as u32,
            )
        };
    }

    let private_working_set_bytes = if query_ok.as_bool() {
        let count = ws_buf[0].min(ws_buf.len().saturating_sub(1));
        let private_pages = ws_buf[1..=count]
            .iter()
            .filter(|&&block_flags| (block_flags & 0x100) == 0)
            .count();
        private_pages * 4_096
    } else {
        counters.WorkingSetSize
    };

    Ok(ProcessMemorySnapshot {
        working_set_bytes: counters.WorkingSetSize,
        private_working_set_bytes,
    })
}

/// Queries the live working-set memory (`WorkingSetSize` in bytes) of `pid` via `K32GetProcessMemoryInfo`.
pub fn query_process_working_set_bytes(pid: u32) -> Result<usize, String> {
    query_process_memory_snapshot(pid).map(|snap| snap.working_set_bytes)
}

/// Hard-kills `pid` immediately via Win32 `TerminateProcess` and waits up to `timeout` for kernel exit.
pub fn hard_terminate_process_by_pid(pid: u32, timeout: Duration) -> Result<(), String> {
    if !is_process_alive(pid) {
        return Ok(());
    }
    let handle = unsafe {
        OpenProcess(
            PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION,
            BOOL(0),
            pid,
        )
    }
    .map_err(|err| format!("OpenProcess(PROCESS_TERMINATE, pid={pid}) 失败: {err}"))?;
    let _guard = WinHandleGuard(handle);

    let _ = unsafe { TerminateProcess(handle, 1) };
    let _ = unsafe { WaitForSingleObject(handle, timeout.as_millis().min(10_000) as u32) };

    let exited = wait_until(timeout, Duration::from_millis(25), || {
        (!is_process_alive(pid)).then_some(())
    })
    .is_some();

    if exited {
        Ok(())
    } else {
        Err(format!("TerminateProcess 后进程 {pid} 在超时内仍未退出"))
    }
}

/// Enumerates all running PIDs whose executable filename matches `expected_exe_name` (case-insensitive).
#[must_use]
pub fn enumerate_pids_by_exe_name(expected_exe_name: &str) -> HashSet<u32> {
    let mut pids = vec![0_u32; 4096];
    let mut bytes_returned = 0_u32;
    let ok = unsafe {
        K32EnumProcesses(
            pids.as_mut_ptr(),
            (pids.len() * size_of::<u32>()) as u32,
            &raw mut bytes_returned,
        )
    };
    if !ok.as_bool() {
        return HashSet::new();
    }

    let count = (bytes_returned as usize) / size_of::<u32>();
    let mut matched = HashSet::new();
    let mut path_buf = [0_u16; 1024];

    for &pid in &pids[..count] {
        if pid == 0 {
            continue;
        }
        let Ok(handle) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, BOOL(0), pid) })
        else {
            continue;
        };
        let _guard = WinHandleGuard(handle);
        let mut exit_code = 0_u32;
        if unsafe { GetExitCodeProcess(handle, &mut exit_code) }.is_err()
            || exit_code != (STILL_ACTIVE.0 as u32)
        {
            continue;
        }
        let mut cap = path_buf.len() as u32;
        if unsafe {
            QueryFullProcessImageNameW(
                handle,
                PROCESS_NAME_WIN32,
                PWSTR(path_buf.as_mut_ptr()),
                &raw mut cap,
            )
        }
        .is_ok()
            && cap > 0
        {
            let full_path = String::from_utf16_lossy(&path_buf[..(cap as usize)]);
            if let Some(base) = Path::new(&full_path).file_name().and_then(|n| n.to_str()) {
                if base.eq_ignore_ascii_case(expected_exe_name) {
                    matched.insert(pid);
                }
            }
        }
    }

    matched
}

const TH32CS_SNAPPROCESS_FLAG: u32 = 0x0000_0002;
const PROCESS_COMMAND_LINE_INFO_CLASS: u32 = 60;
const STATUS_INFO_LENGTH_MISMATCH_NT: i32 = 0xC000_0004_u32 as i32;
const STATUS_BUFFER_TOO_SMALL_NT: i32 = 0xC000_0023_u32 as i32;
const STATUS_BUFFER_OVERFLOW_NT: i32 = 0x8000_0005_u32 as i32;

#[repr(C)]
struct ProcessEntry32W {
    dw_size: u32,
    cnt_usage: u32,
    th32_process_id: u32,
    th32_default_heap_id: usize,
    th32_module_id: u32,
    cnt_threads: u32,
    th32_parent_process_id: u32,
    pc_pri_class_base: i32,
    dw_flags: u32,
    sz_exe_file: [u16; 260],
}

#[cfg(target_pointer_width = "64")]
const _: () = assert!(size_of::<ProcessEntry32W>() == 568);

#[repr(C)]
struct NtUnicodeString {
    length: u16,
    maximum_length: u16,
    buffer: *mut u16,
}

#[link(name = "kernel32")]
extern "system" {
    fn CreateToolhelp32Snapshot(dw_flags: u32, th32_process_id: u32) -> HANDLE;
    fn Process32FirstW(h_snapshot: HANDLE, lppe: *mut ProcessEntry32W) -> BOOL;
    fn Process32NextW(h_snapshot: HANDLE, lppe: *mut ProcessEntry32W) -> BOOL;
}

#[link(name = "ntdll")]
extern "system" {
    fn NtQueryInformationProcess(
        process_handle: HANDLE,
        process_information_class: u32,
        process_information: *mut c_void,
        process_information_length: u32,
        return_length: *mut u32,
    ) -> i32;
}

#[derive(Debug, Clone)]
struct ToolhelpProcessRow {
    pid: u32,
    parent_pid: u32,
    exe_name: String,
}

fn snapshot_process_table_in_process() -> Result<Vec<ToolhelpProcessRow>, String> {
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS_FLAG, 0) };
    if snapshot.is_invalid() || snapshot.0.is_null() {
        return Err(format!(
            "CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS) 失败: {}",
            windows::core::Error::from_win32()
        ));
    }
    let _snap_guard = WinHandleGuard(snapshot);

    let mut entry = ProcessEntry32W {
        dw_size: size_of::<ProcessEntry32W>() as u32,
        cnt_usage: 0,
        th32_process_id: 0,
        th32_default_heap_id: 0,
        th32_module_id: 0,
        cnt_threads: 0,
        th32_parent_process_id: 0,
        pc_pri_class_base: 0,
        dw_flags: 0,
        sz_exe_file: [0_u16; 260],
    };

    let mut rows = Vec::with_capacity(256);
    if !unsafe { Process32FirstW(snapshot, &raw mut entry) }.as_bool() {
        return Err(format!(
            "Process32FirstW 失败: {}",
            windows::core::Error::from_win32()
        ));
    }

    loop {
        let nul_pos = entry
            .sz_exe_file
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(entry.sz_exe_file.len());
        let exe_name = String::from_utf16_lossy(&entry.sz_exe_file[..nul_pos]);
        rows.push(ToolhelpProcessRow {
            pid: entry.th32_process_id,
            parent_pid: entry.th32_parent_process_id,
            exe_name,
        });

        entry.dw_size = size_of::<ProcessEntry32W>() as u32;
        if !unsafe { Process32NextW(snapshot, &raw mut entry) }.as_bool() {
            break;
        }
    }

    Ok(rows)
}

/// Queries the full command line of `pid` in-process via `NtQueryInformationProcess(ProcessCommandLineInformation = 60)`.
pub fn query_process_command_line_in_process(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    let handle =
        unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, BOOL(0), pid) }.ok()?;
    let _guard = WinHandleGuard(handle);

    let mut exit_code = 0_u32;
    if unsafe { GetExitCodeProcess(handle, &mut exit_code) }.is_err()
        || exit_code != (STILL_ACTIVE.0 as u32)
    {
        return None;
    }

    // 8-byte aligned buffer holding UNICODE_STRING followed by its UTF-16 payload.
    let mut aligned_buf: Vec<u64> = vec![0_u64; 1_024];
    for _ in 0..3 {
        let byte_cap = aligned_buf.len() * size_of::<u64>();
        let mut return_len = 0_u32;
        let status = unsafe {
            NtQueryInformationProcess(
                handle,
                PROCESS_COMMAND_LINE_INFO_CLASS,
                aligned_buf.as_mut_ptr().cast::<c_void>(),
                byte_cap as u32,
                &raw mut return_len,
            )
        };

        if status >= 0 {
            let ustr = unsafe { &*(aligned_buf.as_ptr().cast::<NtUnicodeString>()) };
            if ustr.buffer.is_null() || ustr.length == 0 {
                return Some(String::new());
            }
            let buf_start = aligned_buf.as_ptr() as usize;
            let buf_end = buf_start.saturating_add(byte_cap);
            let str_start = ustr.buffer as usize;
            let byte_len = (ustr.length as usize) & !1_usize;
            let str_end = str_start.saturating_add(byte_len);
            if str_start < buf_start || str_end > buf_end || !str_start.is_multiple_of(2) {
                return None;
            }
            let wide =
                unsafe { std::slice::from_raw_parts(ustr.buffer as *const u16, byte_len / 2) };
            return Some(String::from_utf16_lossy(wide));
        }

        if (status == STATUS_INFO_LENGTH_MISMATCH_NT
            || status == STATUS_BUFFER_TOO_SMALL_NT
            || status == STATUS_BUFFER_OVERFLOW_NT)
            && return_len > 0
            && (return_len as usize) <= 1_048_576
        {
            let next_u64_len = (return_len as usize)
                .div_ceil(size_of::<u64>())
                .saturating_add(32);
            if next_u64_len > aligned_buf.len() {
                aligned_buf.resize(next_u64_len, 0);
                continue;
            }
        }
        return None;
    }

    None
}

/// Lists all live `msedgewebview2.exe` PIDs belonging either to `daemon_pid`'s descendant process
/// tree or carrying `webview2_user_data_dir` in their command line, using pure in-process Win32
/// `CreateToolhelp32Snapshot` + `NtQueryInformationProcess`.
pub fn list_session_webview2_pids(
    daemon_pid: u32,
    webview2_user_data_dir: &Path,
) -> Result<Vec<u32>, String> {
    let resolved_dir = fs::canonicalize(webview2_user_data_dir)
        .unwrap_or_else(|_| webview2_user_data_dir.to_path_buf());
    let dir_lower = resolved_dir
        .to_string_lossy()
        .trim_start_matches(r"\\?\")
        .to_lowercase();

    let rows = snapshot_process_table_in_process()?;
    let mut by_parent: HashMap<u32, Vec<&ToolhelpProcessRow>> = HashMap::new();
    for row in &rows {
        by_parent.entry(row.parent_pid).or_default().push(row);
    }

    let mut queue = VecDeque::new();
    let mut visited = HashSet::new();
    let mut matched_wv2 = HashSet::new();

    if daemon_pid > 0 && visited.insert(daemon_pid) {
        queue.push_back(daemon_pid);
    }

    if !dir_lower.is_empty() {
        for row in &rows {
            if row.pid > 0 && row.exe_name.eq_ignore_ascii_case("msedgewebview2.exe") {
                if let Some(cmdline) = query_process_command_line_in_process(row.pid) {
                    if cmdline.to_lowercase().contains(&dir_lower) {
                        matched_wv2.insert(row.pid);
                        if visited.insert(row.pid) {
                            queue.push_back(row.pid);
                        }
                    }
                }
            }
        }
    }

    while let Some(curr_pid) = queue.pop_front() {
        if let Some(children) = by_parent.get(&curr_pid) {
            for child in children {
                if child.pid == 0 {
                    continue;
                }
                if child.exe_name.eq_ignore_ascii_case("msedgewebview2.exe") {
                    matched_wv2.insert(child.pid);
                }
                if visited.insert(child.pid) {
                    queue.push_back(child.pid);
                }
            }
        }
    }

    let mut live_pids: Vec<u32> = matched_wv2
        .into_iter()
        .filter(|&pid| is_process_alive(pid))
        .collect();
    live_pids.sort_unstable();
    Ok(live_pids)
}

fn sweep_session_webview2_processes(daemon_pid: u32, webview2_dir: &Path) {
    if let Ok(wv2_pids) = list_session_webview2_pids(daemon_pid, webview2_dir) {
        for wv_pid in wv2_pids {
            let _ = hard_terminate_process_by_pid(wv_pid, Duration::from_millis(1_000));
        }
    }
}

/// Spawn parameters for a controlled `lumapane_test_target.exe` GUI child process.
#[derive(Debug, Clone)]
pub struct TargetSpawnSpec {
    pub title: String,
    pub bounds: RectI32,
    pub state_file: PathBuf,
    pub pattern: TargetPatternMode,
}

/// RAII guard owning a spawned `lumapane_test_target.exe` GUI process and guaranteeing cleanup on `Drop`.
pub struct TargetProcessGuard {
    child: Child,
    pid: u32,
    hwnd: HwndId,
    state_file: PathBuf,
    title: String,
}

impl TargetProcessGuard {
    /// Launches `lumapane_test_target.exe` with `spec` and blocks until its top-level window is visible
    /// and its initial JSON state file is written.
    pub fn spawn(spec: TargetSpawnSpec) -> Result<Self, String> {
        ensure_per_monitor_v2_dpi();
        let target_exe = resolve_test_target_exe()?;
        if let Some(parent) = spec.state_file.parent() {
            fs::create_dir_all(parent)
                .map_err(|err| format!("创建靶机状态目录失败 ({}): {err}", parent.display()))?;
        }
        let _ = fs::remove_file(&spec.state_file);

        let mut child = Command::new(&target_exe)
            .arg("--title")
            .arg(&spec.title)
            .arg("--x")
            .arg(spec.bounds.left.to_string())
            .arg("--y")
            .arg(spec.bounds.top.to_string())
            .arg("--width")
            .arg(spec.bounds.width().to_string())
            .arg("--height")
            .arg(spec.bounds.height().to_string())
            .arg("--state-file")
            .arg(&spec.state_file)
            .arg("--pattern")
            .arg(spec.pattern.as_cli_str())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|err| format!("启动靶机 {} 失败: {err}", target_exe.display()))?;

        let pid = child.id();
        let found_hwnd = wait_until(
            Duration::from_secs(6),
            Duration::from_millis(25),
            || {
                let candidates = find_visible_windows_by_class(TARGET_WINDOW_CLASS, Some(pid));
                candidates.into_iter().find(|&h| is_valid_window(h))
            },
        );

        let Some(hwnd) = found_hwnd else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!(
                "等待靶机窗口显现超时 (pid={pid}, title={})",
                spec.title
            ));
        };

        Ok(Self {
            child,
            pid,
            hwnd,
            state_file: spec.state_file,
            title: spec.title,
        })
    }

    #[must_use]
    pub const fn pid(&self) -> u32 {
        self.pid
    }

    #[must_use]
    pub const fn hwnd(&self) -> HwndId {
        self.hwnd
    }

    #[must_use]
    pub fn raw_hwnd(&self) -> HWND {
        hwnd_from_id(self.hwnd)
    }

    #[must_use]
    pub fn title(&self) -> &str {
        &self.title
    }

    #[must_use]
    pub fn state_file(&self) -> &Path {
        &self.state_file
    }

    /// Reads the live click counter via Win32 `GetPropW` / `WM_TARGET_QUERY_CLICKS`.
    #[must_use]
    pub fn click_count(&self) -> u32 {
        read_target_window_clicks(self.hwnd)
    }

    /// Reads the JSON [`TargetStateSnapshot`] persisted on disk by the target process.
    pub fn read_state_snapshot(&self) -> Option<TargetStateSnapshot> {
        let raw = fs::read_to_string(&self.state_file).ok()?;
        serde_json::from_str(&raw).ok()
    }

    /// Screen rectangle of the clickable `"计数按钮"` control inside this target window.
    pub fn button_screen_rect(&self) -> Result<RectI32, String> {
        client_rect_to_screen(self.hwnd, TARGET_BUTTON_CLIENT_RECT)
    }
}

impl Drop for TargetProcessGuard {
    fn drop(&mut self) {
        if is_valid_window(self.hwnd) {
            unsafe {
                let _ = PostMessageW(hwnd_from_id(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
        let deadline = Instant::now() + Duration::from_millis(500);
        while Instant::now() < deadline {
            if let Ok(Some(_)) = self.child.try_wait() {
                return;
            }
            thread::sleep(Duration::from_millis(20));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// RAII guard for an isolated `lumapane.exe` daemon instance (`LUMAPANE_DATA_DIR` + `WEBVIEW2_USER_DATA_FOLDER`).
pub struct DaemonProcessGuard {
    exe_path: PathBuf,
    is_release: bool,
    child: Child,
    pid: u32,
    data_dir: PathBuf,
    webview2_dir: PathBuf,
}

impl DaemonProcessGuard {
    /// Writes `initial_config` into `<data_dir>/config.json` (if `Some`), spawns `lumapane.exe`
    /// with isolated `LUMAPANE_DATA_DIR` and `WEBVIEW2_USER_DATA_FOLDER`, and waits until its
    /// `LumaPane.KernelMessagePump` `HWND_MESSAGE` pump is live.
    pub fn spawn_isolated(
        data_dir: PathBuf,
        webview2_dir: PathBuf,
        initial_config: Option<&AppConfig>,
    ) -> Result<Self, String> {
        ensure_per_monitor_v2_dpi();
        let (exe_path, is_release) = resolve_lumapane_exe()?;
        fs::create_dir_all(&data_dir)
            .map_err(|err| format!("创建隔离数据目录失败 ({}): {err}", data_dir.display()))?;
        fs::create_dir_all(&webview2_dir).map_err(|err| {
            format!(
                "创建隔离 WebView2 目录失败 ({}): {err}",
                webview2_dir.display()
            )
        })?;

        if let Some(cfg) = initial_config {
            let cfg_path = data_dir.join("config.json");
            atomic_write_json(&cfg_path, cfg)
                .map_err(|err| format!("写入初始隔离 config.json 失败: {err}"))?;
        }

        let mut child = Command::new(&exe_path)
            .env("LUMAPANE_DATA_DIR", &data_dir)
            .env("WEBVIEW2_USER_DATA_FOLDER", &webview2_dir)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|err| format!("启动 lumapane.exe 失败 ({}): {err}", exe_path.display()))?;

        let pid = child.id();
        let pump_ready = wait_until(
            Duration::from_secs(10),
            Duration::from_millis(40),
            || {
                if let Ok(Some(status)) = child.try_wait() {
                    return Some(Err(format!(
                        "lumapane.exe 在就绪前意外退出 (status={status})"
                    )));
                }
                find_message_only_window_for_pid("LumaPane.KernelMessagePump", pid).map(Ok)
            },
        );

        match pump_ready {
            Some(Ok(_pump_hwnd)) => {
                // Allow Tauri setup() tray/single-instance completion after kernel spawn.
                sleep_pumping(Duration::from_millis(250));
                Ok(Self {
                    exe_path,
                    is_release,
                    child,
                    pid,
                    data_dir,
                    webview2_dir,
                })
            }
            Some(Err(err)) => {
                let _ = child.kill();
                let _ = child.wait();
                sweep_session_webview2_processes(pid, &webview2_dir);
                Err(err)
            }
            None => {
                let _ = child.kill();
                let _ = child.wait();
                sweep_session_webview2_processes(pid, &webview2_dir);
                Err(format!(
                    "等待 lumapane.exe (pid={pid}) 初始化 LumaPane.KernelMessagePump 超时"
                ))
            }
        }
    }

    #[must_use]
    pub const fn pid(&self) -> u32 {
        self.pid
    }

    #[must_use]
    pub const fn is_release_binary(&self) -> bool {
        self.is_release
    }

    #[must_use]
    pub fn exe_path(&self) -> &Path {
        &self.exe_path
    }

    #[must_use]
    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    #[must_use]
    pub fn webview2_dir(&self) -> &Path {
        &self.webview2_dir
    }

    #[must_use]
    pub fn is_alive(&mut self) -> bool {
        match self.child.try_wait() {
            Ok(Some(_)) => false,
            Ok(None) => is_process_alive(self.pid),
            Err(_) => is_process_alive(self.pid),
        }
    }

    /// Invokes a secondary `lumapane.exe --open-settings` handoff against the running primary daemon.
    pub fn invoke_open_settings(&self) -> Result<(), String> {
        let status = Command::new(&self.exe_path)
            .arg("--open-settings")
            .env("LUMAPANE_DATA_DIR", &self.data_dir)
            .env("WEBVIEW2_USER_DATA_FOLDER", &self.webview2_dir)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map_err(|err| format!("调用 lumapane.exe --open-settings 失败: {err}"))?;

        if !status.success() {
            return Err(format!(
                "lumapane.exe --open-settings 返回非零退出码: {status}"
            ));
        }
        Ok(())
    }

    /// Invokes `lumapane.exe --quit` and waits for the primary daemon process to exit cleanly.
    pub fn invoke_graceful_quit(&mut self, timeout: Duration) -> Result<(), String> {
        if !self.is_alive() {
            return Ok(());
        }
        let _ = Command::new(&self.exe_path)
            .arg("--quit")
            .env("LUMAPANE_DATA_DIR", &self.data_dir)
            .env("WEBVIEW2_USER_DATA_FOLDER", &self.webview2_dir)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();

        let exited = wait_until(timeout, Duration::from_millis(40), || {
            (!self.is_alive()).then_some(())
        })
        .is_some();

        if exited {
            let _ = self.child.wait();
            Ok(())
        } else {
            Err(format!(
                "lumapane.exe --quit 后主进程 (pid={}) 未在 {:?} 内退出",
                self.pid, timeout
            ))
        }
    }

    /// Simulates a sudden crash / power loss via Win32 `TerminateProcess`.
    pub fn hard_terminate_now(&mut self) -> Result<(), String> {
        hard_terminate_process_by_pid(self.pid, Duration::from_secs(4))?;
        let _ = self.child.wait();
        Ok(())
    }
}

impl Drop for DaemonProcessGuard {
    fn drop(&mut self) {
        if self.is_alive() {
            let _ = self.invoke_graceful_quit(Duration::from_millis(2_000));
        }
        if self.is_alive() {
            let _ = hard_terminate_process_by_pid(self.pid, Duration::from_millis(1_500));
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
        sweep_session_webview2_processes(self.pid, &self.webview2_dir);
    }
}

/// Host-safe RAII guard for launching a single isolated Windows `notepad.exe` window.
///
/// Snapshots every pre-existing top-level `Notepad` `HWND` and `notepad.exe` PID before launch,
/// binds strictly to the newly created `Notepad` `HWND` (`!pre_existing_hwnds.contains(&hwnd)`),
/// closes only that `HWND` via `WM_CLOSE`, and refuses to kill any PID present in `pre_existing_pids`.
pub struct SafeNotepadGuard {
    pre_existing_hwnds: HashSet<HwndId>,
    pre_existing_pids: HashSet<u32>,
    launcher_child: Option<Child>,
    notepad_hwnd: HwndId,
    owner_pid: u32,
    closed: bool,
}

impl SafeNotepadGuard {
    /// Launches system `C:\Windows\System32\notepad.exe` opening `clean_txt_file` and discovers
    /// the brand-new top-level `Notepad` window without touching any pre-existing user Notepad window.
    pub fn spawn(clean_txt_file: &Path) -> Result<Self, String> {
        ensure_per_monitor_v2_dpi();
        let sys_notepad = PathBuf::from(r"C:\Windows\System32\notepad.exe");
        if !sys_notepad.is_file() {
            return Err(format!(
                "当前系统不存在标准记事本路径: {}",
                sys_notepad.display()
            ));
        }

        if let Some(parent) = clean_txt_file.parent() {
            fs::create_dir_all(parent)
                .map_err(|err| format!("创建记事本测试目录失败 ({}): {err}", parent.display()))?;
        }
        fs::write(
            clean_txt_file,
            "LumaPane Real Windows System Application Verification\r\nTopMost + 75% Opacity\r\n",
        )
        .map_err(|err| format!("写入记事本测试文本文件失败: {err}"))?;

        let pre_existing_hwnds = snapshot_all_top_level_windows_by_class("Notepad");
        let pre_existing_pids = enumerate_pids_by_exe_name("notepad.exe");

        let mut child = Command::new(&sys_notepad)
            .arg(clean_txt_file)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|err| format!("启动 C:\\Windows\\System32\\notepad.exe 失败: {err}"))?;

        let discovered = wait_until(
            Duration::from_secs(8),
            Duration::from_millis(40),
            || {
                let current_hwnds = snapshot_all_top_level_windows_by_class("Notepad");
                for candidate in current_hwnds {
                    if pre_existing_hwnds.contains(&candidate) {
                        continue;
                    }
                    if is_valid_window(candidate)
                        && is_window_visible(candidate)
                        && !is_window_cloaked(candidate)
                    {
                        let mut owner_pid = 0_u32;
                        unsafe {
                            GetWindowThreadProcessId(
                                hwnd_from_id(candidate),
                                Some(&mut owner_pid),
                            );
                        }
                        if owner_pid != 0 {
                            return Some((candidate, owner_pid));
                        }
                    }
                }
                None
            },
        );

        let Some((notepad_hwnd, owner_pid)) = discovered else {
            let child_pid = child.id();
            if !pre_existing_pids.contains(&child_pid) {
                let _ = child.kill();
                let _ = child.wait();
            }
            return Err("启动 notepad.exe 后未检测到新创建的顶层 Notepad 窗口".to_string());
        };

        Ok(Self {
            pre_existing_hwnds,
            pre_existing_pids,
            launcher_child: Some(child),
            notepad_hwnd,
            owner_pid,
            closed: false,
        })
    }

    #[must_use]
    pub const fn hwnd(&self) -> HwndId {
        self.notepad_hwnd
    }

    #[must_use]
    pub const fn owner_pid(&self) -> u32 {
        self.owner_pid
    }

    #[must_use]
    pub fn pre_existing_hwnds(&self) -> &HashSet<HwndId> {
        &self.pre_existing_hwnds
    }

    #[must_use]
    pub fn pre_existing_pids(&self) -> &HashSet<u32> {
        &self.pre_existing_pids
    }

    /// Cleanly closes ONLY the newly spawned `Notepad` window via `WM_CLOSE`, verifying all
    /// pre-existing user `Notepad` windows remain intact.
    pub fn close_cleanly(&mut self) -> Result<(), String> {
        if self.closed {
            return Ok(());
        }
        self.closed = true;

        if !self.pre_existing_hwnds.contains(&self.notepad_hwnd)
            && is_valid_window(self.notepad_hwnd)
        {
            unsafe {
                let _ = PostMessageW(
                    hwnd_from_id(self.notepad_hwnd),
                    WM_CLOSE,
                    WPARAM(0),
                    LPARAM(0),
                );
            }

            let window_closed = wait_until(
                Duration::from_secs(3),
                Duration::from_millis(30),
                || (!is_valid_window(self.notepad_hwnd)).then_some(()),
            )
            .is_some();

            if !window_closed && !self.pre_existing_pids.contains(&self.owner_pid) {
                let _ =
                    hard_terminate_process_by_pid(self.owner_pid, Duration::from_millis(1_500));
            }
        }

        // Wait briefly for brand-new notepad.exe PID to exit if it owns no other Notepad windows.
        if !self.pre_existing_pids.contains(&self.owner_pid) && is_process_alive(self.owner_pid) {
            let _ = wait_until(
                Duration::from_millis(1_200),
                Duration::from_millis(40),
                || (!is_process_alive(self.owner_pid)).then_some(()),
            );
            if is_process_alive(self.owner_pid) {
                let any_pre_existing_on_same_pid =
                    self.pre_existing_hwnds.iter().any(|&old_hwnd| {
                        if !is_valid_window(old_hwnd) {
                            return false;
                        }
                        let mut pid = 0_u32;
                        unsafe {
                            GetWindowThreadProcessId(hwnd_from_id(old_hwnd), Some(&mut pid));
                        }
                        pid == self.owner_pid
                    });
                if !any_pre_existing_on_same_pid {
                    let _ = hard_terminate_process_by_pid(
                        self.owner_pid,
                        Duration::from_millis(1_500),
                    );
                }
            }
        }

        if let Some(mut launcher) = self.launcher_child.take() {
            let launcher_pid = launcher.id();
            if !self.pre_existing_pids.contains(&launcher_pid) {
                if let Ok(None) = launcher.try_wait() {
                    let _ = launcher.kill();
                }
                let _ = launcher.wait();
            }
        }

        for &old_hwnd in &self.pre_existing_hwnds {
            if !is_valid_window(old_hwnd) {
                return Err(format!(
                    "测试前已存在的用户 Notepad 窗口意外失效 (hwnd={})",
                    old_hwnd.as_i64()
                ));
            }
        }

        Ok(())
    }
}

impl Drop for SafeNotepadGuard {
    fn drop(&mut self) {
        let _ = self.close_cleanly();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn harness_links_core_win32_and_overlay() {
        assert_eq!(crate_version(), lumapane_core::crate_version());
        assert_eq!(crate_version(), lumapane_win32::crate_version());
        assert_eq!(crate_version(), lumapane_overlay::crate_version());
    }

    #[test]
    fn isolated_base_config_clears_hotkeys_and_autostart() {
        let cfg = isolated_base_config();
        assert!(!cfg.general.launch_at_startup);
        assert!(!cfg.general.run_as_admin);
        for action in HotkeyAction::ALL {
            assert!(action.get_from_config(&cfg.hotkeys).is_empty());
        }
    }

    #[test]
    fn in_process_toolhelp_and_nt_command_line_query_inspect_current_process() {
        let self_pid = std::process::id();
        let cmdline = query_process_command_line_in_process(self_pid)
            .expect("query current test runner command line via NtQueryInformationProcess");
        assert!(
            !cmdline.is_empty(),
            "current process command line must be non-empty"
        );
        let wv2 = list_session_webview2_pids(self_pid, Path::new(r"Z:\nonexistent-wv2-e2e-probe"))
            .expect("in-process Toolhelp WebView2 scan");
        assert!(wv2.is_empty());
    }
}
