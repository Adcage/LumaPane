use std::panic::{catch_unwind, AssertUnwindSafe};

use lumapane_core::{HwndId, RectI32};
use lumapane_win32::hwnd_from_id;
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, RECT, S_FALSE, S_OK};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationElement, TreeScope_Children,
    UIA_CustomControlTypeId, UIA_DataGridControlTypeId, UIA_DocumentControlTypeId,
    UIA_EditControlTypeId, UIA_GroupControlTypeId, UIA_ImageControlTypeId, UIA_ListControlTypeId,
    UIA_MenuBarControlTypeId, UIA_PaneControlTypeId, UIA_ScrollBarControlTypeId,
    UIA_TabControlTypeId, UIA_TableControlTypeId, UIA_TitleBarControlTypeId, UIA_TreeControlTypeId,
    UIA_WindowControlTypeId, UIA_CONTROLTYPE_ID,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowRect, IsWindowVisible,
};



use super::types::{CROP_UIA_MAX_ELEMENTS, MAX_ENUM_CHILD_WINDOWS};

pub(super) struct ComStaGuard {
    pub(super) should_uninit: bool,
}

impl ComStaGuard {
    pub(super) fn acquire() -> Self {
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        Self {
            should_uninit: hr == S_OK || hr == S_FALSE,
        }
    }
}

impl Drop for ComStaGuard {
    fn drop(&mut self) {
        if self.should_uninit {
            unsafe {
                CoUninitialize();
            }
        }
    }
}

pub(super) struct ChildEnumContext {
    pub(super) visible_bounds: RectI32,
    pub(super) rects: Vec<RectI32>,
}

pub(super) unsafe extern "system" fn enum_child_windows_proc(child: HWND, lparam: LPARAM) -> BOOL {
    if lparam.0 == 0 {
        return BOOL(0);
    }

    match catch_unwind(AssertUnwindSafe(|| {
        let ctx = unsafe { &mut *(lparam.0 as *mut ChildEnumContext) };
        if ctx.rects.len() >= MAX_ENUM_CHILD_WINDOWS {
            return BOOL(0);
        }

        if unsafe { IsWindowVisible(child).as_bool() } {
            let mut rc = RECT::default();
            if unsafe { GetWindowRect(child, &mut rc) }.is_ok() {
                let candidate = RectI32::new(rc.left, rc.top, rc.right, rc.bottom);
                if let Some(clamped) = candidate.intersect(&ctx.visible_bounds) {
                    ctx.rects.push(clamped);
                }
            }
        }

        BOOL(1)
    })) {
        Ok(cont) => cont,
        Err(_) => BOOL(0),
    }
}

pub(super) fn is_nonclient_chrome_uia_type(ctrl_type: UIA_CONTROLTYPE_ID) -> bool {
    ctrl_type == UIA_TitleBarControlTypeId
        || ctrl_type == UIA_MenuBarControlTypeId
        || ctrl_type == UIA_ScrollBarControlTypeId
}

pub(super) fn is_semantic_visual_block_uia_type(ctrl_type: UIA_CONTROLTYPE_ID) -> bool {
    ctrl_type == UIA_PaneControlTypeId
        || ctrl_type == UIA_GroupControlTypeId
        || ctrl_type == UIA_DocumentControlTypeId
        || ctrl_type == UIA_ImageControlTypeId
        || ctrl_type == UIA_CustomControlTypeId
        || ctrl_type == UIA_EditControlTypeId
        || ctrl_type == UIA_ListControlTypeId
        || ctrl_type == UIA_TabControlTypeId
        || ctrl_type == UIA_TreeControlTypeId
        || ctrl_type == UIA_DataGridControlTypeId
        || ctrl_type == UIA_TableControlTypeId
        || ctrl_type == UIA_WindowControlTypeId
}

pub(super) fn collect_uia_shallow_blocks(
    target_hwnd: HwndId,
    visible_bounds: RectI32,
    out: &mut Vec<RectI32>,
) {
    let _com_guard = ComStaGuard::acquire();

    let Ok(automation) = (unsafe {
        CoCreateInstance::<_, IUIAutomation>(&CUIAutomation, None, CLSCTX_INPROC_SERVER)
    }) else {
        return;
    };

    let Ok(root) = (unsafe { automation.ElementFromHandle(hwnd_from_id(target_hwnd)) }) else {
        return;
    };

    let Ok(true_cond) = (unsafe { automation.CreateTrueCondition() }) else {
        return;
    };

    let mut visited = 0usize;
    let mut depth_one_elements: Vec<IUIAutomationElement> = Vec::new();

    if let Ok(children_1) = unsafe { root.FindAll(TreeScope_Children, &true_cond) } {
        let len_1 = match unsafe { children_1.Length() } {
            Ok(n) => n.max(0),
            Err(_) => 0,
        };
        for i in 0..len_1 {
            if visited >= CROP_UIA_MAX_ELEMENTS {
                break;
            }
            let Ok(el_1) = (unsafe { children_1.GetElement(i) }) else {
                continue;
            };
            visited += 1;
            let ctrl_type = match unsafe { el_1.CurrentControlType() } {
                Ok(ct) => ct,
                Err(_) => continue,
            };
            if is_nonclient_chrome_uia_type(ctrl_type) {
                continue;
            }
            if is_semantic_visual_block_uia_type(ctrl_type) {
                if let Ok(rc) = unsafe { el_1.CurrentBoundingRectangle() } {
                    let rect = RectI32::new(rc.left, rc.top, rc.right, rc.bottom);
                    if let Some(clamped) = rect.intersect(&visible_bounds) {
                        out.push(clamped);
                    }
                }
            }
            depth_one_elements.push(el_1);
        }
    }

    for el_1 in &depth_one_elements {
        if visited >= CROP_UIA_MAX_ELEMENTS {
            break;
        }
        let Ok(children_2) = (unsafe { el_1.FindAll(TreeScope_Children, &true_cond) }) else {
            continue;
        };
        let len_2 = match unsafe { children_2.Length() } {
            Ok(n) => n.max(0),
            Err(_) => 0,
        };
        for j in 0..len_2 {
            if visited >= CROP_UIA_MAX_ELEMENTS {
                break;
            }
            let Ok(el_2) = (unsafe { children_2.GetElement(j) }) else {
                continue;
            };
            visited += 1;
            let ctrl_type = match unsafe { el_2.CurrentControlType() } {
                Ok(ct) => ct,
                Err(_) => continue,
            };
            if is_nonclient_chrome_uia_type(ctrl_type)
                || !is_semantic_visual_block_uia_type(ctrl_type)
            {
                continue;
            }
            if let Ok(rc) = unsafe { el_2.CurrentBoundingRectangle() } {
                let rect = RectI32::new(rc.left, rc.top, rc.right, rc.bottom);
                if let Some(clamped) = rect.intersect(&visible_bounds) {
                    out.push(clamped);
                }
            }
        }
    }
}

