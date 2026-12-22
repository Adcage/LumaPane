//! `SetWinEventHook` RAII subscription and thread-local out-of-context event dispatch.
//!
//! Subscribes strictly to four narrow `EVENT_*` ranges on the dedicated Win32 kernel
//! message-pump thread so irrelevant accessibility, focus, and value-change events
//! are never marshalled into the process.

use std::cell::RefCell;
use std::marker::PhantomData;

use lumapane_core::HwndId;
use tracing::debug;
use windows::core::Error as WinError;
use windows::Win32::Foundation::{HMODULE, HWND};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::WindowsAndMessaging::{
    CHILDID_SELF, EVENT_OBJECT_CREATE, EVENT_OBJECT_HIDE, EVENT_OBJECT_LOCATIONCHANGE,
    EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZEEND, EVENT_SYSTEM_MINIMIZESTART, OBJID_WINDOW,
    WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS,
};

use crate::dpi::id_from_hwnd;
use crate::error::{Win32Error, Win32Result};

const MODULE_NAME: &str = "win32::hook";

/// Targeted WinEvent ranges subscribed by the LumaPane Win32 kernel thread:
/// 1. `EVENT_SYSTEM_FOREGROUND` (`0x0003`)
/// 2. `EVENT_SYSTEM_MINIMIZESTART..=EVENT_SYSTEM_MINIMIZEEND` (`0x0016..=0x0017`)
/// 3. `EVENT_OBJECT_CREATE..=EVENT_OBJECT_HIDE` (`0x8000..=0x8003`: create, destroy, show, hide)
/// 4. `EVENT_OBJECT_LOCATIONCHANGE` (`0x800B`)
pub const KERNEL_WINEVENT_RANGES: [(u32, u32); 4] = [
    (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
    (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
    (EVENT_OBJECT_CREATE, EVENT_OBJECT_HIDE),
    (EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE),
];

/// Filtered window-level event notification forwarded from `WinEventProc`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct WinEventNotification {
    /// Raw Win32 `EVENT_*` identifier.
    pub event: u32,
    /// Target window handle associated with the event.
    pub hwnd: HwndId,
}

type WinEventCallback = Box<dyn Fn(WinEventNotification)>;

thread_local! {
    static THREAD_WINEVENT_CALLBACK: RefCell<Option<WinEventCallback>> = const { RefCell::new(None) };
}

/// FFI callback invoked by Windows on the hook-installing message-pump thread.
///
/// Wraps the entire body in `catch_unwind` to guarantee no Rust panic ever unwinds
/// across a Win32 system callback boundary.
unsafe extern "system" fn win_event_proc(
    _h_win_event_hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    id_object: i32,
    id_child: i32,
    _id_event_thread: u32,
    _dwms_event_time: u32,
) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if hwnd.is_invalid()
            || hwnd.0.is_null()
            || id_object != OBJID_WINDOW.0
            || id_child != (CHILDID_SELF as i32)
        {
            return;
        }

        let notification = WinEventNotification {
            event,
            hwnd: id_from_hwnd(hwnd),
        };

        let _ = THREAD_WINEVENT_CALLBACK.try_with(|slot| {
            if let Ok(borrow) = slot.try_borrow() {
                if let Some(callback) = borrow.as_ref() {
                    callback(notification);
                }
            }
        });
    }));
}

/// RAII guard owning installed `HWINEVENTHOOK` handles on the current Win32 message-pump thread.
///
/// Automatically unhooks every handle via `UnhookWinEvent` and clears the thread-local
/// event callback when dropped.
pub struct WinEventHookGuard {
    hooks: Vec<HWINEVENTHOOK>,
    _not_send: PhantomData<*mut ()>,
}

impl WinEventHookGuard {
    /// Installs the four narrow `SetWinEventHook` ranges on the calling thread.
    ///
    /// When `skip_own_process` is `true` (production), `WINEVENT_SKIPOWNPROCESS` is included
    /// so LumaPane's own overlay and settings windows never generate hook callbacks.
    /// When `skip_own_process` is `false` (same-process integration tests), events from
    /// test windows created inside the current process are delivered normally.
    pub fn install<F>(skip_own_process: bool, callback: F) -> Win32Result<Self>
    where
        F: Fn(WinEventNotification) + 'static,
    {
        let flags = if skip_own_process {
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS
        } else {
            WINEVENT_OUTOFCONTEXT
        };

        THREAD_WINEVENT_CALLBACK.with(|slot| {
            *slot.borrow_mut() = Some(Box::new(callback));
        });

        let mut guard = Self {
            hooks: Vec::with_capacity(KERNEL_WINEVENT_RANGES.len()),
            _not_send: PhantomData,
        };

        for (event_min, event_max) in KERNEL_WINEVENT_RANGES {
            let handle = unsafe {
                SetWinEventHook(
                    event_min,
                    event_max,
                    HMODULE::default(),
                    Some(win_event_proc),
                    0,
                    0,
                    flags,
                )
            };

            if handle.is_invalid() || handle.0.is_null() {
                return Err(Win32Error::WinApi {
                    context: "SetWinEventHook",
                    source: WinError::from_win32(),
                });
            }

            guard.hooks.push(handle);
        }

        debug!(
            module = MODULE_NAME,
            action = "install_winevent_hooks",
            hook_count = guard.hooks.len(),
            skip_own_process,
            "Installed narrow out-of-context WinEvent hooks"
        );

        Ok(guard)
    }

    /// Returns the number of active `HWINEVENTHOOK` subscriptions held by this guard.
    #[must_use]
    pub fn hook_count(&self) -> usize {
        self.hooks.len()
    }
}

impl Drop for WinEventHookGuard {
    fn drop(&mut self) {
        let _ = THREAD_WINEVENT_CALLBACK.try_with(|slot| {
            if let Ok(mut borrow) = slot.try_borrow_mut() {
                *borrow = None;
            }
        });

        for handle in self.hooks.drain(..) {
            if !handle.is_invalid() && !handle.0.is_null() {
                unsafe {
                    let _ = UnhookWinEvent(handle);
                }
            }
        }
    }
}
