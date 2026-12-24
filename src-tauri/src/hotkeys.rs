//! Main-thread `global-hotkey` bridge for all 39 configurable hotkey actions (global toggles,
//! opacity steps, filters/spotlight actions, desktop batch macros, and Raw Input modifier-only wheel triggers).
//!
//! Win32 `RegisterHotKey` associates registered shortcuts with the calling thread's message queue.
//! [`GlobalHotKeyManager`] is therefore owned exclusively on the main Tauri Win32 event-loop thread
//! via `thread_local!`, while worker threads request rebinds via `AppHandle::run_on_main_thread`.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, RwLock};
use std::thread::{self, ThreadId};
use std::time::Duration;

use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use lumapane_core::{
    analyze_hotkeys_config, parse_and_normalize_hotkey, parse_and_normalize_hotkey_for_action,
    parse_and_normalize_hotkey_with_options, BatchMacroAction, ForegroundAction, HotkeyAction,
    HotkeyBindState, HotkeyProbeResult, HotkeysConfig, KernelCommand, ParsedHotkey,
    WheelAdjustTarget, WheelPrecision,
};
use lumapane_win32::KernelHandle;
use tauri::AppHandle;
use tracing::{debug, error, info, warn};

const MODULE_NAME: &str = "tauri::hotkeys";
const MAIN_THREAD_DISPATCH_TIMEOUT: Duration = Duration::from_secs(3);
const LISTENER_POLL_TIMEOUT: Duration = Duration::from_millis(250);

struct MainThreadHotkeyRuntime {
    manager: GlobalHotKeyManager,
    registered: Vec<HotKey>,
}

thread_local! {
    static MAIN_HOTKEY_RUNTIME: RefCell<Option<MainThreadHotkeyRuntime>> = const { RefCell::new(None) };
}

/// Abstraction over OS-level global hotkey registration so conflict transitions are deterministically testable.
pub trait HotkeyRegistrar {
    /// Registers a single shortcut with the operating system.
    fn register(&mut self, hotkey: HotKey) -> Result<(), String>;

    /// Unregisters all supplied shortcuts from the operating system.
    fn unregister_all(&mut self, hotkeys: &[HotKey]);
}

impl HotkeyRegistrar for GlobalHotKeyManager {
    fn register(&mut self, hotkey: HotKey) -> Result<(), String> {
        GlobalHotKeyManager::register(self, hotkey).map_err(|err| err.to_string())
    }

    fn unregister_all(&mut self, hotkeys: &[HotKey]) {
        for &hotkey in hotkeys {
            if let Err(err) = GlobalHotKeyManager::unregister(self, hotkey) {
                debug!(
                    module = MODULE_NAME,
                    action = "unregister_hotkey_ignored",
                    hotkey_id = hotkey.id(),
                    error = %err,
                    "Ignored non-fatal error while unregistering previous hotkey"
                );
            }
        }
    }
}

/// Converts a canonical [`ParsedHotkey`] from `lumapane-core` into a `global_hotkey` [`HotKey`].
pub fn to_global_hotkey_shortcut(parsed: &ParsedHotkey) -> Result<HotKey, String> {
    let code = map_primary_key_code(&parsed.key)?;

    let mut mods = Modifiers::empty();
    if parsed.modifiers.ctrl {
        mods |= Modifiers::CONTROL;
    }
    if parsed.modifiers.alt {
        mods |= Modifiers::ALT;
    }
    if parsed.modifiers.shift {
        mods |= Modifiers::SHIFT;
    }
    if parsed.modifiers.win {
        mods |= Modifiers::SUPER;
    }

    let mods_opt = if mods.is_empty() { None } else { Some(mods) };
    Ok(HotKey::new(mods_opt, code))
}

fn map_primary_key_code(key: &str) -> Result<Code, String> {
    let code = match key {
        "A" | "KeyA" => Code::KeyA,
        "B" | "KeyB" => Code::KeyB,
        "C" | "KeyC" => Code::KeyC,
        "D" | "KeyD" => Code::KeyD,
        "E" | "KeyE" => Code::KeyE,
        "F" | "KeyF" => Code::KeyF,
        "G" | "KeyG" => Code::KeyG,
        "H" | "KeyH" => Code::KeyH,
        "I" | "KeyI" => Code::KeyI,
        "J" | "KeyJ" => Code::KeyJ,
        "K" | "KeyK" => Code::KeyK,
        "L" | "KeyL" => Code::KeyL,
        "M" | "KeyM" => Code::KeyM,
        "N" | "KeyN" => Code::KeyN,
        "O" | "KeyO" => Code::KeyO,
        "P" | "KeyP" => Code::KeyP,
        "Q" | "KeyQ" => Code::KeyQ,
        "R" | "KeyR" => Code::KeyR,
        "S" | "KeyS" => Code::KeyS,
        "T" | "KeyT" => Code::KeyT,
        "U" | "KeyU" => Code::KeyU,
        "V" | "KeyV" => Code::KeyV,
        "W" | "KeyW" => Code::KeyW,
        "X" | "KeyX" => Code::KeyX,
        "Y" | "KeyY" => Code::KeyY,
        "Z" | "KeyZ" => Code::KeyZ,
        "0" | "Digit0" => Code::Digit0,
        "1" | "Digit1" => Code::Digit1,
        "2" | "Digit2" => Code::Digit2,
        "3" | "Digit3" => Code::Digit3,
        "4" | "Digit4" => Code::Digit4,
        "5" | "Digit5" => Code::Digit5,
        "6" | "Digit6" => Code::Digit6,
        "7" | "Digit7" => Code::Digit7,
        "8" | "Digit8" => Code::Digit8,
        "9" | "Digit9" => Code::Digit9,
        "F1" => Code::F1,
        "F2" => Code::F2,
        "F3" => Code::F3,
        "F4" => Code::F4,
        "F5" => Code::F5,
        "F6" => Code::F6,
        "F7" => Code::F7,
        "F8" => Code::F8,
        "F9" => Code::F9,
        "F10" => Code::F10,
        "F11" => Code::F11,
        "F12" => Code::F12,
        "F13" => Code::F13,
        "F14" => Code::F14,
        "F15" => Code::F15,
        "F16" => Code::F16,
        "F17" => Code::F17,
        "F18" => Code::F18,
        "F19" => Code::F19,
        "F20" => Code::F20,
        "F21" => Code::F21,
        "F22" => Code::F22,
        "F23" => Code::F23,
        "F24" => Code::F24,
        "Space" => Code::Space,
        "Tab" => Code::Tab,
        "Enter" => Code::Enter,
        "Escape" => Code::Escape,
        "Backspace" => Code::Backspace,
        "Insert" => Code::Insert,
        "Delete" => Code::Delete,
        "Home" => Code::Home,
        "End" => Code::End,
        "PageUp" => Code::PageUp,
        "PageDown" => Code::PageDown,
        "Up" | "ArrowUp" => Code::ArrowUp,
        "Down" | "ArrowDown" => Code::ArrowDown,
        "Left" | "ArrowLeft" => Code::ArrowLeft,
        "Right" | "ArrowRight" => Code::ArrowRight,
        "Minus" | "-" => Code::Minus,
        "Equal" | "=" => Code::Equal,
        "Plus" | "+" | "NumpadAdd" => Code::NumpadAdd,
        "BracketLeft" | "[" => Code::BracketLeft,
        "BracketRight" | "]" => Code::BracketRight,
        "Backslash" | "\\" => Code::Backslash,
        "Semicolon" | ";" => Code::Semicolon,
        "Quote" | "'" => Code::Quote,
        "Backquote" | "`" => Code::Backquote,
        "Comma" | "," => Code::Comma,
        "Period" | "." => Code::Period,
        "Slash" | "/" => Code::Slash,
        other => {
            return Err(format!("不支持的系统快捷键按键编码：{other}"));
        }
    };

    Ok(code)
}

/// Maps a [`HotkeyAction`] to its corresponding [`KernelCommand`].
#[must_use]
pub const fn map_hotkey_action_to_kernel_command(action: HotkeyAction) -> KernelCommand {
    match action {
        HotkeyAction::ToggleTopmost => {
            KernelCommand::ActOnForeground(ForegroundAction::ToggleTopmost)
        }
        HotkeyAction::ToggleOpacity => {
            KernelCommand::ActOnForeground(ForegroundAction::ToggleOpacityPreset)
        }
        HotkeyAction::OpacityCoarseUp => {
            KernelCommand::ActOnForeground(ForegroundAction::OpacityCoarseUp)
        }
        HotkeyAction::OpacityCoarseDown => {
            KernelCommand::ActOnForeground(ForegroundAction::OpacityCoarseDown)
        }
        HotkeyAction::OpacityFineUp => {
            KernelCommand::ActOnForeground(ForegroundAction::OpacityFineUp)
        }
        HotkeyAction::OpacityFineDown => {
            KernelCommand::ActOnForeground(ForegroundAction::OpacityFineDown)
        }
        HotkeyAction::OpacityReset => {
            KernelCommand::ActOnForeground(ForegroundAction::OpacityReset)
        }
        HotkeyAction::ToggleClickThrough => {
            KernelCommand::ActOnForeground(ForegroundAction::ToggleClickThrough)
        }
        HotkeyAction::TogglePip => KernelCommand::ActOnForeground(ForegroundAction::TogglePip),
        HotkeyAction::TogglePipInteract => {
            KernelCommand::ActOnForeground(ForegroundAction::TogglePipInteract)
        }
        HotkeyAction::StartPipCrop => {
            KernelCommand::ActOnForeground(ForegroundAction::StartPipCrop)
        }
        HotkeyAction::ToggleDark => KernelCommand::ActOnForeground(ForegroundAction::ToggleDark),
        HotkeyAction::TogglePaper => {
            KernelCommand::ActOnForeground(ForegroundAction::TogglePaper)
        }
        HotkeyAction::ToggleMonochrome => {
            KernelCommand::ActOnForeground(ForegroundAction::ToggleMonochrome)
        }
        HotkeyAction::ToggleDimmer => {
            KernelCommand::ActOnForeground(ForegroundAction::ToggleDimmer)
        }
        HotkeyAction::ToggleAcrylic => {
            KernelCommand::ActOnForeground(ForegroundAction::ToggleAcrylic)
        }
        HotkeyAction::ToggleSpotlight => {
            KernelCommand::ActOnForeground(ForegroundAction::ToggleSpotlight)
        }
        HotkeyAction::ToggleDesktopSpotlight => {
            KernelCommand::ActOnForeground(ForegroundAction::ToggleDesktopSpotlight)
        }
        HotkeyAction::TriggerSpotlightPulse => {
            KernelCommand::ActOnForeground(ForegroundAction::TriggerSpotlightPulse)
        }
        HotkeyAction::ToggleAutoDimInactive => {
            KernelCommand::RunBatchMacro(BatchMacroAction::ToggleAutoDimInactive)
        }
        HotkeyAction::ToggleAnchor => {
            KernelCommand::ActOnForeground(ForegroundAction::ToggleAnchor)
        }
        HotkeyAction::ApplyRememberedState => {
            KernelCommand::ActOnForeground(ForegroundAction::ApplyRememberedState)
        }
        HotkeyAction::WheelOpacityCoarse => {
            KernelCommand::ActOnForeground(ForegroundAction::TriggerWheelAdjust {
                target: WheelAdjustTarget::Opacity,
                precision: WheelPrecision::Coarse,
            })
        }
        HotkeyAction::WheelOpacityFine => {
            KernelCommand::ActOnForeground(ForegroundAction::TriggerWheelAdjust {
                target: WheelAdjustTarget::Opacity,
                precision: WheelPrecision::Fine,
            })
        }
        HotkeyAction::WheelSpotlightSizeCoarse => {
            KernelCommand::ActOnForeground(ForegroundAction::TriggerWheelAdjust {
                target: WheelAdjustTarget::SpotlightSize,
                precision: WheelPrecision::Coarse,
            })
        }
        HotkeyAction::WheelSpotlightSizeFine => {
            KernelCommand::ActOnForeground(ForegroundAction::TriggerWheelAdjust {
                target: WheelAdjustTarget::SpotlightSize,
                precision: WheelPrecision::Fine,
            })
        }
        HotkeyAction::WheelSpotlightDimCoarse => {
            KernelCommand::ActOnForeground(ForegroundAction::TriggerWheelAdjust {
                target: WheelAdjustTarget::SpotlightDim,
                precision: WheelPrecision::Coarse,
            })
        }
        HotkeyAction::WheelSpotlightDimFine => {
            KernelCommand::ActOnForeground(ForegroundAction::TriggerWheelAdjust {
                target: WheelAdjustTarget::SpotlightDim,
                precision: WheelPrecision::Fine,
            })
        }
        HotkeyAction::WheelPaperWarmthCoarse => {
            KernelCommand::ActOnForeground(ForegroundAction::TriggerWheelAdjust {
                target: WheelAdjustTarget::PaperWarmth,
                precision: WheelPrecision::Coarse,
            })
        }
        HotkeyAction::WheelPaperWarmthFine => {
            KernelCommand::ActOnForeground(ForegroundAction::TriggerWheelAdjust {
                target: WheelAdjustTarget::PaperWarmth,
                precision: WheelPrecision::Fine,
            })
        }
        HotkeyAction::WheelDimmerLevelCoarse => {
            KernelCommand::ActOnForeground(ForegroundAction::TriggerWheelAdjust {
                target: WheelAdjustTarget::DimmerLevel,
                precision: WheelPrecision::Coarse,
            })
        }
        HotkeyAction::WheelDimmerLevelFine => {
            KernelCommand::ActOnForeground(ForegroundAction::TriggerWheelAdjust {
                target: WheelAdjustTarget::DimmerLevel,
                precision: WheelPrecision::Fine,
            })
        }
        HotkeyAction::WheelAcrylicOpacityCoarse => {
            KernelCommand::ActOnForeground(ForegroundAction::TriggerWheelAdjust {
                target: WheelAdjustTarget::AcrylicOpacity,
                precision: WheelPrecision::Coarse,
            })
        }
        HotkeyAction::WheelAcrylicOpacityFine => {
            KernelCommand::ActOnForeground(ForegroundAction::TriggerWheelAdjust {
                target: WheelAdjustTarget::AcrylicOpacity,
                precision: WheelPrecision::Fine,
            })
        }
        HotkeyAction::BatchShrinkAll => KernelCommand::RunBatchMacro(BatchMacroAction::ShrinkAll),
        HotkeyAction::BatchMinimizeAllPip => {
            KernelCommand::RunBatchMacro(BatchMacroAction::MinimizeAllPip)
        }
        HotkeyAction::BatchExitAllPip => KernelCommand::RunBatchMacro(BatchMacroAction::ExitAllPip),
        HotkeyAction::BatchUntopAll => KernelCommand::RunBatchMacro(BatchMacroAction::UntopAll),
        HotkeyAction::BatchToggleAnchors => {
            KernelCommand::RunBatchMacro(BatchMacroAction::ToggleAnchors)
        }
    }
}

/// Immediately dispatches a triggered [`HotkeyAction`] to the resident Win32 [`KernelHandle`].
pub fn dispatch_hotkey_action(action: HotkeyAction, kernel: &KernelHandle) {
    let result = match action {
        HotkeyAction::ToggleTopmost => kernel.act_on_foreground(ForegroundAction::ToggleTopmost),
        HotkeyAction::ToggleOpacity => {
            kernel.act_on_foreground(ForegroundAction::ToggleOpacityPreset)
        }
        HotkeyAction::OpacityCoarseUp => {
            kernel.act_on_foreground(ForegroundAction::OpacityCoarseUp)
        }
        HotkeyAction::OpacityCoarseDown => {
            kernel.act_on_foreground(ForegroundAction::OpacityCoarseDown)
        }
        HotkeyAction::OpacityFineUp => kernel.act_on_foreground(ForegroundAction::OpacityFineUp),
        HotkeyAction::OpacityFineDown => {
            kernel.act_on_foreground(ForegroundAction::OpacityFineDown)
        }
        HotkeyAction::OpacityReset => kernel.act_on_foreground(ForegroundAction::OpacityReset),
        HotkeyAction::ToggleClickThrough => {
            kernel.act_on_foreground(ForegroundAction::ToggleClickThrough)
        }
        HotkeyAction::TogglePip => kernel.act_on_foreground(ForegroundAction::TogglePip),
        HotkeyAction::TogglePipInteract => {
            kernel.act_on_foreground(ForegroundAction::TogglePipInteract)
        }
        HotkeyAction::StartPipCrop => kernel.act_on_foreground(ForegroundAction::StartPipCrop),
        HotkeyAction::ToggleDark => kernel.act_on_foreground(ForegroundAction::ToggleDark),
        HotkeyAction::TogglePaper => kernel.act_on_foreground(ForegroundAction::TogglePaper),
        HotkeyAction::ToggleMonochrome => {
            kernel.act_on_foreground(ForegroundAction::ToggleMonochrome)
        }
        HotkeyAction::ToggleDimmer => kernel.act_on_foreground(ForegroundAction::ToggleDimmer),
        HotkeyAction::ToggleAcrylic => kernel.act_on_foreground(ForegroundAction::ToggleAcrylic),
        HotkeyAction::ToggleSpotlight => {
            kernel.act_on_foreground(ForegroundAction::ToggleSpotlight)
        }
        HotkeyAction::ToggleDesktopSpotlight => {
            kernel.act_on_foreground(ForegroundAction::ToggleDesktopSpotlight)
        }
        HotkeyAction::TriggerSpotlightPulse => {
            kernel.act_on_foreground(ForegroundAction::TriggerSpotlightPulse)
        }
        HotkeyAction::ToggleAutoDimInactive => {
            kernel.run_batch_macro(BatchMacroAction::ToggleAutoDimInactive)
        }
        HotkeyAction::ToggleAnchor => kernel.act_on_foreground(ForegroundAction::ToggleAnchor),
        HotkeyAction::ApplyRememberedState => {
            kernel.act_on_foreground(ForegroundAction::ApplyRememberedState)
        }
        HotkeyAction::WheelOpacityCoarse
        | HotkeyAction::WheelOpacityFine
        | HotkeyAction::WheelSpotlightSizeCoarse
        | HotkeyAction::WheelSpotlightSizeFine
        | HotkeyAction::WheelSpotlightDimCoarse
        | HotkeyAction::WheelSpotlightDimFine
        | HotkeyAction::WheelPaperWarmthCoarse
        | HotkeyAction::WheelPaperWarmthFine
        | HotkeyAction::WheelDimmerLevelCoarse
        | HotkeyAction::WheelDimmerLevelFine
        | HotkeyAction::WheelAcrylicOpacityCoarse
        | HotkeyAction::WheelAcrylicOpacityFine => {
            let Some((target, precision)) = action.wheel_adjust_spec() else {
                return;
            };
            kernel.act_on_foreground(ForegroundAction::TriggerWheelAdjust { target, precision })
        }
        HotkeyAction::BatchShrinkAll => kernel.run_batch_macro(BatchMacroAction::ShrinkAll),
        HotkeyAction::BatchMinimizeAllPip => {
            kernel.run_batch_macro(BatchMacroAction::MinimizeAllPip)
        }
        HotkeyAction::BatchExitAllPip => kernel.run_batch_macro(BatchMacroAction::ExitAllPip),
        HotkeyAction::BatchUntopAll => kernel.run_batch_macro(BatchMacroAction::UntopAll),
        HotkeyAction::BatchToggleAnchors => kernel.run_batch_macro(BatchMacroAction::ToggleAnchors),
    };

    if let Err(err) = result {
        warn!(
            module = MODULE_NAME,
            action = "dispatch_hotkey_action",
            hotkey_action = ?action,
            error = %err,
            "Failed to forward global hotkey action to Win32 kernel"
        );
    } else {
        debug!(
            module = MODULE_NAME,
            action = "dispatch_hotkey_action",
            hotkey_action = ?action,
            "Dispatched global hotkey action to Win32 kernel"
        );
    }
}

/// Unregisters all supplied hotkeys through `registrar` and clears active routing entries
/// without modifying the caller's [`HotkeysConfig`], used when suspending hotkeys during recording.
pub fn suspend_with_registrar<R: HotkeyRegistrar>(
    registrar: &mut R,
    registered: &mut Vec<HotKey>,
    id_to_action: &mut HashMap<u32, HotkeyAction>,
) {
    if !registered.is_empty() {
        registrar.unregister_all(registered);
        registered.clear();
    }
    id_to_action.clear();
}

/// Analyzes `cfg`, unregisters `registered`, and binds eligible slots through `registrar`.
pub fn rebind_with_registrar<R: HotkeyRegistrar>(
    cfg: &HotkeysConfig,
    registrar: &mut R,
    registered: &mut Vec<HotKey>,
    id_to_action: &mut HashMap<u32, HotkeyAction>,
) -> BTreeMap<HotkeyAction, HotkeyBindState> {
    if !registered.is_empty() {
        registrar.unregister_all(registered);
        registered.clear();
    }
    id_to_action.clear();

    let mut statuses = analyze_hotkeys_config(cfg);

    for action in HotkeyAction::ALL {
        let maybe_canonical = match statuses.get(&action) {
            Some(HotkeyBindState::Bound { canonical }) => Some(canonical.clone()),
            _ => None,
        };

        let Some(canonical) = maybe_canonical else {
            continue;
        };

        let parsed = match parse_and_normalize_hotkey_for_action(action, &canonical) {
            Ok(Some(parsed)) => parsed,
            Ok(None) => {
                statuses.insert(action, HotkeyBindState::Disabled);
                continue;
            }
            Err(err) => {
                statuses.insert(
                    action,
                    HotkeyBindState::Invalid {
                        raw: canonical,
                        message: err.to_string(),
                    },
                );
                continue;
            }
        };

        if parsed.is_modifier_only() {
            // Modifier-only wheel shortcuts are monitored asynchronously via Win32 Raw Input in
            // lumapane-win32 rather than RegisterHotKey (which requires a non-modifier VK).
            continue;
        }

        match to_global_hotkey_shortcut(&parsed) {
            Ok(shortcut) => match registrar.register(shortcut) {
                Ok(()) => {
                    registered.push(shortcut);
                    id_to_action.insert(shortcut.id(), action);
                }
                Err(os_err) => {
                    warn!(
                        module = MODULE_NAME,
                        action = "register_hotkey_system_conflict",
                        hotkey_action = ?action,
                        canonical = %canonical,
                        os_error = %os_err,
                        "OS rejected global hotkey registration"
                    );
                    statuses.insert(
                        action,
                        HotkeyBindState::SystemConflict {
                            canonical: canonical.clone(),
                            message: format!(
                                "快捷键 {canonical} 已被系统或其他程序占用，请更换组合键"
                            ),
                        },
                    );
                }
            },
            Err(msg) => {
                statuses.insert(
                    action,
                    HotkeyBindState::Invalid {
                        raw: canonical,
                        message: msg,
                    },
                );
            }
        }
    }

    statuses
}

fn mark_all_bound_as_unavailable(
    mut statuses: BTreeMap<HotkeyAction, HotkeyBindState>,
    reason: &str,
) -> BTreeMap<HotkeyAction, HotkeyBindState> {
    for state in statuses.values_mut() {
        if let HotkeyBindState::Bound { canonical } = state {
            let canonical_copy = canonical.clone();
            *state = HotkeyBindState::SystemConflict {
                canonical: canonical_copy.clone(),
                message: format!(
                    "快捷键 {canonical_copy} 注册失败（{reason}），请检查系统热键服务"
                ),
            };
        }
    }
    statuses
}

fn rebind_on_current_main_thread(
    cfg: &HotkeysConfig,
    routing_table: &Arc<RwLock<HashMap<u32, HotkeyAction>>>,
    shutdown_flag: &AtomicBool,
) -> BTreeMap<HotkeyAction, HotkeyBindState> {
    if shutdown_flag.load(Ordering::Acquire) {
        let mut write_guard = match routing_table.write() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        write_guard.clear();
        return mark_all_bound_as_unavailable(
            analyze_hotkeys_config(cfg),
            "宿主正在退出，已跳过热键注册",
        );
    }

    MAIN_HOTKEY_RUNTIME.with(|cell| {
        let mut slot = cell.borrow_mut();
        if slot.is_none() {
            match GlobalHotKeyManager::new() {
                Ok(manager) => {
                    *slot = Some(MainThreadHotkeyRuntime {
                        manager,
                        registered: Vec::with_capacity(HotkeyAction::ALL.len()),
                    });
                }
                Err(err) => {
                    error!(
                        module = MODULE_NAME,
                        action = "init_global_hotkey_manager_failed",
                        error = %err,
                        "Failed to initialize Win32 GlobalHotKeyManager on main thread"
                    );
                    let mut write_guard = match routing_table.write() {
                        Ok(guard) => guard,
                        Err(poisoned) => poisoned.into_inner(),
                    };
                    write_guard.clear();
                    return mark_all_bound_as_unavailable(
                        analyze_hotkeys_config(cfg),
                        &err.to_string(),
                    );
                }
            }
        }

        let Some(runtime) = slot.as_mut() else {
            return mark_all_bound_as_unavailable(
                analyze_hotkeys_config(cfg),
                "主线程热键管理器未就绪",
            );
        };

        let mut next_map = HashMap::with_capacity(HotkeyAction::ALL.len());
        let statuses = rebind_with_registrar(
            cfg,
            &mut runtime.manager,
            &mut runtime.registered,
            &mut next_map,
        );

        let mut write_guard = match routing_table.write() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        *write_guard = next_map;

        statuses
    })
}

const FALLBACK_PROBE_POOL: &[&str] = &[
    "Ctrl+Alt+6",
    "Ctrl+Alt+7",
    "Ctrl+Alt+8",
    "Ctrl+Alt+9",
    "Ctrl+Alt+0",
    "Ctrl+Alt+T",
    "Ctrl+Alt+O",
    "Ctrl+Alt+K",
    "Ctrl+Alt+P",
    "Ctrl+Alt+I",
    "Ctrl+Alt+C",
    "Ctrl+Alt+D",
    "Ctrl+Alt+G",
    "Ctrl+Alt+M",
    "Ctrl+Shift+Alt+F9",
    "Ctrl+Shift+Alt+F10",
    "Ctrl+Shift+Alt+F11",
];

/// Probes whether `combo` is currently free at the OS `RegisterHotKey` layer using `registrar`.
///
/// Shortcuts already held by LumaPane itself (`owned_ids`) are treated as available so internal
/// conflicts are handled separately from external-application conflicts without any timing race.
pub fn probe_hotkey_with_registrar<R: HotkeyRegistrar>(
    registrar: &mut R,
    owned_ids: &[u32],
    combo: &str,
    cfg: &HotkeysConfig,
    allow_modifier_only: bool,
) -> HotkeyProbeResult {
    let trimmed = combo.trim();
    if trimmed.is_empty() {
        return HotkeyProbeResult {
            canonical: String::new(),
            available: true,
            ..Default::default()
        };
    }

    let parsed = match parse_and_normalize_hotkey_with_options(trimmed, allow_modifier_only) {
        Ok(Some(parsed)) => parsed,
        Ok(None) => {
            return HotkeyProbeResult {
                canonical: String::new(),
                available: true,
                ..Default::default()
            };
        }
        Err(err) => {
            return HotkeyProbeResult {
                canonical: trimmed.to_string(),
                available: false,
                reason: Some(err.to_string()),
                ..Default::default()
            };
        }
    };

    let canonical = parsed.canonical.clone();
    if parsed.is_modifier_only() {
        return HotkeyProbeResult {
            canonical,
            available: true,
            ..Default::default()
        };
    }
    let hotkey = match to_global_hotkey_shortcut(&parsed) {
        Ok(hk) => hk,
        Err(reason) => {
            return HotkeyProbeResult {
                canonical,
                available: false,
                reason: Some(reason),
                ..Default::default()
            };
        }
    };

    if owned_ids.contains(&hotkey.id()) {
        return HotkeyProbeResult {
            canonical,
            available: true,
            ..Default::default()
        };
    }

    match registrar.register(hotkey) {
        Ok(()) => {
            registrar.unregister_all(&[hotkey]);
            HotkeyProbeResult {
                canonical,
                available: true,
                ..Default::default()
            }
        }
        Err(err) => {
            let mut occupied_upper = std::collections::HashSet::new();
            occupied_upper.insert(canonical.to_ascii_uppercase());
            for state in analyze_hotkeys_config(cfg).into_values() {
                match state {
                    HotkeyBindState::Bound { canonical: c }
                    | HotkeyBindState::SystemConflict { canonical: c, .. }
                    | HotkeyBindState::InternalConflict { canonical: c, .. } => {
                        occupied_upper.insert(c.to_ascii_uppercase());
                    }
                    HotkeyBindState::Disabled | HotkeyBindState::Invalid { .. } => {}
                }
            }

            let mut candidates = Vec::with_capacity(2 + FALLBACK_PROBE_POOL.len());
            candidates.push(format!("Ctrl+Alt+{}", parsed.key));
            candidates.push(format!("Ctrl+Shift+Alt+{}", parsed.key));
            for fallback in FALLBACK_PROBE_POOL {
                candidates.push((*fallback).to_string());
            }

            let mut suggested_alternative = None;
            for cand in candidates {
                let Ok(Some(cand_parsed)) = parse_and_normalize_hotkey(&cand) else {
                    continue;
                };
                if occupied_upper.contains(&cand_parsed.canonical.to_ascii_uppercase()) {
                    continue;
                }
                let Ok(cand_hk) = to_global_hotkey_shortcut(&cand_parsed) else {
                    continue;
                };
                if owned_ids.contains(&cand_hk.id()) {
                    continue;
                }
                if registrar.register(cand_hk).is_ok() {
                    registrar.unregister_all(&[cand_hk]);
                    suggested_alternative = Some(cand_parsed.canonical);
                    break;
                }
            }

            HotkeyProbeResult {
                canonical: canonical.clone(),
                available: false,
                reason: Some(format!("快捷键 {canonical} 已被其他程序或系统占用（{err}）")),
                suggested_alternative,
                likely_owners: Vec::new(),
            }
        }
    }
}

fn probe_on_current_main_thread(
    combo: &str,
    cfg: &HotkeysConfig,
    allow_modifier_only: bool,
    shutdown_flag: &AtomicBool,
) -> HotkeyProbeResult {
    if shutdown_flag.load(Ordering::Acquire) {
        return HotkeyProbeResult {
            canonical: combo.trim().to_string(),
            available: false,
            reason: Some("宿主正在退出，已跳过热键预检".to_string()),
            ..Default::default()
        };
    }

    MAIN_HOTKEY_RUNTIME.with(|cell| {
        let mut slot = cell.borrow_mut();
        if slot.is_none() {
            match GlobalHotKeyManager::new() {
                Ok(manager) => {
                    *slot = Some(MainThreadHotkeyRuntime {
                        manager,
                        registered: Vec::new(),
                    });
                }
                Err(err) => {
                    return HotkeyProbeResult {
                        canonical: combo.trim().to_string(),
                        available: false,
                        reason: Some(format!("主线程热键管理器不可用：{err}")),
                        ..Default::default()
                    };
                }
            }
        }

        let Some(runtime) = slot.as_mut() else {
            return HotkeyProbeResult {
                canonical: combo.trim().to_string(),
                available: false,
                reason: Some("主线程热键管理器未就绪".to_string()),
                ..Default::default()
            };
        };

        let owned_ids: Vec<u32> = runtime.registered.iter().map(HotKey::id).collect();
        probe_hotkey_with_registrar(
            &mut runtime.manager,
            &owned_ids,
            combo,
            cfg,
            allow_modifier_only,
        )
    })
}

fn suspend_on_current_main_thread(routing_table: &Arc<RwLock<HashMap<u32, HotkeyAction>>>) {
    let mut write_guard = match routing_table.write() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    };

    MAIN_HOTKEY_RUNTIME.with(|cell| {
        let mut slot = cell.borrow_mut();
        if let Some(runtime) = slot.as_mut() {
            suspend_with_registrar(
                &mut runtime.manager,
                &mut runtime.registered,
                &mut write_guard,
            );
        } else {
            write_guard.clear();
        }
    });
}

fn unregister_all_on_current_main_thread(routing_table: &Arc<RwLock<HashMap<u32, HotkeyAction>>>) {
    {
        let mut write_guard = match routing_table.write() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        write_guard.clear();
    }

    MAIN_HOTKEY_RUNTIME.with(|cell| {
        let mut slot = cell.borrow_mut();
        if let Some(mut runtime) = slot.take() {
            if !runtime.registered.is_empty() {
                <GlobalHotKeyManager as HotkeyRegistrar>::unregister_all(
                    &mut runtime.manager,
                    &runtime.registered,
                );
                runtime.registered.clear();
            }
        }
    });
}

/// Thread-safe handle coordinating main-thread hotkey registration and background event dispatch.
#[derive(Clone)]
pub struct HotkeyBridge {
    main_thread_id: ThreadId,
    routing_table: Arc<RwLock<HashMap<u32, HotkeyAction>>>,
    shutdown_flag: Arc<AtomicBool>,
    suspended: Arc<AtomicBool>,
}

impl HotkeyBridge {
    /// Initializes the main-thread `GlobalHotKeyManager`, binds initial hotkeys, and spawns the listener.
    pub fn init_on_main_thread(
        cfg: &HotkeysConfig,
        kernel: KernelHandle,
    ) -> (Self, BTreeMap<HotkeyAction, HotkeyBindState>) {
        let main_thread_id = thread::current().id();
        let routing_table = Arc::new(RwLock::new(HashMap::with_capacity(HotkeyAction::ALL.len())));
        let shutdown_flag = Arc::new(AtomicBool::new(false));
        let suspended = Arc::new(AtomicBool::new(false));

        let statuses = rebind_on_current_main_thread(cfg, &routing_table, &shutdown_flag);

        let routing_for_listener = Arc::clone(&routing_table);
        let shutdown_for_listener = Arc::clone(&shutdown_flag);
        if let Err(err) = thread::Builder::new()
            .name("lumapane-hotkey-listener".to_string())
            .spawn(move || {
                run_hotkey_event_listener(routing_for_listener, shutdown_for_listener, kernel);
            })
        {
            error!(
                module = MODULE_NAME,
                action = "spawn_hotkey_listener_failed",
                error = %err,
                "Failed to spawn global hotkey event listener thread"
            );
        } else {
            info!(
                module = MODULE_NAME,
                action = "init_hotkey_bridge",
                bound_count = statuses
                    .values()
                    .filter(|s| matches!(s, HotkeyBindState::Bound { .. }))
                    .count(),
                "Initialized main-thread GlobalHotKeyManager and listener"
            );
        }

        (
            Self {
                main_thread_id,
                routing_table,
                shutdown_flag,
                suspended,
            },
            statuses,
        )
    }

    /// Returns `true` while OS global hotkeys are temporarily suspended for shortcut recording.
    #[must_use]
    pub fn is_suspended(&self) -> bool {
        self.suspended.load(Ordering::Acquire)
    }

    /// Temporarily suspends (`suspended = true`) or resumes (`suspended = false`) OS-level global
    /// hotkey bindings so users can record already-bound shortcuts inside WebView2 without the OS
    /// intercepting them.
    pub fn set_suspended(
        &self,
        app: &AppHandle,
        suspended: bool,
        cfg: &HotkeysConfig,
    ) -> Option<BTreeMap<HotkeyAction, HotkeyBindState>> {
        if self.shutdown_flag.load(Ordering::Acquire) {
            return None;
        }

        if suspended {
            let was_suspended = self.suspended.swap(true, Ordering::AcqRel);
            if was_suspended {
                return None;
            }

            if thread::current().id() == self.main_thread_id {
                suspend_on_current_main_thread(&self.routing_table);
                return None;
            }

            let routing_table = Arc::clone(&self.routing_table);
            let (tx, rx) = mpsc::sync_channel(1);
            if app
                .run_on_main_thread(move || {
                    suspend_on_current_main_thread(&routing_table);
                    let _ = tx.send(());
                })
                .is_ok()
            {
                let _ = rx.recv_timeout(MAIN_THREAD_DISPATCH_TIMEOUT);
            }
            debug!(
                module = MODULE_NAME,
                action = "suspend_hotkeys",
                "Temporarily suspended OS global hotkeys for shortcut recording"
            );
            None
        } else {
            let was_suspended = self.suspended.swap(false, Ordering::AcqRel);
            if !was_suspended {
                return None;
            }
            debug!(
                module = MODULE_NAME,
                action = "resume_hotkeys",
                "Resuming OS global hotkeys after shortcut recording"
            );
            Some(self.rebind_hotkeys(app, cfg))
        }
    }

    /// Probes whether `combo` is currently free at the OS `RegisterHotKey` layer on the main thread
    /// without altering active LumaPane bindings.
    pub fn probe_availability(
        &self,
        app: &AppHandle,
        combo: &str,
        cfg: &HotkeysConfig,
        action: Option<HotkeyAction>,
    ) -> HotkeyProbeResult {
        let allow_modifier_only = action.is_some_and(HotkeyAction::allows_modifier_only);
        if self.shutdown_flag.load(Ordering::Acquire) {
            return HotkeyProbeResult {
                canonical: combo.trim().to_string(),
                available: false,
                reason: Some("宿主正在退出，已跳过热键预检".to_string()),
                ..Default::default()
            };
        }

        if thread::current().id() == self.main_thread_id {
            return probe_on_current_main_thread(
                combo,
                cfg,
                allow_modifier_only,
                &self.shutdown_flag,
            );
        }

        let combo_owned = combo.to_string();
        let cfg_owned = cfg.clone();
        let shutdown_flag = Arc::clone(&self.shutdown_flag);
        let (tx, rx) = mpsc::sync_channel(1);

        if let Err(err) = app.run_on_main_thread(move || {
            let result = probe_on_current_main_thread(
                &combo_owned,
                &cfg_owned,
                allow_modifier_only,
                &shutdown_flag,
            );
            let _ = tx.send(result);
        }) {
            return HotkeyProbeResult {
                canonical: combo.trim().to_string(),
                available: false,
                reason: Some(format!("主线程调度失败：{err}")),
                ..Default::default()
            };
        }

        rx.recv_timeout(MAIN_THREAD_DISPATCH_TIMEOUT)
            .unwrap_or_else(|err| HotkeyProbeResult {
                canonical: combo.trim().to_string(),
                available: false,
                reason: Some(format!("等待主线程热键预检超时：{err}")),
                ..Default::default()
            })
    }

    /// Rebinds all configured hotkeys on the main Win32 event-loop thread and returns updated bind statuses.
    pub fn rebind_hotkeys(
        &self,
        app: &AppHandle,
        cfg: &HotkeysConfig,
    ) -> BTreeMap<HotkeyAction, HotkeyBindState> {
        self.suspended.store(false, Ordering::Release);
        if self.shutdown_flag.load(Ordering::Acquire) {
            return mark_all_bound_as_unavailable(
                analyze_hotkeys_config(cfg),
                "宿主正在退出，已跳过热键注册",
            );
        }

        if thread::current().id() == self.main_thread_id {
            return rebind_on_current_main_thread(cfg, &self.routing_table, &self.shutdown_flag);
        }

        let cfg_owned = cfg.clone();
        let routing_table = Arc::clone(&self.routing_table);
        let shutdown_flag = Arc::clone(&self.shutdown_flag);
        let (tx, rx) = mpsc::sync_channel(1);

        if let Err(err) = app.run_on_main_thread(move || {
            let result = rebind_on_current_main_thread(&cfg_owned, &routing_table, &shutdown_flag);
            let _ = tx.send(result);
        }) {
            warn!(
                module = MODULE_NAME,
                action = "dispatch_rebind_main_thread_failed",
                error = %err,
                "Failed to dispatch hotkey rebind onto Tauri main thread"
            );
            return mark_all_bound_as_unavailable(
                analyze_hotkeys_config(cfg),
                &format!("主线程调度失败：{err}"),
            );
        }

        match rx.recv_timeout(MAIN_THREAD_DISPATCH_TIMEOUT) {
            Ok(statuses) => statuses,
            Err(err) => {
                warn!(
                    module = MODULE_NAME,
                    action = "await_rebind_main_thread_timeout",
                    error = %err,
                    "Timed out awaiting main-thread hotkey rebind completion"
                );
                mark_all_bound_as_unavailable(
                    analyze_hotkeys_config(cfg),
                    &format!("等待主线程热键注册超时：{err}"),
                )
            }
        }
    }

    /// Unregisters all active hotkeys and signals the background listener thread to stop.
    pub fn shutdown(&self, app: &AppHandle) {
        self.shutdown_flag.store(true, Ordering::Release);

        if thread::current().id() == self.main_thread_id {
            unregister_all_on_current_main_thread(&self.routing_table);
            return;
        }

        let routing_table = Arc::clone(&self.routing_table);
        let (tx, rx) = mpsc::sync_channel(1);
        if app
            .run_on_main_thread(move || {
                unregister_all_on_current_main_thread(&routing_table);
                let _ = tx.send(());
            })
            .is_ok()
        {
            let _ = rx.recv_timeout(Duration::from_millis(800));
        }
    }
}

fn run_hotkey_event_listener(
    routing_table: Arc<RwLock<HashMap<u32, HotkeyAction>>>,
    shutdown_flag: Arc<AtomicBool>,
    kernel: KernelHandle,
) {
    let receiver = GlobalHotKeyEvent::receiver();

    while !shutdown_flag.load(Ordering::Acquire) {
        let Ok(event) = receiver.recv_timeout(LISTENER_POLL_TIMEOUT) else {
            continue;
        };

        if shutdown_flag.load(Ordering::Acquire) {
            break;
        }

        if event.state != HotKeyState::Pressed {
            continue;
        }

        let matched_action = {
            let read_guard = match routing_table.read() {
                Ok(guard) => guard,
                Err(poisoned) => poisoned.into_inner(),
            };
            read_guard.get(&event.id).copied()
        };

        if let Some(action) = matched_action {
            dispatch_hotkey_action(action, &kernel);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Arc;
    use std::time::{SystemTime, UNIX_EPOCH};

    use lumapane_core::{
        parse_and_normalize_hotkey, AppConfig, BatchMacroAction, ForegroundAction, HotkeyAction,
        HotkeyBindState, HotkeysConfig, KernelCommand, RecoveryLedgerStore, RuleFilterMode,
    };
    use lumapane_win32::{KernelHandle, KernelSpawnOptions};

    use super::*;

    static HOTKEY_TEST_SEQ: AtomicU64 = AtomicU64::new(1);

    struct MockRegistrar {
        occupied: HashSet<HotKey>,
        active: Vec<HotKey>,
        unregister_batches: usize,
    }

    impl MockRegistrar {
        fn new(occupied: impl IntoIterator<Item = HotKey>) -> Self {
            Self {
                occupied: occupied.into_iter().collect(),
                active: Vec::new(),
                unregister_batches: 0,
            }
        }
    }

    impl HotkeyRegistrar for MockRegistrar {
        fn register(&mut self, hotkey: HotKey) -> Result<(), String> {
            if self.occupied.contains(&hotkey) || self.active.contains(&hotkey) {
                return Err("already registered".to_string());
            }
            self.active.push(hotkey);
            Ok(())
        }

        fn unregister_all(&mut self, hotkeys: &[HotKey]) {
            self.unregister_batches += 1;
            self.active.retain(|item| !hotkeys.contains(item));
        }
    }

    #[test]
    fn all_default_hotkeys_convert_to_distinct_global_shortcuts() {
        let defaults = HotkeysConfig::default();
        let mut ids = HashSet::new();

        let default_disabled = [
            HotkeyAction::TriggerSpotlightPulse,
            HotkeyAction::OpacityCoarseUp,
            HotkeyAction::OpacityCoarseDown,
            HotkeyAction::OpacityFineUp,
            HotkeyAction::OpacityFineDown,
            HotkeyAction::OpacityReset,
            HotkeyAction::ToggleMonochrome,
            HotkeyAction::ToggleDimmer,
            HotkeyAction::ToggleAcrylic,
            HotkeyAction::ToggleAutoDimInactive,
            HotkeyAction::ApplyRememberedState,
        ];

        for action in HotkeyAction::ALL {
            let raw = action.get_from_config(&defaults);
            let maybe_parsed =
                parse_and_normalize_hotkey(raw).expect("default hotkey should parse");
            if default_disabled.contains(&action) || action.wheel_adjust_spec().is_some() {
                assert!(
                    maybe_parsed.is_none(),
                    "{action:?} should be disabled by default"
                );
                continue;
            }

            let parsed = maybe_parsed.expect("default hotkey is enabled");
            let shortcut =
                to_global_hotkey_shortcut(&parsed).expect("default hotkey must map to HotKey");
            assert_ne!(shortcut.id(), 0);
            assert!(
                ids.insert(shortcut.id()),
                "duplicate HotKey id generated for {action:?}"
            );
        }

        assert_eq!(ids.len(), 16);
    }

    #[test]
    fn maps_function_keys_digits_arrows_navigation_punctuation_and_all_modifiers() {
        for num in 1..=24 {
            let raw = format!("F{num}");
            let parsed = parse_and_normalize_hotkey(&raw)
                .expect("function key should parse")
                .expect("enabled");
            let hk = to_global_hotkey_shortcut(&parsed).expect("function key should map");
            assert_eq!(hk.mods, Modifiers::empty());
        }

        for digit in 0..=9 {
            let raw = format!("Ctrl+Alt+{digit}");
            let parsed = parse_and_normalize_hotkey(&raw)
                .expect("digit hotkey should parse")
                .expect("enabled");
            let hk = to_global_hotkey_shortcut(&parsed).expect("digit hotkey should map");
            assert_eq!(hk.mods, Modifiers::CONTROL | Modifiers::ALT);
        }

        for ch in 'A'..='Z' {
            let raw = format!("Alt+{ch}");
            let parsed = parse_and_normalize_hotkey(&raw)
                .expect("letter hotkey should parse")
                .expect("enabled");
            let hk = to_global_hotkey_shortcut(&parsed).expect("letter hotkey should map");
            assert_eq!(hk.mods, Modifiers::ALT);
        }

        let special_cases = [
            ("Ctrl+Alt+Shift+Win+Space", Code::Space),
            ("Alt+Tab", Code::Tab),
            ("Ctrl+Enter", Code::Enter),
            ("Ctrl+Shift+Escape", Code::Escape),
            ("Alt+Backspace", Code::Backspace),
            ("Ctrl+Insert", Code::Insert),
            ("Ctrl+Delete", Code::Delete),
            ("Alt+Home", Code::Home),
            ("Alt+End", Code::End),
            ("Ctrl+PageUp", Code::PageUp),
            ("Ctrl+PageDown", Code::PageDown),
            ("Win+ArrowUp", Code::ArrowUp),
            ("Win+ArrowDown", Code::ArrowDown),
            ("Win+ArrowLeft", Code::ArrowLeft),
            ("Win+ArrowRight", Code::ArrowRight),
            ("Ctrl+-", Code::Minus),
            ("Ctrl+=", Code::Equal),
            ("Ctrl++", Code::NumpadAdd),
            ("Ctrl+[", Code::BracketLeft),
            ("Ctrl+]", Code::BracketRight),
            ("Ctrl+\\", Code::Backslash),
            ("Ctrl+;", Code::Semicolon),
            ("Ctrl+'", Code::Quote),
            ("Ctrl+`", Code::Backquote),
            ("Ctrl+,", Code::Comma),
            ("Ctrl+.", Code::Period),
            ("Ctrl+/", Code::Slash),
        ];

        for (expr, expected_code) in special_cases {
            let parsed = parse_and_normalize_hotkey(expr)
                .unwrap_or_else(|e| panic!("failed to parse {expr}: {e}"))
                .expect("enabled");
            let hk = to_global_hotkey_shortcut(&parsed)
                .unwrap_or_else(|e| panic!("failed to convert {expr}: {e}"));
            assert_eq!(hk.key, expected_code, "unexpected Code for {expr}");
        }

        let all_mods = parse_and_normalize_hotkey("Ctrl+Alt+Shift+Win+Space")
            .expect("parse")
            .expect("some");
        let all_mods_hk = to_global_hotkey_shortcut(&all_mods).expect("convert");
        assert_eq!(
            all_mods_hk.mods,
            Modifiers::CONTROL | Modifiers::ALT | Modifiers::SHIFT | Modifiers::SUPER
        );
    }

    #[test]
    fn rebind_with_registrar_handles_bound_disabled_internal_invalid_and_system_conflicts() {
        let blocked_parsed = parse_and_normalize_hotkey("Alt+G")
            .expect("parse")
            .expect("some");
        let blocked_hk = to_global_hotkey_shortcut(&blocked_parsed).expect("convert Alt+G");

        let mut registrar = MockRegistrar::new([blocked_hk]);
        let mut registered = Vec::new();
        let mut id_to_action = HashMap::new();

        let cfg = HotkeysConfig {
            toggle_topmost: "Alt+K".to_string(),
            toggle_opacity: "Shift+Alt+Z".to_string(),
            batch_untop_all: "Alt+Shift+Z".to_string(),
            toggle_dark: "   ".to_string(),
            toggle_click_through: "OnlyLetter".to_string(),
            toggle_paper: "Alt+G".to_string(),
            ..HotkeysConfig::default()
        };

        let statuses =
            rebind_with_registrar(&cfg, &mut registrar, &mut registered, &mut id_to_action);
        assert_eq!(statuses.len(), HotkeyAction::ALL.len());
        assert_eq!(
            statuses.get(&HotkeyAction::ToggleTopmost),
            Some(&HotkeyBindState::Bound {
                canonical: "Alt+K".to_string(),
            })
        );
        assert_eq!(
            statuses.get(&HotkeyAction::ToggleDark),
            Some(&HotkeyBindState::Disabled)
        );
        assert_eq!(
            statuses.get(&HotkeyAction::TriggerSpotlightPulse),
            Some(&HotkeyBindState::Disabled)
        );
        assert!(matches!(
            statuses.get(&HotkeyAction::ToggleOpacity),
            Some(HotkeyBindState::InternalConflict { .. })
        ));
        assert!(matches!(
            statuses.get(&HotkeyAction::BatchUntopAll),
            Some(HotkeyBindState::InternalConflict { .. })
        ));
        assert!(matches!(
            statuses.get(&HotkeyAction::ToggleClickThrough),
            Some(HotkeyBindState::Invalid { .. })
        ));
        assert_eq!(
            statuses.get(&HotkeyAction::TogglePaper),
            Some(&HotkeyBindState::SystemConflict {
                canonical: "Alt+G".to_string(),
                message: "快捷键 Alt+G 已被系统或其他程序占用，请更换组合键".to_string(),
            })
        );

        assert_eq!(registered.len(), 11);
        assert_eq!(id_to_action.len(), 11);
        assert_eq!(registrar.active.len(), 11);

        let mut all_disabled = HotkeysConfig::default();
        for action in HotkeyAction::ALL {
            action.set_in_config(&mut all_disabled, String::new());
        }
        let next_statuses = rebind_with_registrar(
            &all_disabled,
            &mut registrar,
            &mut registered,
            &mut id_to_action,
        );
        assert_eq!(registrar.unregister_batches, 1);
        assert!(registered.is_empty());
        assert!(id_to_action.is_empty());
        assert!(registrar.active.is_empty());
        assert!(next_statuses
            .values()
            .all(|st| *st == HotkeyBindState::Disabled));
    }

    #[test]
    fn all_hotkey_actions_map_and_dispatch_to_kernel_handle() {
        let expected: [(HotkeyAction, KernelCommand); 39] = [
            (
                HotkeyAction::ToggleTopmost,
                KernelCommand::ActOnForeground(ForegroundAction::ToggleTopmost),
            ),
            (
                HotkeyAction::ToggleOpacity,
                KernelCommand::ActOnForeground(ForegroundAction::ToggleOpacityPreset),
            ),
            (
                HotkeyAction::OpacityCoarseUp,
                KernelCommand::ActOnForeground(ForegroundAction::OpacityCoarseUp),
            ),
            (
                HotkeyAction::OpacityCoarseDown,
                KernelCommand::ActOnForeground(ForegroundAction::OpacityCoarseDown),
            ),
            (
                HotkeyAction::OpacityFineUp,
                KernelCommand::ActOnForeground(ForegroundAction::OpacityFineUp),
            ),
            (
                HotkeyAction::OpacityFineDown,
                KernelCommand::ActOnForeground(ForegroundAction::OpacityFineDown),
            ),
            (
                HotkeyAction::OpacityReset,
                KernelCommand::ActOnForeground(ForegroundAction::OpacityReset),
            ),
            (
                HotkeyAction::ToggleClickThrough,
                KernelCommand::ActOnForeground(ForegroundAction::ToggleClickThrough),
            ),
            (
                HotkeyAction::TogglePip,
                KernelCommand::ActOnForeground(ForegroundAction::TogglePip),
            ),
            (
                HotkeyAction::TogglePipInteract,
                KernelCommand::ActOnForeground(ForegroundAction::TogglePipInteract),
            ),
            (
                HotkeyAction::StartPipCrop,
                KernelCommand::ActOnForeground(ForegroundAction::StartPipCrop),
            ),
            (
                HotkeyAction::ToggleDark,
                KernelCommand::ActOnForeground(ForegroundAction::ToggleDark),
            ),
            (
                HotkeyAction::TogglePaper,
                KernelCommand::ActOnForeground(ForegroundAction::TogglePaper),
            ),
            (
                HotkeyAction::ToggleMonochrome,
                KernelCommand::ActOnForeground(ForegroundAction::ToggleMonochrome),
            ),
            (
                HotkeyAction::ToggleDimmer,
                KernelCommand::ActOnForeground(ForegroundAction::ToggleDimmer),
            ),
            (
                HotkeyAction::ToggleAcrylic,
                KernelCommand::ActOnForeground(ForegroundAction::ToggleAcrylic),
            ),
            (
                HotkeyAction::ToggleSpotlight,
                KernelCommand::ActOnForeground(ForegroundAction::ToggleSpotlight),
            ),
            (
                HotkeyAction::ToggleDesktopSpotlight,
                KernelCommand::ActOnForeground(ForegroundAction::ToggleDesktopSpotlight),
            ),
            (
                HotkeyAction::TriggerSpotlightPulse,
                KernelCommand::ActOnForeground(ForegroundAction::TriggerSpotlightPulse),
            ),
            (
                HotkeyAction::ToggleAutoDimInactive,
                KernelCommand::RunBatchMacro(BatchMacroAction::ToggleAutoDimInactive),
            ),
            (
                HotkeyAction::ToggleAnchor,
                KernelCommand::ActOnForeground(ForegroundAction::ToggleAnchor),
            ),
            (
                HotkeyAction::ApplyRememberedState,
                KernelCommand::ActOnForeground(ForegroundAction::ApplyRememberedState),
            ),
            (
                HotkeyAction::WheelOpacityCoarse,
                KernelCommand::ActOnForeground(ForegroundAction::TriggerWheelAdjust {
                    target: WheelAdjustTarget::Opacity,
                    precision: WheelPrecision::Coarse,
                }),
            ),
            (
                HotkeyAction::WheelOpacityFine,
                KernelCommand::ActOnForeground(ForegroundAction::TriggerWheelAdjust {
                    target: WheelAdjustTarget::Opacity,
                    precision: WheelPrecision::Fine,
                }),
            ),
            (
                HotkeyAction::WheelSpotlightSizeCoarse,
                KernelCommand::ActOnForeground(ForegroundAction::TriggerWheelAdjust {
                    target: WheelAdjustTarget::SpotlightSize,
                    precision: WheelPrecision::Coarse,
                }),
            ),
            (
                HotkeyAction::WheelSpotlightSizeFine,
                KernelCommand::ActOnForeground(ForegroundAction::TriggerWheelAdjust {
                    target: WheelAdjustTarget::SpotlightSize,
                    precision: WheelPrecision::Fine,
                }),
            ),
            (
                HotkeyAction::WheelSpotlightDimCoarse,
                KernelCommand::ActOnForeground(ForegroundAction::TriggerWheelAdjust {
                    target: WheelAdjustTarget::SpotlightDim,
                    precision: WheelPrecision::Coarse,
                }),
            ),
            (
                HotkeyAction::WheelSpotlightDimFine,
                KernelCommand::ActOnForeground(ForegroundAction::TriggerWheelAdjust {
                    target: WheelAdjustTarget::SpotlightDim,
                    precision: WheelPrecision::Fine,
                }),
            ),
            (
                HotkeyAction::WheelPaperWarmthCoarse,
                KernelCommand::ActOnForeground(ForegroundAction::TriggerWheelAdjust {
                    target: WheelAdjustTarget::PaperWarmth,
                    precision: WheelPrecision::Coarse,
                }),
            ),
            (
                HotkeyAction::WheelPaperWarmthFine,
                KernelCommand::ActOnForeground(ForegroundAction::TriggerWheelAdjust {
                    target: WheelAdjustTarget::PaperWarmth,
                    precision: WheelPrecision::Fine,
                }),
            ),
            (
                HotkeyAction::WheelDimmerLevelCoarse,
                KernelCommand::ActOnForeground(ForegroundAction::TriggerWheelAdjust {
                    target: WheelAdjustTarget::DimmerLevel,
                    precision: WheelPrecision::Coarse,
                }),
            ),
            (
                HotkeyAction::WheelDimmerLevelFine,
                KernelCommand::ActOnForeground(ForegroundAction::TriggerWheelAdjust {
                    target: WheelAdjustTarget::DimmerLevel,
                    precision: WheelPrecision::Fine,
                }),
            ),
            (
                HotkeyAction::WheelAcrylicOpacityCoarse,
                KernelCommand::ActOnForeground(ForegroundAction::TriggerWheelAdjust {
                    target: WheelAdjustTarget::AcrylicOpacity,
                    precision: WheelPrecision::Coarse,
                }),
            ),
            (
                HotkeyAction::WheelAcrylicOpacityFine,
                KernelCommand::ActOnForeground(ForegroundAction::TriggerWheelAdjust {
                    target: WheelAdjustTarget::AcrylicOpacity,
                    precision: WheelPrecision::Fine,
                }),
            ),
            (
                HotkeyAction::BatchShrinkAll,
                KernelCommand::RunBatchMacro(BatchMacroAction::ShrinkAll),
            ),
            (
                HotkeyAction::BatchMinimizeAllPip,
                KernelCommand::RunBatchMacro(BatchMacroAction::MinimizeAllPip),
            ),
            (
                HotkeyAction::BatchExitAllPip,
                KernelCommand::RunBatchMacro(BatchMacroAction::ExitAllPip),
            ),
            (
                HotkeyAction::BatchUntopAll,
                KernelCommand::RunBatchMacro(BatchMacroAction::UntopAll),
            ),
            (
                HotkeyAction::BatchToggleAnchors,
                KernelCommand::RunBatchMacro(BatchMacroAction::ToggleAnchors),
            ),
        ];

        for (action, expected_cmd) in &expected {
            let mapped = map_hotkey_action_to_kernel_command(*action);
            assert_eq!(
                format!("{mapped:?}"),
                format!("{expected_cmd:?}"),
                "mismatch for {action:?}"
            );
        }

        let seq = HOTKEY_TEST_SEQ.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let temp_dir: PathBuf = std::env::temp_dir().join(format!(
            "lumapane_tauri_hk_{}_{}_{}",
            std::process::id(),
            nanos,
            seq
        ));
        fs::create_dir_all(&temp_dir).expect("create temp dir");
        let ledger_store = RecoveryLedgerStore::new(temp_dir.join("recovery_ledger.json"));
        let mut isolated_cfg = AppConfig::default();
        isolated_cfg.app_rules.filter_mode = RuleFilterMode::Whitelist;
        isolated_cfg.app_rules.whitelist.clear();
        let mut options = KernelSpawnOptions::new(Arc::new(isolated_cfg), ledger_store);
        options.reconcile_crash_ledger = false;

        let kernel = KernelHandle::spawn_with_noop_overlay(options).expect("spawn headless kernel");
        for action in HotkeyAction::ALL {
            dispatch_hotkey_action(action, &kernel);
        }
        assert_eq!(expected.len(), HotkeyAction::ALL.len());
        let stats = kernel
            .query_stats()
            .expect("kernel alive after 17 dispatches");
        assert_eq!(stats.managed_window_count, 0);
        kernel.shutdown().expect("clean kernel shutdown");
        let _ = fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn rebind_after_shutdown_marks_bound_slots_unavailable_without_initializing_manager() {
        let routing_table = Arc::new(RwLock::new(HashMap::from([(
            123_u32,
            HotkeyAction::ToggleTopmost,
        )])));
        let shutdown_flag = AtomicBool::new(true);
        let cfg = HotkeysConfig {
            toggle_dark: String::new(),
            ..HotkeysConfig::default()
        };

        let statuses = rebind_on_current_main_thread(&cfg, &routing_table, &shutdown_flag);

        assert!(routing_table.read().expect("read routing").is_empty());
        MAIN_HOTKEY_RUNTIME.with(|cell| {
            assert!(
                cell.borrow().is_none(),
                "GlobalHotKeyManager must not be created after shutdown_flag is set"
            );
        });
        assert_eq!(
            statuses.get(&HotkeyAction::ToggleDark),
            Some(&HotkeyBindState::Disabled)
        );
        assert!(matches!(
            statuses.get(&HotkeyAction::ToggleTopmost),
            Some(HotkeyBindState::SystemConflict { .. })
        ));
    }

    #[test]
    fn hotkey_bridge_suspend_and_resume_unregisters_without_losing_config() {
        let cfg = HotkeysConfig::default();
        let mut registrar = MockRegistrar::new([]);
        let mut registered = Vec::new();
        let mut id_to_action = HashMap::new();

        let initial_statuses =
            rebind_with_registrar(&cfg, &mut registrar, &mut registered, &mut id_to_action);
        assert_eq!(registered.len(), 16);
        assert_eq!(registrar.active.len(), 16);
        assert_eq!(id_to_action.len(), 16);
        assert_eq!(
            initial_statuses.get(&HotkeyAction::TriggerSpotlightPulse),
            Some(&HotkeyBindState::Disabled)
        );
        assert_eq!(
            initial_statuses
                .values()
                .filter(|s| matches!(s, HotkeyBindState::Bound { .. }))
                .count(),
            16
        );
        assert_eq!(
            initial_statuses
                .values()
                .filter(|s| matches!(s, HotkeyBindState::Disabled))
                .count(),
            HotkeyAction::ALL.len() - 16
        );

        suspend_with_registrar(&mut registrar, &mut registered, &mut id_to_action);
        assert!(registered.is_empty());
        assert!(registrar.active.is_empty());
        assert!(id_to_action.is_empty());
        assert_eq!(registrar.unregister_batches, 1);

        // Resume re-registers the exact same HotkeysConfig cleanly.
        let resumed_statuses =
            rebind_with_registrar(&cfg, &mut registrar, &mut registered, &mut id_to_action);
        assert_eq!(registered.len(), 16);
        assert_eq!(registrar.active.len(), 16);
        assert_eq!(id_to_action.len(), 16);
        assert_eq!(resumed_statuses, initial_statuses);
    }

    #[test]
    fn probe_hotkey_detects_free_self_owned_and_external_conflicts_with_verified_suggestion() {
        let cfg = HotkeysConfig::default();
        let alt_z = to_global_hotkey_shortcut(
            &parse_and_normalize_hotkey("Alt+Z").expect("parse").expect("some"),
        )
        .expect("alt+z");
        let ctrl_alt_z = to_global_hotkey_shortcut(
            &parse_and_normalize_hotkey("Ctrl+Alt+Z")
                .expect("parse")
                .expect("some"),
        )
        .expect("ctrl+alt+z");
        let alt_q = to_global_hotkey_shortcut(
            &parse_and_normalize_hotkey("Alt+Q").expect("parse").expect("some"),
        )
        .expect("alt+q");

        // Simulate external apps holding Alt+Z and Ctrl+Alt+Z.
        let mut registrar = MockRegistrar::new([alt_z, ctrl_alt_z]);

        // 1. Free combo registers temporarily, unregisters immediately, and reports available.
        let free_probe =
            probe_hotkey_with_registrar(&mut registrar, &[], "Ctrl+Alt+T", &cfg, false);
        assert!(free_probe.available);
        assert_eq!(free_probe.canonical, "Ctrl+Alt+T");
        assert!(registrar.active.is_empty());

        // 2. Combo currently held by LumaPane itself is treated as OS-available (internal conflict handled separately).
        let self_probe =
            probe_hotkey_with_registrar(&mut registrar, &[alt_q.id()], "Alt+Q", &cfg, false);
        assert!(self_probe.available);
        assert_eq!(self_probe.canonical, "Alt+Q");

        // 3. Externally occupied combo fails probe and skips externally occupied Ctrl+Alt+Z to suggest Ctrl+Shift+Alt+Z.
        let conflict_probe =
            probe_hotkey_with_registrar(&mut registrar, &[], "Alt+Z", &cfg, false);
        assert!(!conflict_probe.available);
        assert_eq!(conflict_probe.canonical, "Alt+Z");
        assert!(conflict_probe
            .reason
            .as_deref()
            .unwrap_or_default()
            .contains("已被其他程序或系统占用"));
        assert_eq!(
            conflict_probe.suggested_alternative.as_deref(),
            Some("Ctrl+Alt+Shift+Z")
        );
        assert!(registrar.active.is_empty());
    }

    #[test]
    fn probe_hotkey_real_os_register_hotkey_detects_external_occupation_and_release() {
        let cfg = HotkeysConfig::default();
        let combo = "Ctrl+Alt+Shift+F20";
        let parsed = parse_and_normalize_hotkey(combo)
            .expect("parse F20 combo")
            .expect("non-empty F20 combo");
        let target_hk = to_global_hotkey_shortcut(&parsed).expect("convert F20 combo");

        let mut probe_manager =
            GlobalHotKeyManager::new().expect("create real Windows GlobalHotKeyManager");

        // 1. Before any external app registers it, real Windows RegisterHotKey probe succeeds and cleans up.
        let before = probe_hotkey_with_registrar(&mut probe_manager, &[], combo, &cfg, false);
        assert!(
            before.available,
            "expected {combo} to be free before external registration, got: {before:?}"
        );

        // 2. Spawn a separate OS thread acting as an external Windows app holding RegisterHotKey(Ctrl+Alt+Shift+F20).
        let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<(), String>>(1);
        let (release_tx, release_rx) = mpsc::sync_channel::<()>(1);
        let (done_tx, done_rx) = mpsc::sync_channel::<()>(1);

        let ext_thread = thread::spawn(move || {
            let ext_manager = match GlobalHotKeyManager::new() {
                Ok(m) => m,
                Err(err) => {
                    let _ = ready_tx.send(Err(format!("ext manager init failed: {err}")));
                    return;
                }
            };
            if let Err(err) = ext_manager.register(target_hk) {
                let _ = ready_tx.send(Err(format!("ext register failed: {err}")));
                return;
            }
            let _ = ready_tx.send(Ok(()));
            let _ = release_rx.recv_timeout(Duration::from_secs(5));
            let _ = ext_manager.unregister(target_hk);
            drop(ext_manager);
            let _ = done_tx.send(());
        });

        ready_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("external hotkey thread ready")
            .expect("external app registered hotkey on real Windows OS");

        // 3. While external app holds it, real OS probe reports conflict + verified OS-free suggestion.
        let occupied = probe_hotkey_with_registrar(&mut probe_manager, &[], combo, &cfg, false);
        assert!(
            !occupied.available,
            "expected real OS probe to detect external occupation, got: {occupied:?}"
        );
        assert_eq!(occupied.canonical, combo);
        assert!(occupied
            .reason
            .as_deref()
            .unwrap_or_default()
            .contains("已被其他程序或系统占用"));
        assert!(
            occupied.suggested_alternative.is_some(),
            "expected a real OS-verified free alternative"
        );
        assert_ne!(occupied.suggested_alternative.as_deref(), Some(combo));

        // 4. Release external hotkey and confirm real OS probe immediately recovers (Recheck flow).
        let _ = release_tx.send(());
        done_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("external app released hotkey");
        ext_thread.join().expect("join external hotkey thread");

        let recovered = probe_hotkey_with_registrar(&mut probe_manager, &[], combo, &cfg, false);
        assert!(
            recovered.available,
            "expected {combo} to become available after external release, got: {recovered:?}"
        );
    }

    #[test]
    fn modifier_only_wheel_shortcut_is_bound_without_register_hotkey_and_probes_available() {
        let mut registrar = MockRegistrar::new([]);
        let mut registered = Vec::new();
        let mut id_to_action = HashMap::new();

        let cfg = HotkeysConfig {
            wheel_opacity_coarse: "Shift+Alt".to_string(),
            wheel_opacity_fine: "Ctrl+Alt".to_string(),
            ..HotkeysConfig::default()
        };

        let statuses = rebind_with_registrar(&cfg, &mut registrar, &mut registered, &mut id_to_action);
        assert_eq!(
            statuses.get(&HotkeyAction::WheelOpacityCoarse),
            Some(&HotkeyBindState::Bound {
                canonical: "Alt+Shift".to_string(),
            })
        );
        assert_eq!(
            statuses.get(&HotkeyAction::WheelOpacityFine),
            Some(&HotkeyBindState::Bound {
                canonical: "Ctrl+Alt".to_string(),
            })
        );
        assert!(
            !id_to_action
                .values()
                .any(|action| matches!(
                    action,
                    HotkeyAction::WheelOpacityCoarse | HotkeyAction::WheelOpacityFine
                )),
            "modifier-only wheel shortcuts must not be registered via RegisterHotKey"
        );

        let wheel_probe =
            probe_hotkey_with_registrar(&mut registrar, &[], "Shift+Alt", &cfg, true);
        assert!(wheel_probe.available);
        assert_eq!(wheel_probe.canonical, "Alt+Shift");

        let standard_probe =
            probe_hotkey_with_registrar(&mut registrar, &[], "Shift+Alt", &cfg, false);
        assert!(!standard_probe.available);
    }
}
