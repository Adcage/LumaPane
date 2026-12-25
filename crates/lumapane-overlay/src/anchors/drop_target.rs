use std::ffi::c_void;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use lumapane_core::HwndId;
use std::ops::Deref;
use std::ptr::NonNull;
use tracing::warn;
use windows::core::{
    ComObject, ComObjectInner, ComObjectInterface, IInspectable, IInspectable_Vtbl, IUnknown,
    IUnknownImpl, Interface, InterfaceRef, GUID, HRESULT,
};
use windows::Win32::Foundation::{HWND, POINTL, RPC_E_CHANGED_MODE};
use windows::Win32::System::Com::IDataObject;
use windows::Win32::System::Ole::{
    IDropTarget, IDropTarget_Impl, IDropTarget_Vtbl, OleInitialize, OleUninitialize, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK,
    DROPEFFECT_NONE,
};
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::WindowsAndMessaging::{
    KillTimer, SetTimer,
};



use super::layout::activate_target_window;
use super::types::{ANCHOR_DRAG_WAKE_DELAY_MS, MODULE_NAME, TIMER_ID_DRAG_HOVER_WAKE};

/// RAII guard balancing `OleInitialize(None)` (`S_OK` / `S_FALSE`) with `OleUninitialize()`.
pub(super) struct OleStaGuard {
    pub(super) should_uninit: bool,
}

impl OleStaGuard {
    pub(super) fn init() -> Self {
        match unsafe { OleInitialize(None) } {
            Ok(()) => Self {
                should_uninit: true,
            },
            Err(err) if err.code() == RPC_E_CHANGED_MODE => {
                warn!(
                    module = MODULE_NAME,
                    action = "ole_init_mta_thread",
                    "Current thread is initialized as MTA (RPC_E_CHANGED_MODE); OLE drag-drop registration will gracefully degrade"
                );
                Self {
                    should_uninit: false,
                }
            }
            Err(err) => {
                warn!(
                    module = MODULE_NAME,
                    action = "ole_init_failed",
                    hresult = err.code().0,
                    "OleInitialize returned an error; continuing without OLE drag-drop wakeup"
                );
                Self {
                    should_uninit: false,
                }
            }
        }
    }
}

impl Drop for OleStaGuard {
    fn drop(&mut self) {
        if self.should_uninit {
            unsafe {
                OleUninitialize();
            }
        }
    }
}

#[derive(Default)]
pub(super) struct AnchorDropHoverState {
    pub(super) hover_active: bool,
    pub(super) hover_started_instant: Option<Instant>,
    pub(super) hover_started_ms: Option<u64>,
    pub(super) woken_during_hover: bool,
    pub(super) pending_drop_wake: bool,
    pub(super) is_pip_minimized: bool,
}

pub(super) struct AnchorDropTarget {
    pub(super) anchor_hwnd: HWND,
    pub(super) target_hwnd: HwndId,
    pub(super) hover_state: Arc<Mutex<AnchorDropHoverState>>,
}

#[repr(C)]
#[allow(non_camel_case_types)]
pub(super) struct AnchorDropTarget_Impl {
    pub(super) identity: &'static IInspectable_Vtbl,
    pub(super) vtables: (&'static IDropTarget_Vtbl,),
    pub(super) this: AnchorDropTarget,
    pub(super) count: windows::core::imp::WeakRefCount,
}

impl AnchorDropTarget_Impl {
    pub(super) const VTABLES: (IDropTarget_Vtbl,) = (IDropTarget_Vtbl::new::<Self, -1>(),);
    pub(super) const IDENTITY: IInspectable_Vtbl = IInspectable_Vtbl::new::<Self, IDropTarget, 0>();
}

impl Deref for AnchorDropTarget_Impl {
    type Target = AnchorDropTarget;

    #[inline(always)]
    fn deref(&self) -> &Self::Target {
        &self.this
    }
}

impl ComObjectInner for AnchorDropTarget {
    type Outer = AnchorDropTarget_Impl;

    fn into_object(self) -> ComObject<Self> {
        let boxed = Box::new(AnchorDropTarget_Impl {
            identity: &AnchorDropTarget_Impl::IDENTITY,
            vtables: (&AnchorDropTarget_Impl::VTABLES.0,),
            this: self,
            count: windows::core::imp::WeakRefCount::new(),
        });
        unsafe {
            let ptr = Box::into_raw(boxed);
            ComObject::from_raw(NonNull::new_unchecked(ptr))
        }
    }
}

impl IUnknownImpl for AnchorDropTarget_Impl {
    type Impl = AnchorDropTarget;

    #[inline(always)]
    fn get_impl(&self) -> &Self::Impl {
        &self.this
    }

    #[inline(always)]
    fn get_impl_mut(&mut self) -> &mut Self::Impl {
        &mut self.this
    }

    #[inline(always)]
    fn is_reference_count_one(&self) -> bool {
        self.count.is_one()
    }

    #[inline(always)]
    fn into_inner(self) -> Self::Impl {
        self.this
    }

    unsafe fn QueryInterface(&self, iid: *const GUID, interface: *mut *mut c_void) -> HRESULT {
        if iid.is_null() || interface.is_null() {
            return windows::core::imp::E_POINTER;
        }

        let iid_ref = &*iid;
        let interface_ptr: *mut c_void = if iid_ref == &<IUnknown as Interface>::IID
            || iid_ref == &<IInspectable as Interface>::IID
            || iid_ref == &<windows::core::imp::IAgileObject as Interface>::IID
        {
            (&raw const self.identity).cast_mut().cast::<c_void>()
        } else if IDropTarget_Vtbl::matches(iid_ref) {
            (&raw const self.vtables.0).cast_mut().cast::<c_void>()
        } else {
            std::ptr::null_mut()
        };

        if !interface_ptr.is_null() {
            *interface = interface_ptr;
            self.count.add_ref();
            return HRESULT(0);
        }

        let weak_ptr = self.count.query(
            iid_ref,
            (&raw const self.identity).cast_mut().cast::<c_void>(),
        );
        *interface = weak_ptr;
        if weak_ptr.is_null() {
            windows::core::imp::E_NOINTERFACE
        } else {
            HRESULT(0)
        }
    }

    #[inline(always)]
    fn AddRef(&self) -> u32 {
        self.count.add_ref()
    }

    #[inline(always)]
    unsafe fn Release(self_: *mut Self) -> u32 {
        let remaining = (*self_).count.release();
        if remaining == 0 {
            let _ = Box::from_raw(self_);
        }
        remaining
    }

    unsafe fn GetTrustLevel(&self, value: *mut i32) -> HRESULT {
        if value.is_null() {
            return windows::core::imp::E_POINTER;
        }
        *value = 0;
        HRESULT(0)
    }

    unsafe fn from_inner_ref(inner: &Self::Impl) -> &Self {
        &*((inner as *const Self::Impl)
            .cast::<*const c_void>()
            .sub(2)
            .cast::<Self>())
    }

    fn to_object(&self) -> ComObject<Self::Impl> {
        self.count.add_ref();
        unsafe { ComObject::from_raw(NonNull::new_unchecked((self as *const Self).cast_mut())) }
    }

    const INNER_OFFSET_IN_POINTERS: usize = 2;
}

impl ComObjectInterface<IUnknown> for AnchorDropTarget_Impl {
    #[inline(always)]
    fn as_interface_ref(&self) -> InterfaceRef<'_, IUnknown> {
        unsafe { std::mem::transmute(&self.identity) }
    }
}

impl ComObjectInterface<IInspectable> for AnchorDropTarget_Impl {
    #[inline(always)]
    fn as_interface_ref(&self) -> InterfaceRef<'_, IInspectable> {
        unsafe { std::mem::transmute(&self.identity) }
    }
}

impl ComObjectInterface<IDropTarget> for AnchorDropTarget_Impl {
    #[inline(always)]
    fn as_interface_ref(&self) -> InterfaceRef<'_, IDropTarget> {
        unsafe { std::mem::transmute(&self.vtables.0) }
    }
}

impl From<AnchorDropTarget> for IDropTarget {
    #[inline(always)]
    fn from(this: AnchorDropTarget) -> Self {
        ComObject::new(this).into_interface()
    }
}

impl IDropTarget_Impl for AnchorDropTarget_Impl {
    fn DragEnter(
        &self,
        _pdataobj: Option<&IDataObject>,
        _grfkeystate: MODIFIERKEYS_FLAGS,
        _pt: &POINTL,
        pdweffect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        if !pdweffect.is_null() {
            unsafe {
                *pdweffect = DROPEFFECT_COPY | DROPEFFECT_LINK;
            }
        }

        if let Ok(mut state) = self.hover_state.lock() {
            state.hover_active = true;
            state.hover_started_instant = Some(Instant::now());
            state.hover_started_ms = None;
            state.woken_during_hover = false;
            state.pending_drop_wake = false;
        }

        unsafe {
            let _ = SetTimer(
                self.anchor_hwnd,
                TIMER_ID_DRAG_HOVER_WAKE,
                ANCHOR_DRAG_WAKE_DELAY_MS as u32,
                None,
            );
        }

        Ok(())
    }

    fn DragOver(
        &self,
        _grfkeystate: MODIFIERKEYS_FLAGS,
        _pt: &POINTL,
        pdweffect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        if !pdweffect.is_null() {
            unsafe {
                *pdweffect = DROPEFFECT_COPY | DROPEFFECT_LINK;
            }
        }
        Ok(())
    }

    fn DragLeave(&self) -> windows::core::Result<()> {
        if let Ok(mut state) = self.hover_state.lock() {
            state.hover_active = false;
            state.hover_started_instant = None;
            state.hover_started_ms = None;
        }

        unsafe {
            let _ = KillTimer(self.anchor_hwnd, TIMER_ID_DRAG_HOVER_WAKE);
        }

        Ok(())
    }

    fn Drop(
        &self,
        _pdataobj: Option<&IDataObject>,
        _grfkeystate: MODIFIERKEYS_FLAGS,
        _pt: &POINTL,
        pdweffect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        if !pdweffect.is_null() {
            unsafe {
                *pdweffect = DROPEFFECT_NONE;
            }
        }

        unsafe {
            let _ = KillTimer(self.anchor_hwnd, TIMER_ID_DRAG_HOVER_WAKE);
        }

        let mut wake_immediately = false;
        if let Ok(mut state) = self.hover_state.lock() {
            state.hover_active = false;
            state.hover_started_instant = None;
            state.hover_started_ms = None;
            if !state.woken_during_hover {
                state.woken_during_hover = true;
                state.pending_drop_wake = true;
                wake_immediately = !state.is_pip_minimized;
            }
        }

        if wake_immediately {
            let _ = activate_target_window(self.target_hwnd);
        }

        Ok(())
    }
}

