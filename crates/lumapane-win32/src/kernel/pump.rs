use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::mpsc;
use std::time::Instant;

use lumapane_core::{
    AppConfig, CompiledAppRules,
    GpuAdapterInfo, HwndId, KernelCommand,
};
use tracing::{info, warn};
use windows::core::{w, Error as WinError, PCWSTR};
use windows::Win32::Foundation::{
    GetLastError, ERROR_CLASS_ALREADY_EXISTS, HINSTANCE, HWND,
    LPARAM, LRESULT, POINT, S_FALSE, S_OK, WIN32_ERROR, WPARAM,
};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetCursorPos, GetMessageW, KillTimer, RegisterClassW, SetTimer, TranslateMessage, HWND_MESSAGE, MSG, WINDOW_EX_STYLE,
    WINDOW_STYLE, WM_INPUT, WM_TIMER, WNDCLASSW,
};

use crate::dpi::id_from_hwnd;
use crate::error::{Win32Error, Win32Result};
use crate::hook::{WinEventHookGuard, WinEventNotification};
use crate::hover_timer::HoverOpacityAnimator;
use crate::registry::{
    reconcile_crash_ledger_on_startup,
    WindowStateRegistry,
};

use super::wheel_input::{compile_modifier_wheel_bindings, decode_raw_keyboard_event};
use super::{
    KernelRuntime, KernelSpawnOptions, MODULE_NAME, OverlayController, PUMP_CLASS_INIT, WM_APP_WAKE,
};

pub(super) struct ComStaGuard {
    pub(super) active: bool,
}

impl ComStaGuard {
    pub(super) fn init() -> Win32Result<Self> {
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        if hr == S_OK || hr == S_FALSE {
            Ok(Self { active: true })
        } else {
            Err(Win32Error::WinApi {
                context: "CoInitializeEx(COINIT_APARTMENTTHREADED)",
                source: WinError::from(hr),
            })
        }
    }
}

impl Drop for ComStaGuard {
    fn drop(&mut self) {
        if self.active {
            unsafe {
                CoUninitialize();
            }
        }
    }
}

pub(super) struct MessageWindowGuard {
    pub(super) hwnd: HWND,
}

impl MessageWindowGuard {
    pub(super) fn create() -> Win32Result<Self> {
        let module =
            unsafe { GetModuleHandleW(PCWSTR::null()) }.map_err(|source| Win32Error::WinApi {
                context: "GetModuleHandleW",
                source,
            })?;
        let hinstance = HINSTANCE(module.0);

        register_pump_window_class(hinstance)?;

        let hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("LumaPane.KernelMessagePump"),
                w!("LumaPaneKernelWakePump"),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                None,
                hinstance,
                None,
            )
        }
        .map_err(|source| Win32Error::WinApi {
            context: "CreateWindowExW(HWND_MESSAGE)",
            source,
        })?;

        Ok(Self { hwnd })
    }

    pub(super) fn id(&self) -> HwndId {
        id_from_hwnd(self.hwnd)
    }
}

impl Drop for MessageWindowGuard {
    fn drop(&mut self) {
        if !self.hwnd.is_invalid() && !self.hwnd.0.is_null() {
            unsafe {
                let _ = DestroyWindow(self.hwnd);
            }
        }
    }
}

pub(super) fn register_pump_window_class(hinstance: HINSTANCE) -> Win32Result<()> {
    let mut reg_error: Option<Win32Error> = None;

    PUMP_CLASS_INIT.call_once(|| {
        let wc = WNDCLASSW {
            lpfnWndProc: Some(kernel_message_wnd_proc),
            hInstance: hinstance,
            lpszClassName: w!("LumaPane.KernelMessagePump"),
            ..Default::default()
        };

        let atom = unsafe { RegisterClassW(&wc) };
        if atom == 0 {
            let last_err = unsafe { GetLastError() };
            if last_err != ERROR_CLASS_ALREADY_EXISTS && last_err != WIN32_ERROR(0) {
                reg_error = Some(Win32Error::WinApi {
                    context: "RegisterClassW(LumaPane.KernelMessagePump)",
                    source: WinError::from_hresult(last_err.to_hresult()),
                });
            }
        }
    });

    if let Some(err) = reg_error {
        Err(err)
    } else {
        Ok(())
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) enum PendingKernelEvent {
    WakeCommands,
    Timer(usize),
    WinEvent(WinEventNotification),
    RawKey { vkey: u16, is_up: bool },
}


thread_local! {
    static PENDING_EVENTS: RefCell<VecDeque<PendingKernelEvent>> = const { RefCell::new(VecDeque::new()) };
    static KERNEL_RUNTIME: RefCell<Option<KernelRuntime>> = const { RefCell::new(None) };
}

pub(super) fn push_pending_event(event: PendingKernelEvent) {
    let _ = PENDING_EVENTS.try_with(|queue| {
        if let Ok(mut borrow) = queue.try_borrow_mut() {
            borrow.push_back(event);
        }
    });
}

pub(super) fn pop_pending_event() -> Option<PendingKernelEvent> {
    PENDING_EVENTS
        .try_with(|queue| queue.try_borrow_mut().ok().and_then(|mut q| q.pop_front()))
        .ok()
        .flatten()
}

pub(super) fn enqueue_and_drain_kernel_event(event: PendingKernelEvent) {
    push_pending_event(event);
    drain_pending_kernel_events();
}

pub(super) fn drain_pending_kernel_events() {
    let _ = KERNEL_RUNTIME.try_with(|slot| {
        let Ok(mut borrow) = slot.try_borrow_mut() else {
            return;
        };
        let Some(runtime) = borrow.as_mut() else {
            return;
        };

        while let Some(event) = pop_pending_event() {
            runtime.dispatch_event(event);
            if runtime.shutting_down {
                break;
            }
        }
    });
}

/// FFI `WndProc` for the hidden `HWND_MESSAGE` command-wakeup window.
///
/// Wraps all Rust logic in `catch_unwind` so panics can never unwind into `user32.dll`.
unsafe extern "system" fn kernel_message_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match msg {
        WM_APP_WAKE => {
            enqueue_and_drain_kernel_event(PendingKernelEvent::WakeCommands);
            LRESULT(0)
        }
        WM_TIMER => {
            enqueue_and_drain_kernel_event(PendingKernelEvent::Timer(wparam.0));
            LRESULT(0)
        }
        WM_INPUT => {
            if let Some((vkey, is_up)) = decode_raw_keyboard_event(lparam) {
                enqueue_and_drain_kernel_event(PendingKernelEvent::RawKey { vkey, is_up });
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }));

    result.unwrap_or(LRESULT(0))
}

pub(super) fn run_kernel_thread<F, O>(
    options: KernelSpawnOptions,
    overlay_factory: F,
    cmd_rx: mpsc::Receiver<KernelCommand>,
    startup_tx: mpsc::SyncSender<Win32Result<(HwndId, Option<GpuAdapterInfo>)>>,
) where
    F: FnOnce(&AppConfig) -> Win32Result<O>,
    O: OverlayController,
{
    let init_res = (|| -> Win32Result<(
        ComStaGuard,
        MessageWindowGuard,
        WinEventHookGuard,
        Option<GpuAdapterInfo>,
    )> {
        let com_guard = ComStaGuard::init()?;

        if options.reconcile_crash_ledger {
            let recovered = reconcile_crash_ledger_on_startup(&options.ledger_store)?;
            if recovered > 0 {
                info!(
                    module = MODULE_NAME,
                    action = "startup_crash_reconcile",
                    recovered_count = recovered,
                    "Recovered external windows from pre-crash ledger on kernel startup"
                );
            }
        }

        let registry = WindowStateRegistry::new(options.ledger_store)?;
        let compiled_rules = CompiledAppRules::compile(&options.initial_config.app_rules)?;
        let hover_animator = HoverOpacityAnimator::new();
        let overlay = overlay_factory(&options.initial_config)?;
        let gpu_info = overlay.query_gpu_adapter();

        let window_guard = MessageWindowGuard::create()?;
        let wake_hwnd = window_guard.id();

        let modifier_wheel_bindings = compile_modifier_wheel_bindings(&options.initial_config);
        let mut runtime = KernelRuntime {
            wake_hwnd,
            excluded_pid: options.excluded_pid,
            config: options.initial_config,
            compiled_rules,
            registry,
            hover_animator,
            overlay: Box::new(overlay),
            on_overlay_config_mutation: options.on_overlay_config_mutation,
            on_remembered_app_state_changed: options.on_remembered_app_state_changed,
            cmd_rx,
            start_instant: Instant::now(),
            hover_poll_timer_active: false,
            hover_anim_timer_active: false,
            ui_periodic_timer_active: false,
            ui_periodic_interval_ms: 0,
            modifier_wheel_bindings,
            modifier_wheel_raw_registered: false,
            modifier_wheel_suspended: false,
            modifier_wheel_arm_timer_active: false,
            pending_modifier_wheel_arm: None,
            modifier_wheel_other_key_down: false,
            modifier_wheel_toggle_candidate: None,
            last_triggered_modifier_chord: None,
            pending_profile_hwnds: HashMap::new(),
            auto_applied_hwnds: HashSet::new(),
            shutting_down: false,
            shutdown_cleaned_up: false,
            shutdown_acks: Vec::new(),
        };
        runtime.sync_modifier_wheel_raw_input();
        runtime.sync_timers();

        KERNEL_RUNTIME.with(|slot| {
            *slot.borrow_mut() = Some(runtime);
        });

        let skip_own_process = options.excluded_pid.is_some();
        let hook_guard = match WinEventHookGuard::install(skip_own_process, |notification| {
            enqueue_and_drain_kernel_event(PendingKernelEvent::WinEvent(notification));
        }) {
            Ok(guard) => guard,
            Err(err) => {
                KERNEL_RUNTIME.with(|slot| {
                    if let Some(mut rt) = slot.borrow_mut().take() {
                        rt.perform_shutdown_cleanup();
                    }
                });
                return Err(err);
            }
        };

        Ok((com_guard, window_guard, hook_guard, gpu_info))
    })();

    let (com_guard, window_guard, hook_guard, gpu_info) = match init_res {
        Ok(components) => components,
        Err(err) => {
            let _ = startup_tx.send(Err(err));
            return;
        }
    };

    let wake_hwnd = window_guard.id();
    if startup_tx.send(Ok((wake_hwnd, gpu_info))).is_err() {
        drop(hook_guard);
        KERNEL_RUNTIME.with(|slot| {
            if let Some(mut rt) = slot.borrow_mut().take() {
                rt.perform_shutdown_cleanup();
            }
        });
        drop(window_guard);
        drop(com_guard);
        return;
    }

    enqueue_and_drain_kernel_event(PendingKernelEvent::WakeCommands);

    loop {
        let mut msg = MSG::default();
        let ret = unsafe { GetMessageW(&mut msg, HWND::default(), 0, 0) };
        if ret.0 == 0 {
            break;
        }
        if ret.0 == -1 {
            let err = WinError::from_win32();
            warn!(
                module = MODULE_NAME,
                action = "get_message_error",
                error = %err,
                "GetMessageW returned -1; terminating Win32 kernel loop"
            );
            break;
        }

        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        drain_pending_kernel_events();
    }

    drop(hook_guard);

    let shutdown_acks = KERNEL_RUNTIME.with(|slot| {
        let mut borrow = slot.borrow_mut();
        if let Some(mut rt) = borrow.take() {
            rt.perform_shutdown_cleanup();
            while let Ok(trailing_cmd) = rt.cmd_rx.try_recv() {
                if let KernelCommand::Shutdown(extra_ack) = trailing_cmd {
                    rt.shutdown_acks.push(extra_ack);
                }
            }
            std::mem::take(&mut rt.shutdown_acks)
        } else {
            Vec::new()
        }
    });

    PENDING_EVENTS.with(|queue| {
        queue.borrow_mut().clear();
    });

    drop(window_guard);
    drop(com_guard);

    for ack_tx in shutdown_acks {
        let _ = ack_tx.send(());
    }
}

pub(super) fn set_win32_timer_state(
    hwnd: HWND,
    timer_id: usize,
    interval_ms: u32,
    currently_active: &mut bool,
    should_be_active: bool,
) {
    if should_be_active && !*currently_active {
        let res = unsafe { SetTimer(hwnd, timer_id, interval_ms, None) };
        if res != 0 {
            *currently_active = true;
        } else {
            let err = WinError::from_win32();
            warn!(
                module = MODULE_NAME,
                action = "set_timer_failed",
                timer_id,
                interval_ms,
                error = %err,
                "Failed to arm on-demand Win32 kernel timer"
            );
        }
    } else if !should_be_active && *currently_active {
        unsafe {
            let _ = KillTimer(hwnd, timer_id);
        }
        *currently_active = false;
    }
}

pub(super) fn query_cursor_pos() -> Option<(i32, i32)> {
    let mut pt = POINT::default();
    if unsafe { GetCursorPos(&mut pt) }.is_ok() {
        Some((pt.x, pt.y))
    } else {
        None
    }
}
