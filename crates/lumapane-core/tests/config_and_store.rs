use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use lumapane_core::{
    parse_hex_rgb, resolve_data_paths, AnchorDockPreference, AnchorMouseAction,
    AnchorTitleDisplayMode, AppConfig, ConfigStore, CoreError, NormalizedCropRect, RuleFilterMode,
    SavedAppProfile, ToolbarButtonId, ToolbarButtonItem, ToolbarTheme, ToolbarTriggerMode,
    CURRENT_SCHEMA_VERSION,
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
            "lumapane_core_test_{prefix}_{}_{}_{}",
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
fn empty_json_object_deserializes_to_full_v1_defaults() {
    let mut cfg: AppConfig = serde_json::from_str("{}").expect("empty object should deserialize");
    cfg.validate_and_clamp().expect("defaults should validate");

    assert_eq!(cfg.schema_version, CURRENT_SCHEMA_VERSION);
    assert_eq!(cfg.schema_version, 1);

    assert!(!cfg.general.launch_at_startup);
    assert!(!cfg.general.run_as_admin);
    assert!(cfg.general.pause_in_fullscreen);
    assert_eq!(cfg.general.language, "zh-CN");

    assert!(cfg.hover_toolbar.enabled);
    assert_eq!(cfg.hover_toolbar.trigger_mode, ToolbarTriggerMode::TopEdgeClick);
    assert_eq!(cfg.hover_toolbar.hover_delay_ms, 180);
    assert_eq!(cfg.hover_toolbar.theme, ToolbarTheme::Dark);
    let expected_buttons = vec![
        ToolbarButtonItem { id: ToolbarButtonId::Pip, visible: true },
        ToolbarButtonItem { id: ToolbarButtonId::Dark, visible: true },
        ToolbarButtonItem { id: ToolbarButtonId::Topmost, visible: true },
        ToolbarButtonItem { id: ToolbarButtonId::Anchor, visible: true },
        ToolbarButtonItem { id: ToolbarButtonId::Glass, visible: true },
        ToolbarButtonItem { id: ToolbarButtonId::Opacity, visible: true },
    ];
    assert_eq!(cfg.hover_toolbar.buttons, expected_buttons);

    assert!(cfg.topmost.border_enabled);
    assert_eq!(cfg.topmost.border_color, "#3B82F6");
    assert_eq!(cfg.topmost.border_width, 2);
    assert!((cfg.topmost.border_opacity - 0.9).abs() < f32::EPSILON);
    assert!(cfg.topmost.adapt_rounded_corners);
    assert!(cfg.topmost.pause_when_maximized);

    assert_eq!(cfg.opacity.default_opacity_percent, 75);
    assert!(!cfg.opacity.restore_on_mouse_hover);
    assert_eq!(cfg.opacity.hover_fade_duration_ms, 150);

    assert!(cfg.pip.hide_original_window);
    assert!((cfg.pip.hover_zoom_scale - 1.5).abs() < f32::EPSILON);
    assert!(!cfg.pip.magnifier_enabled);
    assert_eq!(cfg.pip.magnifier_size_px, 180);
    assert!((cfg.pip.magnifier_zoom - 2.5).abs() < f32::EPSILON);
    assert!(cfg.pip.smart_drag_enabled);
    assert!(!cfg.pip.auto_move_avoid_content);

    assert!(!cfg.anchors.auto_enabled);
    assert_eq!(cfg.anchors.dock_preference, AnchorDockPreference::MinMovement);
    assert!(cfg.anchors.scale_by_z_order);
    assert!(cfg.anchors.highlight_ring_mru);
    assert!(cfg.anchors.fade_by_z_order);
    assert_eq!(
        cfg.anchors.title_display_mode,
        AnchorTitleDisplayMode::MultiWindowOnly
    );
    assert_eq!(cfg.anchors.max_count, 6);
    assert_eq!(cfg.anchors.right_click_action, AnchorMouseAction::Minimize);
    assert_eq!(cfg.anchors.middle_click_action, AnchorMouseAction::Close);
    assert!(!cfg.anchors.auto_move_avoid_content);

    assert!(cfg.filters.dark_auto_exempt_native_dark);
    assert!(cfg.filters.dark_smart_preserve_images);
    assert!((cfg.filters.glass_blur_radius - 18.0).abs() < f32::EPSILON);
    assert!((cfg.filters.glass_bg_opacity - 0.45).abs() < f32::EPSILON);
    assert!((cfg.filters.glass_text_opacity - 1.0).abs() < f32::EPSILON);
    assert!((cfg.filters.glass_image_opacity - 0.95).abs() < f32::EPSILON);

    assert_eq!(cfg.hotkeys.toggle_topmost, "Alt+Z");
    assert_eq!(cfg.hotkeys.toggle_opacity, "Alt+A");
    assert_eq!(cfg.hotkeys.toggle_click_through, "Alt+X");
    assert_eq!(cfg.hotkeys.toggle_pip, "Alt+Q");
    assert_eq!(cfg.hotkeys.toggle_pip_interact, "Alt+Shift+Q");
    assert_eq!(cfg.hotkeys.start_pip_crop, "Alt+C");
    assert_eq!(cfg.hotkeys.toggle_dark, "Alt+W");
    assert_eq!(cfg.hotkeys.toggle_glass, "Alt+G");
    assert_eq!(cfg.hotkeys.toggle_anchor, "Alt+S");
    assert_eq!(cfg.hotkeys.batch_shrink_all, "Alt+Shift+S");
    assert_eq!(cfg.hotkeys.batch_minimize_all_pip, "Alt+Shift+M");
    assert_eq!(cfg.hotkeys.batch_exit_all_pip, "Alt+Shift+E");
    assert_eq!(cfg.hotkeys.batch_untop_all, "Alt+Shift+Z");
    assert_eq!(cfg.hotkeys.batch_toggle_anchors, "Alt+Shift+A");

    assert_eq!(cfg.app_rules.filter_mode, RuleFilterMode::Blacklist);
    assert_eq!(
        cfg.app_rules.blacklist,
        vec!["cs2.exe", "valorant.exe", "mstsc.exe"]
    );
    assert!(cfg.app_rules.whitelist.is_empty());
    assert!(cfg.app_rules.saved_profiles.is_empty());
}

#[test]
fn app_config_serializes_with_camel_case_field_and_enum_names() {
    let val = serde_json::to_value(AppConfig::default()).expect("serialize default config");

    assert_eq!(val["schemaVersion"], 1);
    assert_eq!(val["hoverToolbar"]["triggerMode"], "topEdgeClick");
    assert_eq!(val["hoverToolbar"]["theme"], "dark");
    assert_eq!(val["hoverToolbar"]["buttons"][0]["id"], "pip");
    assert_eq!(val["topmost"]["borderColor"], "#3B82F6");
    assert_eq!(val["opacity"]["defaultOpacityPercent"], 75);
    assert_eq!(val["anchors"]["dockPreference"], "minMovement");
    assert_eq!(val["anchors"]["titleDisplayMode"], "multiWindowOnly");
    assert_eq!(val["anchors"]["rightClickAction"], "minimize");
    assert_eq!(val["anchors"]["middleClickAction"], "close");
    assert_eq!(val["appRules"]["filterMode"], "blacklist");
}

#[test]
fn validate_and_clamp_enforces_numeric_bounds_and_safety_floors() {
    let mut cfg = AppConfig::default();
    cfg.hover_toolbar.hover_delay_ms = 5000;
    cfg.topmost.border_width = 25;
    cfg.topmost.border_opacity = 0.01;
    cfg.opacity.default_opacity_percent = 3;
    cfg.opacity.hover_fade_duration_ms = 5000;
    cfg.pip.hover_zoom_scale = 9.0;
    cfg.pip.magnifier_size_px = 10;
    cfg.pip.magnifier_zoom = 0.5;
    cfg.anchors.max_count = 99;
    cfg.filters.glass_blur_radius = 100.0;
    cfg.filters.glass_bg_opacity = 0.0;
    cfg.filters.glass_text_opacity = 0.0;
    cfg.filters.glass_image_opacity = 0.0;
    cfg.app_rules.saved_profiles.push(SavedAppProfile {
        id: "p1".to_string(),
        enabled: true,
        exe_name: "notepad.exe".to_string(),
        class_pattern: None,
        title_regex: Some("^Untitled".to_string()),
        topmost: Some(true),
        opacity_percent: Some(2),
        click_through: Some(false),
        dark_mode: None,
        glass_mode: None,
        pip_crop_norm: Some(NormalizedCropRect {
            x: 0.98,
            y: -0.2,
            width: 0.01,
            height: 2.0,
        }),
    });

    cfg.validate_and_clamp().expect("clamping should succeed");

    assert_eq!(cfg.hover_toolbar.hover_delay_ms, 2000);
    assert_eq!(cfg.topmost.border_width, 8);
    assert!((cfg.topmost.border_opacity - 0.1).abs() < f32::EPSILON);
    assert_eq!(cfg.opacity.default_opacity_percent, 10);
    assert_eq!(cfg.opacity.hover_fade_duration_ms, 1000);
    assert!((cfg.pip.hover_zoom_scale - 3.0).abs() < f32::EPSILON);
    assert_eq!(cfg.pip.magnifier_size_px, 100);
    assert!((cfg.pip.magnifier_zoom - 1.5).abs() < f32::EPSILON);
    assert_eq!(cfg.anchors.max_count, 20);
    assert!((cfg.filters.glass_blur_radius - 48.0).abs() < f32::EPSILON);
    assert!((cfg.filters.glass_bg_opacity - 0.05).abs() < f32::EPSILON);
    assert!((cfg.filters.glass_text_opacity - 0.2).abs() < f32::EPSILON);
    assert!((cfg.filters.glass_image_opacity - 0.1).abs() < f32::EPSILON);

    let profile = &cfg.app_rules.saved_profiles[0];
    assert_eq!(profile.opacity_percent, Some(10));
    let crop = profile.pip_crop_norm.as_ref().expect("crop rect present");
    assert!((0.0..=1.0).contains(&crop.x));
    assert!((0.0..=1.0).contains(&crop.y));
    assert!(crop.width >= 0.05);
    assert!(crop.height >= 0.05);
    assert!(crop.x + crop.width <= 1.0 + 1e-5);
    assert!(crop.y + crop.height <= 1.0 + 1e-5);

    // Lower bound checks on other direction
    cfg.topmost.border_width = 0;
    cfg.opacity.default_opacity_percent = 150;
    cfg.anchors.max_count = 0;
    cfg.validate_and_clamp().expect("second clamp succeeds");
    assert_eq!(cfg.topmost.border_width, 1);
    assert_eq!(cfg.opacity.default_opacity_percent, 100);
    assert_eq!(cfg.anchors.max_count, 1);
}

#[test]
fn validate_and_clamp_deduplicates_and_completes_toolbar_buttons() {
    let mut cfg = AppConfig::default();
    cfg.hover_toolbar.buttons = vec![
        ToolbarButtonItem { id: ToolbarButtonId::Opacity, visible: false },
        ToolbarButtonItem { id: ToolbarButtonId::Opacity, visible: true },
        ToolbarButtonItem { id: ToolbarButtonId::Dark, visible: true },
    ];

    cfg.validate_and_clamp().expect("buttons should normalize");

    assert_eq!(cfg.hover_toolbar.buttons.len(), 6);
    assert_eq!(
        cfg.hover_toolbar.buttons[0],
        ToolbarButtonItem { id: ToolbarButtonId::Opacity, visible: false }
    );
    assert_eq!(
        cfg.hover_toolbar.buttons[1],
        ToolbarButtonItem { id: ToolbarButtonId::Dark, visible: true }
    );
    let ids: Vec<ToolbarButtonId> = cfg.hover_toolbar.buttons.iter().map(|b| b.id).collect();
    assert_eq!(
        ids,
        vec![
            ToolbarButtonId::Opacity,
            ToolbarButtonId::Dark,
            ToolbarButtonId::Pip,
            ToolbarButtonId::Topmost,
            ToolbarButtonId::Anchor,
            ToolbarButtonId::Glass,
        ]
    );
}

#[test]
fn border_color_validates_hex_rgb_and_normalizes_uppercase() {
    assert_eq!(parse_hex_rgb("#3b82f6").expect("valid lowercase hex"), (0x3B, 0x82, 0xF6));
    assert_eq!(parse_hex_rgb("#00FF7A").expect("valid uppercase hex"), (0x00, 0xFF, 0x7A));

    let mut cfg = AppConfig::default();
    cfg.topmost.border_color = "#10b981".to_string();
    cfg.validate_and_clamp().expect("lowercase hex should normalize");
    assert_eq!(cfg.topmost.border_color, "#10B981");

    for bad in ["#GGGGGG", "3B82F6", "#FFF", "#1234567", ""] {
        let err = parse_hex_rgb(bad).expect_err("invalid hex should fail");
        match err {
            CoreError::Validation { field, message } => {
                assert_eq!(field, "topmost.borderColor");
                assert!(!message.is_empty());
            }
            other => panic!("expected CoreError::Validation for {bad}, got {other:?}"),
        }
    }
}

#[test]
fn saved_profile_rejects_invalid_title_regex() {
    let mut cfg = AppConfig::default();
    cfg.app_rules.saved_profiles.push(SavedAppProfile {
        id: "bad-regex".to_string(),
        enabled: true,
        exe_name: "code.exe".to_string(),
        class_pattern: None,
        title_regex: Some("[unclosed".to_string()),
        topmost: None,
        opacity_percent: None,
        click_through: None,
        dark_mode: None,
        glass_mode: None,
        pip_crop_norm: None,
    });

    let err = cfg.validate_and_clamp().expect_err("invalid regex should fail");
    assert!(matches!(err, CoreError::Validation { .. }));
}

#[test]
fn apply_json_patch_deep_merges_and_validates_without_mutating_original() {
    let original = AppConfig::default();

    let patched = original
        .apply_json_patch(&json!({
            "topmost": {
                "borderWidth": 12,
                "borderColor": "#10b981"
            },
            "opacity": {
                "defaultOpacityPercent": 4
            },
            "anchors": {
                "dockPreference": "right"
            }
        }))
        .expect("valid deep patch should succeed");

    assert_eq!(patched.topmost.border_width, 8);
    assert_eq!(patched.topmost.border_color, "#10B981");
    assert!(patched.topmost.border_enabled);
    assert!(patched.topmost.adapt_rounded_corners);
    assert_eq!(patched.opacity.default_opacity_percent, 10);
    assert_eq!(patched.anchors.dock_preference, AnchorDockPreference::Right);
    assert_eq!(patched.anchors.max_count, 6);

    // Original must remain untouched
    assert_eq!(original.topmost.border_width, 2);
    assert_eq!(original.topmost.border_color, "#3B82F6");
    assert_eq!(original.opacity.default_opacity_percent, 75);

    // Invalid patch must fail without mutating original
    let err = original
        .apply_json_patch(&json!({
            "topmost": { "borderColor": "#GGGGGG" }
        }))
        .expect_err("invalid color patch must fail");
    assert!(matches!(err, CoreError::Validation { .. }));
    assert_eq!(original.topmost.border_color, "#3B82F6");

    // Non-object patch must fail
    let non_obj_err = original
        .apply_json_patch(&json!(["not", "an", "object"]))
        .expect_err("array patch must fail");
    assert!(matches!(non_obj_err, CoreError::Validation { .. }));
}

#[test]
fn resolve_data_paths_prioritizes_override_over_portable_and_standard() {
    let tmp = TempDirGuard::new("paths_override");
    let exe_dir = tmp.path().join("bin");
    let custom_dir = tmp.path().join("custom_data");
    fs::create_dir_all(&exe_dir).expect("create exe_dir");
    fs::write(exe_dir.join("portable.flag"), "").expect("create portable.flag");

    let paths = resolve_data_paths(
        &exe_dir,
        Some(&custom_dir),
        Some(Path::new("C:\\Users\\Demo\\AppData\\Roaming")),
        Some(Path::new("C:\\Users\\Demo\\AppData\\Local")),
        true,
        Some(Path::new("E:\\Repo\\logs")),
    );

    assert!(!paths.is_portable);
    assert_eq!(paths.data_dir, custom_dir);
    assert_eq!(paths.log_dir, custom_dir.join("logs"));
    assert_eq!(paths.config_file, custom_dir.join("config.json"));
    assert_eq!(paths.ledger_file, custom_dir.join("recovery_ledger.json"));
}

#[test]
fn resolve_data_paths_detects_portable_flag_when_no_override() {
    let tmp = TempDirGuard::new("paths_portable");
    let exe_dir = tmp.path().join("portable_app");
    fs::create_dir_all(&exe_dir).expect("create exe_dir");
    fs::write(exe_dir.join("portable.flag"), "1").expect("create portable.flag");

    let paths = resolve_data_paths(
        &exe_dir,
        None,
        Some(Path::new("C:\\Users\\Demo\\AppData\\Roaming")),
        Some(Path::new("C:\\Users\\Demo\\AppData\\Local")),
        false,
        None,
    );

    assert!(paths.is_portable);
    assert_eq!(paths.data_dir, exe_dir);
    assert_eq!(paths.log_dir, exe_dir.join("logs"));
    assert_eq!(paths.config_file, exe_dir.join("config.json"));
    assert_eq!(paths.ledger_file, exe_dir.join("recovery_ledger.json"));
}

#[test]
fn resolve_data_paths_handles_standard_dev_and_prod_modes() {
    let tmp = TempDirGuard::new("paths_standard");
    let exe_dir = tmp.path().join("installed");
    fs::create_dir_all(&exe_dir).expect("create exe_dir");

    let appdata = tmp.path().join("Roaming");
    let localappdata = tmp.path().join("Local");
    let repo_logs = tmp.path().join("repo_logs");

    let dev_paths = resolve_data_paths(
        &exe_dir,
        None,
        Some(&appdata),
        Some(&localappdata),
        true,
        Some(&repo_logs),
    );
    assert!(!dev_paths.is_portable);
    assert_eq!(dev_paths.data_dir, appdata.join("LumaPane"));
    assert_eq!(dev_paths.log_dir, repo_logs);
    assert_eq!(dev_paths.config_file, appdata.join("LumaPane").join("config.json"));
    assert_eq!(
        dev_paths.ledger_file,
        appdata.join("LumaPane").join("recovery_ledger.json")
    );

    let prod_paths = resolve_data_paths(
        &exe_dir,
        None,
        Some(&appdata),
        Some(&localappdata),
        false,
        Some(&repo_logs),
    );
    assert!(!prod_paths.is_portable);
    assert_eq!(prod_paths.data_dir, appdata.join("LumaPane"));
    assert_eq!(prod_paths.log_dir, localappdata.join("LumaPane").join("logs"));
}

#[test]
fn config_store_creates_default_on_missing_file_and_reloads() {
    let tmp = TempDirGuard::new("store_init");
    let config_path = tmp.path().join("nested").join("config.json");
    let store = ConfigStore::new(&config_path);

    let (cfg, backup) = store.load_or_recover().expect("load_or_recover creates default");
    assert!(backup.is_none());
    assert_eq!(cfg, AppConfig::default());
    assert!(config_path.exists());

    let raw = fs::read_to_string(&config_path).expect("read written config");
    assert!(raw.ends_with('\n'));

    let (reloaded, backup2) = store.load_or_recover().expect("reload succeeds");
    assert!(backup2.is_none());
    assert_eq!(reloaded, cfg);
}

#[test]
fn atomic_save_overwrites_twice_without_leftover_temp_files() {
    let tmp = TempDirGuard::new("store_atomic");
    let dir = tmp.path().join("data");
    let config_path = dir.join("config.json");
    let store = ConfigStore::new(&config_path);

    let mut cfg1 = AppConfig::default();
    cfg1.topmost.border_width = 4;
    store.save(&cfg1).expect("first atomic save");

    let mut cfg2 = AppConfig::default();
    cfg2.topmost.border_width = 7;
    cfg2.opacity.default_opacity_percent = 60;
    store.save(&cfg2).expect("second atomic overwrite");

    let (loaded, backup) = store.load_or_recover().expect("load overwritten config");
    assert!(backup.is_none());
    assert_eq!(loaded.topmost.border_width, 7);
    assert_eq!(loaded.opacity.default_opacity_percent, 60);

    let entries: Vec<String> = fs::read_dir(&dir)
        .expect("read data dir")
        .map(|e| e.expect("dir entry").file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(entries, vec!["config.json".to_string()]);
}

#[test]
fn load_or_recover_backs_up_corrupt_json_and_writes_fresh_default() {
    let tmp = TempDirGuard::new("store_corrupt_syntax");
    let config_path = tmp.path().join("config.json");
    let broken_payload = "{ \"schemaVersion\": 1, broken json";
    fs::write(&config_path, broken_payload).expect("write broken json");

    let store = ConfigStore::new(&config_path);
    let (cfg, backup) = store.load_or_recover().expect("recover corrupt json");

    assert_eq!(cfg, AppConfig::default());
    let backup_path = backup.expect("backup path must be returned");
    assert!(backup_path.exists());
    let backup_name = backup_path
        .file_name()
        .expect("backup filename")
        .to_string_lossy();
    assert!(
        backup_name.starts_with("config.corrupt.") && backup_name.ends_with(".json"),
        "unexpected backup name: {backup_name}"
    );
    assert_eq!(
        fs::read_to_string(&backup_path).expect("read backup"),
        broken_payload
    );

    let (reloaded, second_backup) = store.load_or_recover().expect("fresh config reloads cleanly");
    assert!(second_backup.is_none());
    assert_eq!(reloaded, AppConfig::default());
}

#[test]
fn load_or_recover_backs_up_semantically_invalid_config() {
    let tmp = TempDirGuard::new("store_corrupt_semantic");
    let config_path = tmp.path().join("config.json");
    let bad_semantic = r##"{"topmost":{"borderColor":"#GGGGGG"}}"##;
    fs::write(&config_path, bad_semantic).expect("write invalid semantic json");

    let store = ConfigStore::new(&config_path);
    let (cfg, backup) = store.load_or_recover().expect("recover invalid semantic config");

    assert_eq!(cfg, AppConfig::default());
    let backup_path = backup.expect("backup path must be returned");
    assert_eq!(
        fs::read_to_string(&backup_path).expect("read semantic backup"),
        bad_semantic
    );
}

#[test]
fn export_and_import_json_roundtrip_and_rejects_invalid_import() {
    let tmp = TempDirGuard::new("store_import_export");
    let config_path = tmp.path().join("config.json");
    let store = ConfigStore::new(&config_path);

    let mut initial = AppConfig::default();
    initial.topmost.border_width = 5;
    store.save(&initial).expect("save initial");

    let exported = store.export_json(&initial).expect("export json");
    assert!(exported.contains("\"borderWidth\": 5"));
    assert!(exported.ends_with('\n'));

    let imported = store
        .import_json_str(r##"{"opacity":{"defaultOpacityPercent":5},"topmost":{"borderColor":"#22c55e"}}"##)
        .expect("import valid partial json");
    assert_eq!(imported.opacity.default_opacity_percent, 10);
    assert_eq!(imported.topmost.border_color, "#22C55E");

    let (on_disk, _) = store.load_or_recover().expect("reload imported");
    assert_eq!(on_disk, imported);

    let err = store
        .import_json_str(r##"{"topmost":{"borderColor":"#ZZZZZZ"}}"##)
        .expect_err("invalid import must fail");
    assert!(matches!(err, CoreError::Validation { .. }));

    // Existing valid config on disk must not be corrupted by failed import
    let (still_valid, _) = store.load_or_recover().expect("disk config preserved");
    assert_eq!(still_valid, imported);
}
