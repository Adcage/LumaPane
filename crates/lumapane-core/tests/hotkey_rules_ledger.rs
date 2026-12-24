use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{SystemTime, UNIX_EPOCH};

use lumapane_core::{
    analyze_hotkeys_config, normalize_exe_name, normalize_hotkeys_config,
    parse_and_normalize_hotkey, AppConfig, AppRulesConfig, BatchMacroAction, CompiledAppRules,
    CoreError, ForegroundAction, GpuAdapterInfo, HotkeyAction, HotkeyBindState, HotkeyModifiers,
    HotkeysConfig, HwndId, IpcError, KernelCommand, KernelStats, ManagedWindowProfileSnapshot,
    OriginalWindowSnapshot, OverlayConfigMutation, PatchConfigResult, RecoveryLedger,
    RecoveryLedgerStore, RectI32, RuleFilterMode, RunningAppInfo, RuntimeStatus, SavedAppProfile,
    SpotlightScope, SpotlightShape, WindowAction, WindowFilterToggleKind, WindowMatchTarget,
    WindowShaderEffects,
};
use serde_json::json;

static TEST_DIR_COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    fn new(prefix: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let seq = TEST_DIR_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "lumapane_core_hrl_{prefix}_{}_{}_{}",
            std::process::id(),
            nanos,
            seq
        ));
        fs::create_dir_all(&path).expect("create temp test dir");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

#[test]
fn hotkey_parse_normalizes_case_whitespace_and_modifier_order() {
    let parsed = parse_and_normalize_hotkey(" shift + alt + z ")
        .expect("valid hotkey should parse")
        .expect("non-empty hotkey should return Some");

    assert_eq!(
        parsed.modifiers,
        HotkeyModifiers {
            ctrl: false,
            alt: true,
            shift: true,
            win: false,
        }
    );
    assert_eq!(parsed.key, "Z");
    assert_eq!(parsed.canonical, "Alt+Shift+Z");

    let full = parse_and_normalize_hotkey("super + shift + menu + control + esc")
        .expect("all modifier aliases should parse")
        .expect("should return Some");
    assert_eq!(full.canonical, "Ctrl+Alt+Shift+Win+Escape");

    let arrow = parse_and_normalize_hotkey("ctrl + arrowUp")
        .expect("arrow alias should parse")
        .expect("should return Some");
    assert_eq!(arrow.canonical, "Ctrl+Up");

    let page = parse_and_normalize_hotkey("meta + pgDn")
        .expect("pgDn alias should parse")
        .expect("should return Some");
    assert_eq!(page.canonical, "Win+PageDown");

    let plus_word = parse_and_normalize_hotkey("Ctrl + Plus")
        .expect("Plus token should parse")
        .expect("should return Some");
    assert_eq!(plus_word.canonical, "Ctrl+Plus");

    let plus_symbol = parse_and_normalize_hotkey("Ctrl++")
        .expect("trailing ++ representing Plus key should parse")
        .expect("should return Some");
    assert_eq!(plus_symbol.canonical, "Ctrl+Plus");
}

#[test]
fn hotkey_parse_empty_or_whitespace_returns_none() {
    assert_eq!(
        parse_and_normalize_hotkey("").expect("empty is valid disabled"),
        None
    );
    assert_eq!(
        parse_and_normalize_hotkey("   \t  ").expect("whitespace is valid disabled"),
        None
    );
}

#[test]
fn hotkey_parse_rejects_bare_non_function_keys() {
    for bare in ["Z", "a", "5", "Space", "Enter", "Escape", "Tab"] {
        let err = parse_and_normalize_hotkey(bare)
            .expect_err(&format!("bare key {bare:?} must be rejected"));
        assert!(
            matches!(err, CoreError::Validation { .. }),
            "expected Validation error for {bare:?}, got {err:?}"
        );
    }
}

#[test]
fn hotkey_parse_allows_bare_function_keys_and_rejects_out_of_range() {
    let f1 = parse_and_normalize_hotkey("f1")
        .expect("F1 should be allowed without modifiers")
        .expect("Some");
    assert!(f1.modifiers.is_empty());
    assert_eq!(f1.key, "F1");
    assert_eq!(f1.canonical, "F1");

    let f24 = parse_and_normalize_hotkey("  F24 ")
        .expect("F24 should be allowed without modifiers")
        .expect("Some");
    assert_eq!(f24.canonical, "F24");

    assert!(parse_and_normalize_hotkey("F0").is_err());
    assert!(parse_and_normalize_hotkey("F25").is_err());
    assert!(parse_and_normalize_hotkey("F01").is_err());
}

#[test]
fn hotkey_parse_rejects_malformed_and_duplicate_modifiers() {
    for invalid in [
        "Alt+",
        "+Z",
        "Alt++Z",
        "Alt+Alt+Z",
        "Ctrl+Control+A",
        "Win+Meta+Q",
        "Ctrl+Shift",
        "Alt+A+B",
        "Alt+NotARealKey",
        "+",
    ] {
        let err = parse_and_normalize_hotkey(invalid)
            .expect_err(&format!("invalid hotkey {invalid:?} must fail"));
        assert!(
            matches!(err, CoreError::Validation { .. }),
            "expected Validation error for {invalid:?}, got {err:?}"
        );
    }
}

#[test]
fn analyze_hotkeys_config_detects_conflicts_disabled_and_invalid() {
    let defaults = HotkeysConfig::default();
    let default_map = analyze_hotkeys_config(&defaults);
    assert_eq!(default_map.len(), HotkeyAction::ALL.len());
    assert_eq!(HotkeyAction::ALL.len(), 39);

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
        HotkeyAction::WheelOpacityCoarse,
        HotkeyAction::WheelOpacityFine,
        HotkeyAction::WheelSpotlightSizeCoarse,
        HotkeyAction::WheelSpotlightSizeFine,
        HotkeyAction::WheelSpotlightDimCoarse,
        HotkeyAction::WheelSpotlightDimFine,
        HotkeyAction::WheelPaperWarmthCoarse,
        HotkeyAction::WheelPaperWarmthFine,
        HotkeyAction::WheelDimmerLevelCoarse,
        HotkeyAction::WheelDimmerLevelFine,
        HotkeyAction::WheelAcrylicOpacityCoarse,
        HotkeyAction::WheelAcrylicOpacityFine,
    ];

    for action in HotkeyAction::ALL {
        assert!(!action.label_zh().is_empty());
        if default_disabled.contains(&action) {
            assert_eq!(
                default_map.get(&action),
                Some(&HotkeyBindState::Disabled),
                "{action:?} should default to Disabled"
            );
        } else {
            assert!(
                matches!(default_map.get(&action), Some(HotkeyBindState::Bound { .. })),
                "default hotkey for {action:?} should be bound cleanly"
            );
        }
    }

    let cfg = HotkeysConfig {
        toggle_topmost: "shift + alt + z".to_string(),
        batch_untop_all: "Alt+Shift+Z".to_string(),
        toggle_dark: "   ".to_string(),
        toggle_paper: "G".to_string(),
        trigger_spotlight_pulse: "Ctrl+Alt+P".to_string(),
        ..HotkeysConfig::default()
    };

    let analysis = analyze_hotkeys_config(&cfg);
    match &analysis[&HotkeyAction::ToggleTopmost] {
        HotkeyBindState::InternalConflict {
            canonical,
            conflicts_with,
            message,
        } => {
            assert_eq!(canonical, "Alt+Shift+Z");
            assert_eq!(conflicts_with, &vec![HotkeyAction::BatchUntopAll]);
            assert!(!message.is_empty());
        }
        other => panic!("expected InternalConflict for ToggleTopmost, got {other:?}"),
    }

    match &analysis[&HotkeyAction::BatchUntopAll] {
        HotkeyBindState::InternalConflict {
            canonical,
            conflicts_with,
            ..
        } => {
            assert_eq!(canonical, "Alt+Shift+Z");
            assert_eq!(conflicts_with, &vec![HotkeyAction::ToggleTopmost]);
        }
        other => panic!("expected InternalConflict for BatchUntopAll, got {other:?}"),
    }

    assert_eq!(analysis[&HotkeyAction::ToggleDark], HotkeyBindState::Disabled);
    assert!(matches!(
        analysis[&HotkeyAction::TogglePaper],
        HotkeyBindState::Invalid { .. }
    ));
    assert_eq!(
        analysis[&HotkeyAction::TriggerSpotlightPulse],
        HotkeyBindState::Bound {
            canonical: "Ctrl+Alt+P".to_string()
        }
    );

    // Verify normalize_hotkeys_config canonicalizes valid entries in place
    let mut norm_cfg = HotkeysConfig {
        toggle_topmost: " shift + alt + z ".to_string(),
        toggle_dark: "   ".to_string(),
        toggle_spotlight: " alt + f ".to_string(),
        ..HotkeysConfig::default()
    };
    normalize_hotkeys_config(&mut norm_cfg).expect("valid hotkeys should normalize");
    assert_eq!(norm_cfg.toggle_topmost, "Alt+Shift+Z");
    assert_eq!(norm_cfg.toggle_dark, "");
    assert_eq!(norm_cfg.toggle_spotlight, "Alt+F");
}

#[test]
fn normalize_exe_name_handles_paths_casing_and_missing_extension() {
    assert_eq!(normalize_exe_name("mstsc.exe"), "mstsc.exe");
    assert_eq!(normalize_exe_name("MSTSC.EXE"), "mstsc.exe");
    assert_eq!(
        normalize_exe_name(r"C:\Windows\System32\notepad.exe"),
        "notepad.exe"
    );
    assert_eq!(normalize_exe_name("/usr/local/bin/Code"), "code.exe");
    assert_eq!(normalize_exe_name("  notepad  "), "notepad.exe");
    assert_eq!(normalize_exe_name(""), "");
    assert_eq!(normalize_exe_name("   "), "");
}

#[test]
fn compiled_rules_switches_between_blacklist_and_whitelist_modes() {
    let mut rules_cfg = AppRulesConfig {
        filter_mode: RuleFilterMode::Blacklist,
        blacklist: vec![
            r"C:\Windows\System32\MSTSC.EXE".to_string(),
            "valorant".to_string(),
        ],
        whitelist: vec!["notepad".to_string(), "Code.exe".to_string()],
        ..AppRulesConfig::default()
    };

    let compiled_black = CompiledAppRules::compile(&rules_cfg).expect("blacklist should compile");
    assert!(!compiled_black.is_process_allowed("mstsc.exe"));
    assert!(!compiled_black.is_process_allowed("MSTSC"));
    assert!(!compiled_black.is_process_allowed(r"D:\Games\valorant.exe"));
    assert!(compiled_black.is_process_allowed("notepad.exe"));
    assert!(compiled_black.is_process_allowed("firefox.exe"));

    rules_cfg.filter_mode = RuleFilterMode::Whitelist;
    let compiled_white = CompiledAppRules::compile(&rules_cfg).expect("whitelist should compile");
    assert!(compiled_white.is_process_allowed("notepad.exe"));
    assert!(compiled_white.is_process_allowed(r"C:\Users\dev\Code.EXE"));
    assert!(!compiled_white.is_process_allowed("firefox.exe"));
    assert!(!compiled_white.is_process_allowed("mstsc.exe"));
    assert!(!compiled_white.is_process_allowed(""));
}

#[test]
fn compiled_rules_matches_saved_profile_with_class_glob_and_title_regex() {
    let cfg = AppRulesConfig {
        filter_mode: RuleFilterMode::Blacklist,
        blacklist: vec![],
        whitelist: vec![],
        saved_profiles: vec![
            SavedAppProfile {
                id: "disabled-first".to_string(),
                enabled: false,
                exe_name: "chrome.exe".to_string(),
                class_pattern: None,
                title_regex: None,
                topmost: Some(true),
                ..SavedAppProfile::default()
            },
            SavedAppProfile {
                id: "chrome-docs".to_string(),
                enabled: true,
                exe_name: "CHROME".to_string(),
                class_pattern: Some("Chrome_WidgetWin_*".to_string()),
                title_regex: Some(r"(?i)docs\s*-\s*google chrome$".to_string()),
                topmost: Some(true),
                opacity_percent: Some(85),
                ..SavedAppProfile::default()
            },
            SavedAppProfile {
                id: "notepad-exact-class".to_string(),
                enabled: true,
                exe_name: "notepad.exe".to_string(),
                class_pattern: Some("Notepad".to_string()),
                title_regex: None,
                shader_effects: WindowShaderEffects {
                    smart_dark: true,
                    ..WindowShaderEffects::default()
                },
                ..SavedAppProfile::default()
            },
        ],
        ..AppRulesConfig::default()
    };

    let compiled = CompiledAppRules::compile(&cfg).expect("profiles should compile");

    let matched_chrome = compiled.match_saved_profile(&WindowMatchTarget {
        exe_name: r"C:\Program Files\Google\Chrome\Application\chrome.exe",
        class_name: "chrome_widgetwin_1",
        title: "Rust Docs - Google Chrome",
    });
    assert_eq!(matched_chrome.map(|p| p.id.as_str()), Some("chrome-docs"));

    let missed_chrome_title = compiled.match_saved_profile(&WindowMatchTarget {
        exe_name: "chrome.exe",
        class_name: "Chrome_WidgetWin_1",
        title: "New Tab",
    });
    assert!(missed_chrome_title.is_none());

    let matched_notepad = compiled.match_saved_profile(&WindowMatchTarget {
        exe_name: "notepad.exe",
        class_name: "  notepad  ",
        title: "notes.txt",
    });
    assert_eq!(
        matched_notepad.map(|p| p.id.as_str()),
        Some("notepad-exact-class")
    );

    let missed_notepad_class = compiled.match_saved_profile(&WindowMatchTarget {
        exe_name: "notepad.exe",
        class_name: "NotepadDialog",
        title: "notes.txt",
    });
    assert!(missed_notepad_class.is_none());
}

#[test]
fn compiled_rules_silences_profiles_for_blacklisted_apps_and_validates_regex() {
    let cfg = AppRulesConfig {
        filter_mode: RuleFilterMode::Blacklist,
        blacklist: vec!["mstsc.exe".to_string()],
        whitelist: vec![],
        saved_profiles: vec![SavedAppProfile {
            id: "mstsc-profile".to_string(),
            enabled: true,
            exe_name: "mstsc.exe".to_string(),
            topmost: Some(true),
            ..SavedAppProfile::default()
        }],
        ..AppRulesConfig::default()
    };
    let compiled = CompiledAppRules::compile(&cfg).expect("compile should succeed");
    let matched = compiled.match_saved_profile(&WindowMatchTarget {
        exe_name: "MSTSC.EXE",
        class_name: "TscShellContainerClass",
        title: "Remote Desktop",
    });
    assert!(
        matched.is_none(),
        "blacklisted application must strictly silence saved profiles"
    );

    let bad_regex_cfg = AppRulesConfig {
        saved_profiles: vec![SavedAppProfile {
            id: "bad-regex".to_string(),
            enabled: true,
            exe_name: "notepad.exe".to_string(),
            title_regex: Some("[unclosed".to_string()),
            ..SavedAppProfile::default()
        }],
        ..AppRulesConfig::default()
    };
    let err = CompiledAppRules::compile(&bad_regex_cfg).expect_err("invalid regex must fail");
    assert!(matches!(err, CoreError::Validation { .. }));
}

#[test]
fn rect_i32_geometry_contains_point_and_intersection() {
    let a = RectI32::new(10, 20, 110, 70);
    assert_eq!(a.width(), 100);
    assert_eq!(a.height(), 50);
    assert_eq!(a.area(), 5000);
    assert!(a.contains_point(10, 20));
    assert!(a.contains_point(109, 69));
    assert!(!a.contains_point(110, 69));
    assert!(!a.contains_point(109, 70));
    assert!(!a.contains_point(9, 20));

    let inverted = RectI32::new(100, 100, 50, 20);
    assert_eq!(inverted.width(), 0);
    assert_eq!(inverted.height(), 0);
    assert_eq!(inverted.area(), 0);

    let b = RectI32::new(60, 40, 200, 100);
    assert_eq!(a.intersect(&b), Some(RectI32::new(60, 40, 110, 70)));

    // Touching only at border is empty intersection
    let touching = RectI32::new(110, 20, 200, 70);
    assert_eq!(a.intersect(&touching), None);

    // Completely disjoint
    let disjoint = RectI32::new(300, 300, 400, 400);
    assert_eq!(a.intersect(&disjoint), None);
}

#[test]
fn recovery_ledger_record_first_touch_is_strictly_idempotent() {
    let mut ledger = RecoveryLedger::default();
    assert_eq!(ledger.schema_version, 1);

    let first = OriginalWindowSnapshot {
        hwnd: 0x12345,
        pid: 4200,
        exe_name: "notepad.exe".to_string(),
        had_topmost: false,
        had_layered: true,
        had_transparent: false,
        had_toolwindow: Some(false),
        had_appwindow: Some(true),
        initial_alpha: 240,
        saved_rect: None,
        taskbar_removed: false,
    };
    assert!(ledger.record_first_touch(first.clone()));
    assert!(ledger.updated_at_epoch_ms > 0);

    let second_mutation = OriginalWindowSnapshot {
        hwnd: 0x12345,
        pid: 9999,
        exe_name: "hijacked.exe".to_string(),
        had_topmost: true,
        had_layered: false,
        had_transparent: true,
        had_toolwindow: Some(true),
        had_appwindow: Some(false),
        initial_alpha: 120,
        saved_rect: Some(RectI32::new(0, 0, 100, 100)),
        taskbar_removed: true,
    };
    assert!(
        !ledger.record_first_touch(second_mutation),
        "second touch on same hwnd must be ignored to preserve original state"
    );

    assert_eq!(ledger.entries.len(), 1);
    assert_eq!(ledger.get_hwnd(0x12345), Some(&first));
}

#[test]
fn recovery_ledger_pip_placement_and_removal_lifecycle() {
    let mut ledger = RecoveryLedger::default();
    let snap = OriginalWindowSnapshot {
        hwnd: 777,
        pid: 1001,
        exe_name: "calc.exe".to_string(),
        had_topmost: false,
        had_layered: false,
        had_transparent: false,
        had_toolwindow: Some(false),
        had_appwindow: Some(false),
        initial_alpha: 255,
        saved_rect: None,
        taskbar_removed: false,
    };
    assert!(ledger.record_first_touch(snap));

    let rect1 = RectI32::new(100, 100, 500, 400);
    let rect2 = RectI32::new(200, 200, 600, 500);
    assert!(ledger.record_pip_placement_if_unset(777, rect1, false));
    assert!(
        ledger.record_pip_placement_if_unset(777, rect2, true),
        "taskbar_removed must upgrade from false to true even when saved_rect is already set"
    );
    assert!(
        !ledger.record_pip_placement_if_unset(777, rect2, false),
        "saved_rect must not be overwritten once set"
    );
    assert!(!ledger.record_pip_placement_if_unset(999, rect1, true));

    let entry = ledger.get_hwnd(777).expect("entry exists");
    assert_eq!(entry.saved_rect, Some(rect1));
    assert!(entry.taskbar_removed);

    assert!(ledger.set_pip_placement(777, Some(rect1), false));
    let entry_reconciled = ledger.get_hwnd(777).expect("entry exists");
    assert_eq!(entry_reconciled.saved_rect, Some(rect1));
    assert!(!entry_reconciled.taskbar_removed);

    assert!(ledger.clear_pip_placement(777));
    let entry_after = ledger.get_hwnd(777).expect("entry still exists");
    assert_eq!(entry_after.saved_rect, None);
    assert!(!entry_after.taskbar_removed);

    let removed = ledger.remove_hwnd(777).expect("removed snapshot");
    assert_eq!(removed.hwnd, 777);
    assert!(ledger.get_hwnd(777).is_none());

    ledger.record_first_touch(removed);
    ledger.clear();
    assert!(ledger.entries.is_empty());
}

#[test]
fn recovery_ledger_store_atomic_roundtrip_and_corrupt_recovery() {
    let temp = TempDirGuard::new("ledger_store");
    let ledger_path = temp.path().join("recovery_ledger.json");
    let store = RecoveryLedgerStore::new(&ledger_path);

    // Missing file yields empty ledger
    let initial = store.load_or_empty().expect("missing file -> empty");
    assert!(initial.entries.is_empty());
    assert_eq!(initial.schema_version, 1);

    // Atomic save + roundtrip
    let mut ledger = RecoveryLedger::default();
    ledger.record_first_touch(OriginalWindowSnapshot {
        hwnd: 987654,
        pid: 2048,
        exe_name: "code.exe".to_string(),
        had_topmost: false,
        had_layered: true,
        had_transparent: false,
        had_toolwindow: Some(true),
        had_appwindow: Some(false),
        initial_alpha: 200,
        saved_rect: Some(RectI32::new(0, 0, 1280, 720)),
        taskbar_removed: true,
    });
    store.save(&ledger).expect("atomic save should succeed");

    // Ensure no leftover .tmp files
    let leftover_tmp = fs::read_dir(temp.path())
        .expect("read temp dir")
        .filter_map(Result::ok)
        .any(|e| e.file_name().to_string_lossy().contains(".tmp."));
    assert!(!leftover_tmp, "no temporary files should remain after save");

    let loaded = store.load_or_empty().expect("load saved ledger");
    assert_eq!(loaded, ledger);

    // Corrupt file gets backed up and returns empty ledger
    fs::write(&ledger_path, "{corrupt json!!!").expect("write corrupt ledger");
    let recovered = store
        .load_or_empty()
        .expect("corrupt ledger should recover to empty");
    assert!(recovered.entries.is_empty());

    let has_backup = fs::read_dir(temp.path())
        .expect("read temp dir")
        .filter_map(Result::ok)
        .any(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with("recovery_ledger.corrupt.")
        });
    assert!(has_backup, "corrupt ledger file must be backed up");

    // clear_on_disk writes empty ledger cleanly
    store.save(&ledger).expect("save again");
    store.clear_on_disk().expect("clear on disk");
    let cleared = store.load_or_empty().expect("load cleared ledger");
    assert!(cleared.entries.is_empty());

    // Legacy v1 ledger JSON missing hadToolwindow / hadAppwindow must remain deserializable
    let legacy_json = r#"{
        "schemaVersion": 1,
        "updatedAtEpochMs": 1700000000000,
        "entries": [{
            "hwnd": 4242,
            "pid": 1234,
            "exeName": "legacy.exe",
            "hadTopmost": false,
            "hadLayered": false,
            "hadTransparent": false,
            "initialAlpha": 255,
            "savedRect": { "left": 10, "top": 20, "right": 310, "bottom": 220 },
            "taskbarRemoved": true
        }]
    }"#;
    fs::write(&ledger_path, legacy_json).expect("write legacy ledger");
    let legacy_loaded = store
        .load_or_empty()
        .expect("legacy ledger must load cleanly");
    assert_eq!(legacy_loaded.entries.len(), 1);
    assert_eq!(legacy_loaded.entries[0].had_toolwindow, None);
    assert_eq!(legacy_loaded.entries[0].had_appwindow, None);
    assert!(legacy_loaded.entries[0].taskbar_removed);
}

#[test]
fn protocol_hwnd_id_json_serialization_and_conversions() {
    let hwnd = HwndId::from_raw(0x0014_07A2);
    assert_eq!(hwnd.raw(), 0x0014_07A2);
    assert_eq!(hwnd.as_i64(), 0x0014_07A2_i64);
    assert_eq!(HwndId::from_i64(0x0014_07A2_i64), hwnd);

    let serialized = serde_json::to_string(&hwnd).expect("serialize HwndId");
    assert_eq!(serialized, "1312674");
    let deserialized: HwndId = serde_json::from_str(&serialized).expect("deserialize HwndId");
    assert_eq!(deserialized, hwnd);
}

#[test]
fn protocol_ipc_error_conversion_and_cross_layer_types() {
    let val_err = CoreError::Validation {
        field: "topmost.borderColor",
        message: "边框颜色格式无效".to_string(),
    };
    let ipc_val = IpcError::from(val_err);
    assert_eq!(ipc_val.code, "VALIDATION_ERROR");
    assert!(ipc_val.message.contains("边框颜色格式无效"));
    assert!(!ipc_val.trace_id.is_empty());
    assert_eq!(
        ipc_val.details,
        Some(json!({ "field": "topmost.borderColor" }))
    );

    let ipc_json = serde_json::to_value(&ipc_val).expect("serialize IpcError");
    assert_eq!(ipc_json["code"], "VALIDATION_ERROR");
    assert!(ipc_json["traceId"].is_string());

    let io_err = IpcError::from(CoreError::Io(std::io::Error::new(
        std::io::ErrorKind::NotFound,
        "missing",
    )));
    assert_eq!(io_err.code, "IO_ERROR");
    assert!(!io_err.message.is_empty());

    let cfg = AppConfig::default();
    let hotkey_statuses = analyze_hotkeys_config(&cfg.hotkeys);
    let patch_res = PatchConfigResult {
        config: cfg.clone(),
        hotkey_statuses: hotkey_statuses.clone(),
        warnings: Vec::new(),
    };
    let patch_val = serde_json::to_value(&patch_res).expect("serialize PatchConfigResult");
    assert!(patch_val["hotkeyStatuses"]["toggleTopmost"]["status"] == "bound");

    let status = RuntimeStatus {
        is_elevated: true,
        is_portable: false,
        managed_window_count: 3,
        topmost_window_count: 1,
        pip_window_count: 1,
        anchor_count: 2,
        filter_overlay_count: 1,
        hotkey_statuses,
        gpu: Some(GpuAdapterInfo {
            name: "RTX Test GPU".to_string(),
            vendor_id: 0x10DE,
            device_id: 0x2684,
            dedicated_video_memory_mb: 16384,
            wgc_supported: true,
            d3d11_supported: true,
        }),
    };
    let status_val = serde_json::to_value(&status).expect("serialize RuntimeStatus");
    assert_eq!(status_val["isElevated"], true);
    assert_eq!(status_val["managedWindowCount"], 3);
    assert_eq!(status_val["gpu"]["dedicatedVideoMemoryMb"], 16384);

    let app_info = RunningAppInfo {
        hwnd: HwndId::from_raw(42),
        pid: 1234,
        exe_name: "notepad.exe".to_string(),
        class_name: "Notepad".to_string(),
        title: "Untitled - Notepad".to_string(),
        icon_data_url: Some("data:image/png;base64,AAAA".to_string()),
        active_profile_snapshot: Some(ManagedWindowProfileSnapshot {
            topmost: true,
            opacity_percent: Some(80),
            click_through: false,
            shader_effects: WindowShaderEffects {
                smart_dark: true,
                paper_tint: true,
                ..WindowShaderEffects::default()
            },
            acrylic_mode: false,
            spotlight_enabled: true,
            pip_crop_norm: None,
        }),
    };
    let app_val = serde_json::to_value(&app_info).expect("serialize RunningAppInfo");
    assert_eq!(app_val["hwnd"], 42);
    assert_eq!(app_val["iconDataUrl"], "data:image/png;base64,AAAA");
    assert_eq!(
        app_val["activeProfileSnapshot"]["shaderEffects"]["paperTint"],
        true
    );
    assert_eq!(app_val["activeProfileSnapshot"]["acrylicMode"], false);
    assert_eq!(app_val["activeProfileSnapshot"]["spotlightEnabled"], true);

    let legacy_stats: KernelStats = serde_json::from_str(r#"{"managedWindowCount":2}"#)
        .expect("KernelStats missing spotlight fields should deserialize");
    assert!(!legacy_stats.spotlight_active);
    assert_eq!(legacy_stats.spotlight_count, 0);

    let mutations = [
        OverlayConfigMutation::SetPipHideOriginal(true),
        OverlayConfigMutation::SetSpotlightCircleRadius(180),
        OverlayConfigMutation::SetSpotlightDimOpacity(70),
        OverlayConfigMutation::SetSpotlightScope(SpotlightScope::Desktop),
        OverlayConfigMutation::SetSpotlightShape(SpotlightShape::ReadingRuler),
        OverlayConfigMutation::SetPaperWarmth(55),
        OverlayConfigMutation::SetAcrylicOpacity(82),
    ];
    assert_eq!(mutations.len(), 7);

    // Ensure KernelCommand variants construct and format cleanly
    let (stats_tx, _stats_rx) = mpsc::sync_channel::<KernelStats>(1);
    let (quit_tx, _quit_rx) = mpsc::sync_channel::<()>(1);
    let cmds = [
        KernelCommand::UpdateConfig(Arc::new(cfg)),
        KernelCommand::ActOnForeground(ForegroundAction::TogglePaper),
        KernelCommand::ActOnForeground(ForegroundAction::ToggleDesktopSpotlight),
        KernelCommand::ActOnWindow {
            hwnd: HwndId::from_raw(42),
            action: WindowAction::ToggleWindowFilter(WindowFilterToggleKind::PaperTint),
        },
        KernelCommand::ActOnWindow {
            hwnd: HwndId::from_raw(42),
            action: WindowAction::SetSpotlight(true),
        },
        KernelCommand::RunBatchMacro(BatchMacroAction::ToggleAutoDimInactive),
        KernelCommand::UntopAllWindows,
        KernelCommand::RestoreAllWindows(None),
        KernelCommand::QueryRuntimeStats(stats_tx),
        KernelCommand::Shutdown(quit_tx),
    ];
    assert_eq!(cmds.len(), 10);
    assert!(!format!("{:?}", cmds[0]).is_empty());

    let legacy_hotkey: HotkeyAction =
        serde_json::from_str("\"toggleGlass\"").expect("legacy toggleGlass action deserializes");
    assert_eq!(legacy_hotkey, HotkeyAction::TogglePaper);
}

#[test]
fn modifier_only_shortcuts_allowed_for_wheel_actions_and_rejected_for_standard_toggles() {
    let parsed_pair = lumapane_core::parse_and_normalize_hotkey_for_action(
        HotkeyAction::WheelOpacityCoarse,
        "Shift + Alt",
    )
    .expect("wheel action should accept modifier-only chord")
    .expect("non-empty wheel shortcut");
    assert_eq!(parsed_pair.canonical, "Alt+Shift");
    assert!(parsed_pair.is_modifier_only());
    assert!(parsed_pair.modifiers.alt && parsed_pair.modifiers.shift);

    let parsed_single = lumapane_core::parse_and_normalize_hotkey_for_action(
        HotkeyAction::WheelOpacityFine,
        "Alt",
    )
    .expect("wheel action should accept single modifier")
    .expect("non-empty single modifier");
    assert_eq!(parsed_single.canonical, "Alt");
    assert!(parsed_single.is_modifier_only());

    let rejected_toggle = lumapane_core::parse_and_normalize_hotkey_for_action(
        HotkeyAction::ToggleTopmost,
        "Alt+Shift",
    );
    assert!(
        rejected_toggle.is_err(),
        "standard toggle actions must still require a non-modifier primary key"
    );

    let mut cfg = HotkeysConfig {
        wheel_opacity_coarse: "shift+alt".to_string(),
        wheel_opacity_fine: "Ctrl+Alt".to_string(),
        wheel_paper_warmth_coarse: "Alt+Shift".to_string(),
        ..HotkeysConfig::default()
    };
    let analysis = analyze_hotkeys_config(&cfg);
    assert_eq!(
        analysis[&HotkeyAction::WheelOpacityFine],
        HotkeyBindState::Bound {
            canonical: "Ctrl+Alt".to_string()
        }
    );
    assert!(matches!(
        analysis[&HotkeyAction::WheelOpacityCoarse],
        HotkeyBindState::InternalConflict { .. }
    ));
    assert!(matches!(
        analysis[&HotkeyAction::WheelPaperWarmthCoarse],
        HotkeyBindState::InternalConflict { .. }
    ));

    normalize_hotkeys_config(&mut cfg).expect("normalize modifier-only wheel bindings");
    assert_eq!(cfg.wheel_opacity_coarse, "Alt+Shift");
    assert_eq!(cfg.wheel_opacity_fine, "Ctrl+Alt");
}
