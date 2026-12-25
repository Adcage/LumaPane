
use lumapane_core::{
    parse_and_normalize_hotkey_for_action, AppConfig, HotkeyAction, HotkeyModifiers, HwndId, WheelAdjustTarget, WheelPrecision, WheelTriggerMode,
};
use tracing::{debug, warn};
use windows::Win32::Foundation::{
    HWND,
    LPARAM, POINT,
};
use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
use windows::Win32::UI::Input::{
    GetRawInputData, RegisterRawInputDevices, HRAWINPUT, RAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER,
    RIDEV_INPUTSINK, RIDEV_REMOVE, RID_INPUT, RIM_TYPEKEYBOARD,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetAncestor,
    GetForegroundWindow, KillTimer, SetTimer, WindowFromPoint, GA_ROOT, RI_KEY_BREAK,
};

use crate::dpi::{hwnd_from_id, id_from_hwnd};
use crate::window::{
    is_eligible_target_window_with_pid_policy,
    is_valid_window, is_window_fullscreen,
};

use super::pump::query_cursor_pos;
use super::runtime::KernelRuntime;
use super::{
    find_click_through_window_at_point, parsed_hotkey_to_hold_spec, WheelHoldKeySpec,
    HID_USAGE_GENERIC_KEYBOARD, HID_USAGE_PAGE_GENERIC, MODIFIER_WHEEL_HOLD_ARM_MS, MODULE_NAME,
    TIMER_ID_MODIFIER_WHEEL_ARM,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ModifierWheelBinding {
    pub(super) modifiers: HotkeyModifiers,
    pub(super) target: WheelAdjustTarget,
    pub(super) precision: WheelPrecision,
    pub(super) hold_keys: WheelHoldKeySpec,
}

pub(super) fn compile_modifier_wheel_bindings(cfg: &AppConfig) -> Vec<ModifierWheelBinding> {
    let mut bindings = Vec::new();
    for action in HotkeyAction::ALL {
        let Some((target, precision)) = action.wheel_adjust_spec() else {
            continue;
        };
        let raw = action.get_from_config(&cfg.hotkeys);
        let Ok(Some(parsed)) = parse_and_normalize_hotkey_for_action(action, raw) else {
            continue;
        };
        if !parsed.is_modifier_only() {
            continue;
        }
        bindings.push(ModifierWheelBinding {
            modifiers: parsed.modifiers,
            target,
            precision,
            hold_keys: parsed_hotkey_to_hold_spec(&parsed),
        });
    }
    bindings
}

pub(super) fn is_modifier_vkey(vkey: u16) -> bool {
    matches!(
        vkey,
        0x10 | 0xA0 | 0xA1 | 0x11 | 0xA2 | 0xA3 | 0x12 | 0xA4 | 0xA5 | 0x5B | 0x5C
    )
}

pub(super) fn query_async_modifiers() -> HotkeyModifiers {
    let down = |vk: i32| (unsafe { GetAsyncKeyState(vk) } as u16 & 0x8000) != 0;
    HotkeyModifiers {
        ctrl: down(0x11),
        alt: down(0x12),
        shift: down(0x10),
        win: down(0x5B) || down(0x5C),
    }
}

pub(super) fn decode_raw_keyboard_event(lparam: LPARAM) -> Option<(u16, bool)> {
    let mut raw = RAWINPUT::default();
    let mut size = std::mem::size_of::<RAWINPUT>() as u32;
    let header_size = std::mem::size_of::<RAWINPUTHEADER>() as u32;
    let copied = unsafe {
        GetRawInputData(
            HRAWINPUT(lparam.0 as *mut std::ffi::c_void),
            RID_INPUT,
            Some((&mut raw as *mut RAWINPUT).cast::<std::ffi::c_void>()),
            &mut size,
            header_size,
        )
    };
    if copied == u32::MAX || raw.header.dwType != RIM_TYPEKEYBOARD.0 {
        return None;
    }
    let kb = unsafe { raw.data.keyboard };
    if kb.VKey == 0xFF {
        return None;
    }
    let is_up = (kb.Flags & (RI_KEY_BREAK as u16)) != 0;
    Some((kb.VKey, is_up))
}


impl KernelRuntime {
    pub(super) fn trigger_wheel_adjust_session(
        &mut self,
        target: WheelAdjustTarget,
        precision: WheelPrecision,
        hold_keys: WheelHoldKeySpec,
    ) {
        if !self.config.wheel_adjust.enabled || !self.config.wheel_adjust.item_for(target).enabled {
            return;
        }
        let cursor = query_cursor_pos().unwrap_or((i32::MIN, i32::MIN));
        let target_hwnd = self.resolve_wheel_adjust_target_hwnd(cursor);
        if let Err(err) = self.overlay.handle_wheel_adjust_trigger(
            target_hwnd,
            target,
            precision,
            hold_keys,
            cursor,
            &self.config,
            &mut self.registry,
        ) {
            warn!(
                module = MODULE_NAME,
                action = "trigger_wheel_adjust",
                ?target,
                ?precision,
                error = %err,
                "Failed to trigger wheel-adjust overlay session"
            );
        }
        self.sync_timers();
    }

    pub(super) fn cancel_modifier_wheel_arm(&mut self) {
        if self.modifier_wheel_arm_timer_active {
            let _ = unsafe { KillTimer(hwnd_from_id(self.wake_hwnd), TIMER_ID_MODIFIER_WHEEL_ARM) };
            self.modifier_wheel_arm_timer_active = false;
        }
        self.pending_modifier_wheel_arm = None;
    }

    pub(super) fn sync_modifier_wheel_raw_input(&mut self) {
        let should_register = !self.shutting_down
            && !self.modifier_wheel_suspended
            && self.config.wheel_adjust.enabled
            && !self.modifier_wheel_bindings.is_empty();

        if should_register && !self.modifier_wheel_raw_registered {
            let rid = [RAWINPUTDEVICE {
                usUsagePage: HID_USAGE_PAGE_GENERIC,
                usUsage: HID_USAGE_GENERIC_KEYBOARD,
                dwFlags: RIDEV_INPUTSINK,
                hwndTarget: hwnd_from_id(self.wake_hwnd),
            }];
            match unsafe {
                RegisterRawInputDevices(&rid, std::mem::size_of::<RAWINPUTDEVICE>() as u32)
            } {
                Ok(()) => {
                    self.modifier_wheel_raw_registered = true;
                    debug!(
                        module = MODULE_NAME,
                        action = "register_modifier_wheel_raw_input",
                        bindings = self.modifier_wheel_bindings.len(),
                        "Registered zero-hook Raw Input listener for modifier-only wheel shortcuts"
                    );
                }
                Err(err) => {
                    warn!(
                        module = MODULE_NAME,
                        action = "register_modifier_wheel_raw_input_failed",
                        error = %err,
                        "Failed to register Raw Input listener for modifier-only wheel shortcuts"
                    );
                }
            }
        } else if !should_register && self.modifier_wheel_raw_registered {
            self.unregister_modifier_wheel_raw_input();
        }
    }

    pub(super) fn unregister_modifier_wheel_raw_input(&mut self) {
        if !self.modifier_wheel_raw_registered {
            return;
        }
        let rid = [RAWINPUTDEVICE {
            usUsagePage: HID_USAGE_PAGE_GENERIC,
            usUsage: HID_USAGE_GENERIC_KEYBOARD,
            dwFlags: RIDEV_REMOVE,
            hwndTarget: HWND::default(),
        }];
        let _ =
            unsafe { RegisterRawInputDevices(&rid, std::mem::size_of::<RAWINPUTDEVICE>() as u32) };
        self.modifier_wheel_raw_registered = false;
    }

    pub(super) fn find_modifier_wheel_binding(&self, mods: HotkeyModifiers) -> Option<ModifierWheelBinding> {
        self.modifier_wheel_bindings
            .iter()
            .find(|b| b.modifiers == mods && self.config.wheel_adjust.item_for(b.target).enabled)
            .cloned()
    }

    pub(super) fn handle_raw_key(&mut self, vkey: u16, is_up: bool) {
        if self.modifier_wheel_suspended
            || !self.config.wheel_adjust.enabled
            || self.modifier_wheel_bindings.is_empty()
        {
            return;
        }

        if !is_modifier_vkey(vkey) {
            if !is_up {
                self.modifier_wheel_other_key_down = true;
                self.modifier_wheel_toggle_candidate = None;
                self.cancel_modifier_wheel_arm();
            }
            return;
        }

        let mods = query_async_modifiers();
        if mods.is_empty() {
            let toggle_candidate = if self.config.wheel_adjust.trigger_mode
                == WheelTriggerMode::Toggle
                && !self.modifier_wheel_other_key_down
            {
                self.modifier_wheel_toggle_candidate.take()
            } else {
                self.modifier_wheel_toggle_candidate = None;
                None
            };
            self.modifier_wheel_other_key_down = false;
            self.last_triggered_modifier_chord = None;
            self.cancel_modifier_wheel_arm();

            if let Some(binding) = toggle_candidate {
                self.trigger_wheel_adjust_session(
                    binding.target,
                    binding.precision,
                    binding.hold_keys,
                );
            }
            return;
        }

        if self.modifier_wheel_other_key_down {
            self.cancel_modifier_wheel_arm();
            self.modifier_wheel_toggle_candidate = None;
            return;
        }

        match self.config.wheel_adjust.trigger_mode {
            WheelTriggerMode::Hold => {
                if let Some(binding) = self.find_modifier_wheel_binding(mods) {
                    if self.last_triggered_modifier_chord != Some(mods) {
                        let already_armed_same = self
                            .pending_modifier_wheel_arm
                            .as_ref()
                            .is_some_and(|pending| pending.modifiers == mods);
                        if !already_armed_same {
                            self.pending_modifier_wheel_arm = Some(binding);
                            let raw_wake = hwnd_from_id(self.wake_hwnd);
                            let timer = unsafe {
                                SetTimer(
                                    raw_wake,
                                    TIMER_ID_MODIFIER_WHEEL_ARM,
                                    MODIFIER_WHEEL_HOLD_ARM_MS,
                                    None,
                                )
                            };
                            self.modifier_wheel_arm_timer_active = timer != 0;
                        }
                    }
                } else {
                    self.cancel_modifier_wheel_arm();
                }
            }
            WheelTriggerMode::Toggle => {
                self.cancel_modifier_wheel_arm();
                if let Some(binding) = self.find_modifier_wheel_binding(mods) {
                    self.modifier_wheel_toggle_candidate = Some(binding);
                } else {
                    self.modifier_wheel_toggle_candidate = None;
                }
            }
        }
    }

    pub(super) fn handle_modifier_wheel_arm_timer(&mut self) {
        let Some(binding) = self.pending_modifier_wheel_arm.take() else {
            self.cancel_modifier_wheel_arm();
            return;
        };
        if self.modifier_wheel_arm_timer_active {
            let _ = unsafe { KillTimer(hwnd_from_id(self.wake_hwnd), TIMER_ID_MODIFIER_WHEEL_ARM) };
            self.modifier_wheel_arm_timer_active = false;
        }

        if self.modifier_wheel_suspended
            || self.modifier_wheel_other_key_down
            || !self.config.wheel_adjust.enabled
            || self.config.wheel_adjust.trigger_mode != WheelTriggerMode::Hold
        {
            return;
        }

        if query_async_modifiers() != binding.modifiers {
            return;
        }

        self.last_triggered_modifier_chord = Some(binding.modifiers);
        self.trigger_wheel_adjust_session(binding.target, binding.precision, binding.hold_keys);
    }

    pub(super) fn resolve_wheel_adjust_target_hwnd(&self, cursor: (i32, i32)) -> Option<HwndId> {
        if let Some(ghost) = find_click_through_window_at_point(&self.registry, cursor) {
            return Some(ghost);
        }
        if cursor.0 != i32::MIN && cursor.1 != i32::MIN {
            let hit = unsafe {
                WindowFromPoint(POINT {
                    x: cursor.0,
                    y: cursor.1,
                })
            };
            if !hit.0.is_null() {
                let root = unsafe { GetAncestor(hit, GA_ROOT) };
                let candidate = if root.0.is_null() { hit } else { root };
                let hwnd = id_from_hwnd(candidate);
                if self.is_eligible_wheel_target(hwnd) {
                    return Some(hwnd);
                }
            }
        }
        let raw_fg = unsafe { GetForegroundWindow() };
        if !raw_fg.0.is_null() {
            let fg = id_from_hwnd(raw_fg);
            if self.is_eligible_wheel_target(fg) {
                return Some(fg);
            }
        }
        None
    }

    pub(super) fn is_eligible_wheel_target(&self, hwnd: HwndId) -> bool {
        if hwnd.raw() == 0 || hwnd == self.wake_hwnd || !is_valid_window(hwnd) {
            return false;
        }
        if !is_eligible_target_window_with_pid_policy(hwnd, self.excluded_pid) {
            return false;
        }
        let already_managed = self.registry.entry(hwnd).is_some();
        if !already_managed && !self.is_window_allowed_by_rules(hwnd) {
            return false;
        }
        let fullscreen_paused =
            self.config.general.pause_in_fullscreen && is_window_fullscreen(hwnd);
        !fullscreen_paused || already_managed
    }

}
