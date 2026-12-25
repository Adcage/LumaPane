
use lumapane_core::HwndId;
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetWindowThreadProcessId,
};

use crate::dpi::hwnd_from_id;

pub(super) static ATTACH_INPUT_MUTEX: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub(super) struct ThreadInputAttachGuard<'a> {
    pub(super) _lock: std::sync::MutexGuard<'a, ()>,
    pub(super) pairs: [(u32, u32, bool); 3],
}

impl ThreadInputAttachGuard<'_> {
    pub(super) fn try_attach_for_window(hwnd: HwndId) -> Self {
        let lock = match ATTACH_INPUT_MUTEX.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        let current_tid = unsafe { GetCurrentThreadId() };
        let window_tid = unsafe { GetWindowThreadProcessId(hwnd_from_id(hwnd), None) };
        let fg_hwnd = unsafe { GetForegroundWindow() };
        let fg_tid = if fg_hwnd.0.is_null() {
            0
        } else {
            unsafe { GetWindowThreadProcessId(fg_hwnd, None) }
        };

        let pairs = compute_thread_attach_pairs(
            current_tid,
            fg_tid,
            window_tid,
            |from_tid, to_tid| unsafe { AttachThreadInput(from_tid, to_tid, true).as_bool() },
        );

        Self { _lock: lock, pairs }
    }
}

pub(super) fn compute_thread_attach_pairs<F>(
    current_tid: u32,
    fg_tid: u32,
    window_tid: u32,
    mut attach_fn: F,
) -> [(u32, u32, bool); 3]
where
    F: FnMut(u32, u32) -> bool,
{
    let mut pairs = [(0_u32, 0_u32, false); 3];
    if current_tid == 0 {
        return pairs;
    }

    if fg_tid != 0 && fg_tid != current_tid {
        let ok = attach_fn(current_tid, fg_tid);
        pairs[0] = (current_tid, fg_tid, ok);
    }

    if window_tid != 0
        && fg_tid != 0
        && fg_tid != current_tid
        && window_tid != fg_tid
        && window_tid != current_tid
    {
        let ok = attach_fn(window_tid, fg_tid);
        pairs[1] = (window_tid, fg_tid, ok);
    }

    if window_tid != 0
        && window_tid != current_tid
        && window_tid != fg_tid
        && !(pairs[0].2 && pairs[1].2)
    {
        let ok = attach_fn(current_tid, window_tid);
        pairs[2] = (current_tid, window_tid, ok);
    }

    pairs
}

impl Drop for ThreadInputAttachGuard<'_> {
    fn drop(&mut self) {
        for &(from_tid, to_tid, attached) in self.pairs.iter().rev() {
            if attached {
                unsafe {
                    let _ = AttachThreadInput(from_tid, to_tid, false);
                }
            }
        }
    }
}

