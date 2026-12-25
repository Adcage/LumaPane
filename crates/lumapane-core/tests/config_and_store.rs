use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use lumapane_core::{
    parse_hex_rgb, resolve_data_paths, AcrylicTone, AnchorDockPreference, AnchorMouseAction,
    AnchorTitleDisplayMode, AppConfig, ConfigStore, CoreError, NormalizedCropRect, PaperPreset,
    RuleFilterMode, SavedAppProfile, SettingsAccentColor, SettingsThemeMode, SpotlightScope,
    SpotlightShape, ToolbarButtonId, ToolbarButtonItem, ToolbarTheme, ToolbarTriggerMode,
    WindowFilterToggleKind, WindowShaderEffects, ACRYLIC_OPACITY_MAX_PERCENT,
    ACRYLIC_OPACITY_MIN_PERCENT, CURRENT_SCHEMA_VERSION, DEFAULT_CUE_BG_OPACITY, DIMMER_LEVEL_MAX,
    DIMMER_LEVEL_MIN, EINK_CONTRAST_MAX, EINK_CONTRAST_MIN, PAPER_DIM_WHITE_MAX,
    PAPER_DIM_WHITE_MIN, PAPER_SOFT_CONTRAST_MAX, PAPER_SOFT_CONTRAST_MIN, PAPER_WARMTH_MAX,
    PAPER_WARMTH_MIN, SPOTLIGHT_BAND_HEIGHT_MAX_PX, SPOTLIGHT_BAND_HEIGHT_MIN_PX,
    SPOTLIGHT_CIRCLE_RADIUS_MAX_PX, SPOTLIGHT_CIRCLE_RADIUS_MIN_PX,
    SPOTLIGHT_DIM_OPACITY_MAX_PERCENT, SPOTLIGHT_DIM_OPACITY_MIN_PERCENT, SPOTLIGHT_FEATHER_MAX_PX,
    SPOTLIGHT_FEATHER_MIN_PX,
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
    assert!(cfg.general.allow_screen_capture);
    assert_eq!(cfg.general.language, "zh-CN");
    assert_eq!(cfg.general.settings_theme, SettingsThemeMode::System);
    assert_eq!(cfg.general.settings_accent, SettingsAccentColor::Blue);

    assert!(cfg.hover_toolbar.enabled);
    assert_eq!(cfg.hover_toolbar.trigger_mode, ToolbarTriggerMode::TopEdgeClick);
    assert_eq!(cfg.hover_toolbar.hover_delay_ms, 180);
    assert_eq!(cfg.hover_toolbar.theme, ToolbarTheme::System);
    assert_eq!(cfg.hover_toolbar.cue_bg_opacity, DEFAULT_CUE_BG_OPACITY);
    assert_eq!(cfg.hover_toolbar.cue_icon_color, None);
    let expected_buttons = vec![
        ToolbarButtonItem { id: ToolbarButtonId::Pip, visible: true },
        ToolbarButtonItem { id: ToolbarButtonId::Dark, visible: true },
        ToolbarButtonItem { id: ToolbarButtonId::Topmost, visible: true },
        ToolbarButtonItem { id: ToolbarButtonId::Anchor, visible: true },
        ToolbarButtonItem { id: ToolbarButtonId::Spotlight, visible: true },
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

    assert_eq!(
        cfg.filters.quick_shader_preset,
        WindowShaderEffects {
            smart_dark: true,
            monochrome: false,
            paper_tint: false,
            dimmer: false,
        }
    );
    assert!(cfg.filters.dark_auto_exempt_native_dark);
    assert!(cfg.filters.dark_smart_preserve_images);
    assert_eq!(cfg.filters.paper_preset, PaperPreset::Kindle);
    assert_eq!(cfg.filters.paper_warmth, 40);
    assert_eq!(cfg.filters.paper_dim_white, 16);
    assert_eq!(cfg.filters.paper_soft_contrast, 10);
    assert_eq!(cfg.filters.eink_contrast, 112);
    assert_eq!(cfg.filters.dimmer_level, 32);
    assert_eq!(cfg.filters.acrylic_tone, AcrylicTone::FrostedLight);
    assert_eq!(cfg.filters.acrylic_opacity_percent, 78);

    assert_eq!(cfg.spotlight.default_scope, SpotlightScope::Window);
    assert_eq!(cfg.spotlight.default_shape, SpotlightShape::Circle);
    assert_eq!(cfg.spotlight.dim_opacity_percent, 60);
    assert_eq!(cfg.spotlight.circle_radius_px, 150);
    assert_eq!(cfg.spotlight.feather_px, 48);
    assert_eq!(cfg.spotlight.band_height_px, 110);
    assert!(!cfg.spotlight.laser_ring_enabled);
    assert!(!cfg.spotlight.auto_dim_inactive_enabled);

    assert_eq!(cfg.hotkeys.toggle_topmost, "Alt+Z");
    assert_eq!(cfg.hotkeys.toggle_opacity, "Alt+A");
    assert_eq!(cfg.hotkeys.toggle_click_through, "Alt+X");
    assert_eq!(cfg.hotkeys.toggle_pip, "Alt+Q");
    assert_eq!(cfg.hotkeys.toggle_pip_interact, "Alt+Shift+Q");
    assert_eq!(cfg.hotkeys.start_pip_crop, "Alt+C");
    assert_eq!(cfg.hotkeys.toggle_dark, "Alt+W");
    assert_eq!(cfg.hotkeys.toggle_paper, "Alt+G");
    assert_eq!(cfg.hotkeys.toggle_spotlight, "Alt+F");
    assert_eq!(cfg.hotkeys.toggle_desktop_spotlight, "Alt+Shift+G");
    assert_eq!(cfg.hotkeys.trigger_spotlight_pulse, "");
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
    assert_eq!(val["hoverToolbar"]["theme"], "system");
    assert_eq!(val["hoverToolbar"]["cueBgOpacity"], DEFAULT_CUE_BG_OPACITY);
    assert_eq!(val["hoverToolbar"]["cueIconColor"], serde_json::Value::Null);
    assert_eq!(val["hoverToolbar"]["buttons"][0]["id"], "pip");
    assert_eq!(val["hoverToolbar"]["buttons"][4]["id"], "spotlight");
    assert_eq!(val["topmost"]["borderColor"], "#3B82F6");
    assert_eq!(val["opacity"]["defaultOpacityPercent"], 75);
    assert_eq!(val["anchors"]["dockPreference"], "minMovement");
    assert_eq!(val["anchors"]["titleDisplayMode"], "multiWindowOnly");
    assert_eq!(val["anchors"]["rightClickAction"], "minimize");
    assert_eq!(val["anchors"]["middleClickAction"], "close");
    assert_eq!(val["filters"]["quickShaderPreset"]["smartDark"], true);
    assert_eq!(val["filters"]["quickShaderPreset"]["paperTint"], false);
    assert_eq!(val["filters"]["paperPreset"], "kindle");
    assert_eq!(val["filters"]["acrylicTone"], "frostedLight");
    assert_eq!(val["filters"]["acrylicOpacityPercent"], 78);
    assert_eq!(val["spotlight"]["defaultScope"], "window");
    assert_eq!(val["spotlight"]["defaultShape"], "circle");
    assert_eq!(val["spotlight"]["dimOpacityPercent"], 60);
    assert_eq!(val["spotlight"]["circleRadiusPx"], 150);
    assert_eq!(val["hotkeys"]["togglePaper"], "Alt+G");
    assert_eq!(val["hotkeys"]["toggleSpotlight"], "Alt+F");
    assert_eq!(val["hotkeys"]["toggleDesktopSpotlight"], "Alt+Shift+G");
    assert_eq!(val["hotkeys"]["triggerSpotlightPulse"], "");
    assert_eq!(val["appRules"]["filterMode"], "blacklist");
}

#[test]
fn validate_and_clamp_enforces_numeric_bounds_and_safety_floors() {
    let mut cfg = AppConfig::default();
    cfg.hover_toolbar.hover_delay_ms = 5000;
    cfg.hover_toolbar.cue_bg_opacity = 180;
    cfg.hover_toolbar.cue_icon_color = Some("  ".to_string());
    cfg.topmost.border_width = 25;
    cfg.topmost.border_opacity = 0.01;
    cfg.opacity.default_opacity_percent = 1;
    cfg.opacity.coarse_step_percent = 99;
    cfg.opacity.fine_step_percent = 0;
    cfg.opacity.hover_fade_duration_ms = 5000;
    cfg.pip.hover_zoom_scale = 9.0;
    cfg.pip.magnifier_size_px = 10;
    cfg.pip.magnifier_zoom = 0.5;
    cfg.anchors.max_count = 99;
    cfg.filters.paper_warmth = 200;
    cfg.filters.paper_dim_white = 99;
    cfg.filters.paper_soft_contrast = 88;
    cfg.filters.eink_contrast = 250;
    cfg.filters.dimmer_level = 99;
    cfg.filters.acrylic_opacity_percent = 100;
    cfg.spotlight.dim_opacity_percent = 99;
    cfg.spotlight.circle_radius_px = 999;
    cfg.spotlight.feather_px = 999;
    cfg.spotlight.band_height_px = 999;
    cfg.app_rules.saved_profiles.push(SavedAppProfile {
        id: "p1".to_string(),
        enabled: true,
        exe_name: "notepad.exe".to_string(),
        class_pattern: None,
        title_regex: Some("^Untitled".to_string()),
        topmost: Some(true),
        opacity_percent: Some(2),
        click_through: Some(false),
        shader_effects: WindowShaderEffects {
            smart_dark: true,
            paper_tint: true,
            ..WindowShaderEffects::default()
        },
        acrylic_mode: Some(true),
        spotlight_enabled: Some(true),
        pip_crop_norm: Some(NormalizedCropRect {
            x: 0.98,
            y: -0.2,
            width: 0.01,
            height: 2.0,
        }),
    });
    cfg.app_rules.saved_profiles.push(SavedAppProfile {
        id: "p2".to_string(),
        enabled: true,
        exe_name: "code.exe".to_string(),
        shader_effects: WindowShaderEffects {
            smart_dark: true,
            monochrome: true,
            ..WindowShaderEffects::default()
        },
        acrylic_mode: Some(false),
        spotlight_enabled: Some(false),
        ..SavedAppProfile::default()
    });

    cfg.validate_and_clamp().expect("clamping should succeed");

    assert_eq!(cfg.hover_toolbar.hover_delay_ms, 2000);
    assert_eq!(cfg.hover_toolbar.cue_bg_opacity, 100);
    assert_eq!(cfg.hover_toolbar.cue_icon_color, None);
    assert_eq!(cfg.topmost.border_width, 8);
    assert!((cfg.topmost.border_opacity - 0.1).abs() < f32::EPSILON);
    assert_eq!(cfg.opacity.default_opacity_percent, 3);
    assert_eq!(cfg.opacity.coarse_step_percent, 50);
    assert_eq!(cfg.opacity.fine_step_percent, 1);
    assert_eq!(cfg.opacity.hover_fade_duration_ms, 1000);
    assert!((cfg.pip.hover_zoom_scale - 3.0).abs() < f32::EPSILON);
    assert_eq!(cfg.pip.magnifier_size_px, 100);
    assert!((cfg.pip.magnifier_zoom - 1.5).abs() < f32::EPSILON);
    assert_eq!(cfg.anchors.max_count, 20);
    assert_eq!(cfg.filters.paper_warmth, PAPER_WARMTH_MAX);
    assert_eq!(cfg.filters.paper_dim_white, PAPER_DIM_WHITE_MAX);
    assert_eq!(cfg.filters.paper_soft_contrast, PAPER_SOFT_CONTRAST_MAX);
    assert_eq!(cfg.filters.eink_contrast, EINK_CONTRAST_MAX);
    assert_eq!(cfg.filters.dimmer_level, DIMMER_LEVEL_MAX);
    assert_eq!(cfg.filters.acrylic_opacity_percent, ACRYLIC_OPACITY_MAX_PERCENT);
    assert_eq!(cfg.spotlight.dim_opacity_percent, SPOTLIGHT_DIM_OPACITY_MAX_PERCENT);
    assert_eq!(cfg.spotlight.circle_radius_px, SPOTLIGHT_CIRCLE_RADIUS_MAX_PX);
    assert_eq!(cfg.spotlight.feather_px, SPOTLIGHT_FEATHER_MAX_PX);
    assert_eq!(cfg.spotlight.band_height_px, SPOTLIGHT_BAND_HEIGHT_MAX_PX);

    let profile = &cfg.app_rules.saved_profiles[0];
    assert_eq!(profile.opacity_percent, Some(3));
    assert_eq!(
        profile.shader_effects,
        WindowShaderEffects::default(),
        "acrylic_mode == Some(true) must clear shader_effects"
    );
    assert_eq!(profile.acrylic_mode, Some(true));
    assert_eq!(profile.spotlight_enabled, Some(true));

    let profile2 = &cfg.app_rules.saved_profiles[1];
    assert!(profile2.shader_effects.smart_dark);
    assert!(profile2.shader_effects.monochrome);
    assert_eq!(profile2.acrylic_mode, Some(false));
    let crop = profile.pip_crop_norm.as_ref().expect("crop rect present");
    assert!((0.0..=1.0).contains(&crop.x));
    assert!((0.0..=1.0).contains(&crop.y));
    assert!(crop.width >= 0.05);
    assert!(crop.height >= 0.05);
    assert!(crop.x + crop.width <= 1.0 + 1e-5);
    assert!(crop.y + crop.height <= 1.0 + 1e-5);

    // Lower bound checks on other direction + cue icon color validation
    cfg.hover_toolbar.cue_bg_opacity = 0;
    cfg.hover_toolbar.cue_icon_color = Some("#0ea5e9".to_string());
    cfg.topmost.border_width = 0;
    cfg.opacity.default_opacity_percent = 150;
    cfg.anchors.max_count = 0;
    cfg.filters.paper_warmth = 0;
    cfg.filters.paper_dim_white = 0;
    cfg.filters.paper_soft_contrast = 0;
    cfg.filters.eink_contrast = 10;
    cfg.filters.dimmer_level = 0;
    cfg.filters.acrylic_opacity_percent = 1;
    cfg.spotlight.dim_opacity_percent = 1;
    cfg.spotlight.circle_radius_px = 1;
    cfg.spotlight.feather_px = 0;
    cfg.spotlight.band_height_px = 1;
    cfg.validate_and_clamp().expect("second clamp succeeds");
    assert_eq!(cfg.hover_toolbar.cue_bg_opacity, 0);
    assert_eq!(cfg.hover_toolbar.cue_icon_color.as_deref(), Some("#0EA5E9"));
    assert_eq!(cfg.topmost.border_width, 1);
    assert_eq!(cfg.opacity.default_opacity_percent, 100);
    assert_eq!(cfg.anchors.max_count, 1);
    assert_eq!(cfg.filters.paper_warmth, PAPER_WARMTH_MIN);
    assert_eq!(cfg.filters.paper_dim_white, PAPER_DIM_WHITE_MIN);
    assert_eq!(cfg.filters.paper_soft_contrast, PAPER_SOFT_CONTRAST_MIN);
    assert_eq!(cfg.filters.eink_contrast, EINK_CONTRAST_MIN);
    assert_eq!(cfg.filters.dimmer_level, DIMMER_LEVEL_MIN);
    assert_eq!(cfg.filters.acrylic_opacity_percent, ACRYLIC_OPACITY_MIN_PERCENT);
    assert_eq!(cfg.spotlight.dim_opacity_percent, SPOTLIGHT_DIM_OPACITY_MIN_PERCENT);
    assert_eq!(cfg.spotlight.circle_radius_px, SPOTLIGHT_CIRCLE_RADIUS_MIN_PX);
    assert_eq!(cfg.spotlight.feather_px, SPOTLIGHT_FEATHER_MIN_PX);
    assert_eq!(cfg.spotlight.band_height_px, SPOTLIGHT_BAND_HEIGHT_MIN_PX);

    cfg.hover_toolbar.cue_icon_color = Some("not-a-hex".to_string());
    let err = cfg
        .validate_and_clamp()
        .expect_err("invalid cue icon color must be rejected");
    assert!(matches!(
        err,
        CoreError::Validation {
            field: "hoverToolbar.cueIconColor",
            ..
        }
    ));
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
            ToolbarButtonId::Spotlight,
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
        shader_effects: WindowShaderEffects::default(),
        acrylic_mode: None,
        spotlight_enabled: None,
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
                "defaultOpacityPercent": 1,
                "coarseStepPercent": 15,
                "fineStepPercent": 3
            },
            "anchors": {
                "dockPreference": "right"
            },
            "filters": {
                "paperPreset": "amber",
                "paperWarmth": 150,
                "acrylicTone": "warmAmber",
                "acrylicOpacityPercent": 20
            },
            "spotlight": {
                "defaultScope": "desktop",
                "defaultShape": "readingRuler",
                "circleRadiusPx": 500,
                "dimOpacityPercent": 10
            }
        }))
        .expect("valid deep patch should succeed");

    assert_eq!(patched.topmost.border_width, 8);
    assert_eq!(patched.topmost.border_color, "#10B981");
    assert!(patched.topmost.border_enabled);
    assert!(patched.topmost.adapt_rounded_corners);
    assert_eq!(patched.opacity.default_opacity_percent, 3);
    assert_eq!(patched.opacity.coarse_step_percent, 15);
    assert_eq!(patched.opacity.fine_step_percent, 3);
    assert_eq!(patched.anchors.dock_preference, AnchorDockPreference::Right);
    assert_eq!(patched.anchors.max_count, 6);
    assert_eq!(patched.filters.paper_preset, PaperPreset::Amber);
    assert_eq!(patched.filters.paper_warmth, PAPER_WARMTH_MAX);
    assert_eq!(patched.filters.acrylic_tone, AcrylicTone::WarmAmber);
    assert_eq!(patched.filters.acrylic_opacity_percent, ACRYLIC_OPACITY_MIN_PERCENT);

    let liquid_patched = patched
        .apply_json_patch(&json!({
            "filters": {
                "acrylicTone": "liquidGlass"
            }
        }))
        .expect("liquidGlass acrylic tone patch should succeed");
    assert_eq!(liquid_patched.filters.acrylic_tone, AcrylicTone::LiquidGlass);
    assert_eq!(patched.spotlight.default_scope, SpotlightScope::Desktop);
    assert_eq!(patched.spotlight.default_shape, SpotlightShape::ReadingRuler);
    assert_eq!(patched.spotlight.circle_radius_px, SPOTLIGHT_CIRCLE_RADIUS_MAX_PX);
    assert_eq!(patched.spotlight.dim_opacity_percent, SPOTLIGHT_DIM_OPACITY_MIN_PERCENT);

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
        .import_json_str(r##"{"opacity":{"defaultOpacityPercent":1},"topmost":{"borderColor":"#22c55e"}}"##)
        .expect("import valid partial json");
    assert_eq!(imported.opacity.default_opacity_percent, 3);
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

#[test]
fn window_shader_effects_supports_get_set_toggle_and_acrylic_noop() {
    let mut effects = WindowShaderEffects::default();
    assert!(!effects.is_any_active());
    assert!(!effects.get(WindowFilterToggleKind::SmartDark));
    assert!(!effects.get(WindowFilterToggleKind::Acrylic));

    effects.set(WindowFilterToggleKind::PaperTint, true);
    assert!(effects.is_any_active());
    assert!(effects.get(WindowFilterToggleKind::PaperTint));

    assert!(effects.toggle(WindowFilterToggleKind::Monochrome));
    assert!(effects.get(WindowFilterToggleKind::Monochrome));
    assert!(!effects.toggle(WindowFilterToggleKind::Monochrome));
    assert!(!effects.get(WindowFilterToggleKind::Monochrome));

    effects.set(WindowFilterToggleKind::Acrylic, true);
    assert!(!effects.get(WindowFilterToggleKind::Acrylic));
    assert!(!effects.toggle(WindowFilterToggleKind::Acrylic));

    effects.set(WindowFilterToggleKind::Dimmer, true);
    assert!(effects.get(WindowFilterToggleKind::Dimmer));
    effects.set(WindowFilterToggleKind::PaperTint, false);
    effects.set(WindowFilterToggleKind::Dimmer, false);
    assert!(!effects.is_any_active());
}

#[test]
fn legacy_config_migrates_glass_toolbar_button_and_toggle_glass_hotkey() {
    let legacy_json = r#"{
        "schemaVersion": 1,
        "hoverToolbar": {
            "buttons": [
                { "id": "glass", "visible": false },
                { "id": "dark", "visible": true }
            ]
        },
        "filters": {
            "darkAutoExemptNativeDark": false,
            "glassBlurRadius": 24.0,
            "glassBgOpacity": 0.5
        },
        "hotkeys": {
            "toggleGlass": "Ctrl+Alt+G"
        },
        "appRules": {
            "savedProfiles": [
                {
                    "id": "legacy-profile",
                    "enabled": true,
                    "exeName": "notepad.exe",
                    "darkMode": true,
                    "glassMode": true
                }
            ]
        }
    }"#;

    let mut cfg: AppConfig =
        serde_json::from_str(legacy_json).expect("legacy config with glass fields should deserialize");
    cfg.validate_and_clamp()
        .expect("migrated legacy config should validate cleanly");

    assert_eq!(
        cfg.hover_toolbar.buttons[0],
        ToolbarButtonItem {
            id: ToolbarButtonId::Spotlight,
            visible: false
        }
    );
    assert_eq!(
        cfg.hover_toolbar.buttons[1],
        ToolbarButtonItem {
            id: ToolbarButtonId::Dark,
            visible: true
        }
    );
    assert_eq!(cfg.hover_toolbar.buttons.len(), 6);
    assert!(!cfg.filters.dark_auto_exempt_native_dark);
    assert_eq!(cfg.filters.paper_warmth, 40);
    assert_eq!(cfg.spotlight.circle_radius_px, 150);
    assert_eq!(cfg.hotkeys.toggle_paper, "Ctrl+Alt+G");
    assert_eq!(cfg.hotkeys.toggle_spotlight, "Alt+F");
    assert_eq!(cfg.hotkeys.toggle_desktop_spotlight, "Alt+Shift+G");
    assert_eq!(cfg.app_rules.saved_profiles.len(), 1);
    assert_eq!(cfg.app_rules.saved_profiles[0].id, "legacy-profile");
}

#[test]
fn window_state_bundle_registry_normalizes_conflicts_safety_filters_and_dedupes_remembered_apps() {
    use lumapane_core::{
        AcrylicModuleState, ClickThroughModuleState, OpacityModuleState, RememberedAppState,
        TopmostModuleState, WindowStateBundle, WindowStateModuleRegistry, MODULE_ACRYLIC,
        MODULE_CLICK_THROUGH, MODULE_OPACITY, MODULE_SHADER_EFFECTS, MODULE_TOPMOST,
    };

    let mut raw_bundle = WindowStateBundle::new();
    raw_bundle.insert_typed(MODULE_TOPMOST, &TopmostModuleState { enabled: true });
    raw_bundle.insert_typed(MODULE_OPACITY, &OpacityModuleState { percent: 1 });
    raw_bundle.insert_typed(
        MODULE_CLICK_THROUGH,
        &ClickThroughModuleState { enabled: true },
    );
    raw_bundle.insert_typed(
        MODULE_SHADER_EFFECTS,
        &WindowShaderEffects {
            smart_dark: true,
            ..WindowShaderEffects::default()
        },
    );
    raw_bundle.insert_typed(MODULE_ACRYLIC, &AcrylicModuleState { enabled: true });
    raw_bundle
        .modules
        .insert("futureCustomModule".to_string(), json!({ "level": 42 }));

    let reg = WindowStateModuleRegistry::builtin();
    let normalized = reg.normalize_bundle(&raw_bundle);
    assert_eq!(
        normalized
            .get_typed::<OpacityModuleState>(MODULE_OPACITY)
            .map(|o| o.percent),
        Some(3),
        "opacity module should self-clamp floor to 3%"
    );
    assert!(
        normalized.contains(MODULE_ACRYLIC) && !normalized.contains(MODULE_SHADER_EFFECTS),
        "acrylic module must clear conflicting shaderEffects module"
    );
    assert_eq!(
        normalized.modules.get("futureCustomModule"),
        Some(&json!({ "level": 42 })),
        "unknown future module payloads must be preserved verbatim"
    );

    let safe_restore = reg.filter_for_auto_restore(&normalized, true);
    assert!(
        !safe_restore.contains(MODULE_CLICK_THROUGH),
        "clickThrough module must opt out of unsafe automatic restore by default"
    );
    assert!(safe_restore.contains(MODULE_TOPMOST));

    // Verify SavedAppProfile round-trip via WindowStateBundle & RememberedAppState deduplication.
    let profile = SavedAppProfile::from_state_bundle(
        "p-bundle".to_string(),
        "notepad.exe".to_string(),
        true,
        &normalized,
    );
    assert_eq!(profile.topmost, Some(true));
    assert_eq!(profile.opacity_percent, Some(3));
    assert_eq!(profile.acrylic_mode, Some(true));

    let mut cfg = AppConfig::default();
    cfg.app_rules.remembered_apps = vec![
        RememberedAppState {
            exe_name: "NOTEPAD".to_string(),
            display_name: Some("Older".to_string()),
            auto_apply_on_launch: true,
            updated_at_ms: 100,
            state: normalized.clone(),
        },
        RememberedAppState {
            exe_name: r"C:\Windows\notepad.exe".to_string(),
            display_name: Some("Newer".to_string()),
            auto_apply_on_launch: false,
            updated_at_ms: 200,
            state: normalized,
        },
    ];
    cfg.validate_and_clamp().expect("remembered apps normalize");
    assert_eq!(cfg.app_rules.remembered_apps.len(), 1);
    assert_eq!(cfg.app_rules.remembered_apps[0].exe_name, "notepad.exe");
    assert!(!cfg.app_rules.remembered_apps[0].auto_apply_on_launch);
    assert_eq!(cfg.app_rules.remembered_apps[0].updated_at_ms, 200);
}

#[test]
fn wheel_adjust_config_validates_clamps_and_completes_all_six_targets() {
    use lumapane_core::{
        WheelAdjustItemConfig, WheelAdjustTarget, WheelTriggerMode, WHEEL_TOGGLE_IDLE_MAX_MS,
        WHEEL_TOGGLE_IDLE_MIN_MS,
    };

    let mut cfg = AppConfig::default();
    assert!(cfg.wheel_adjust.enabled);
    assert!(cfg.wheel_adjust.show_bubble);
    assert_eq!(cfg.wheel_adjust.trigger_mode, WheelTriggerMode::Hold);
    assert!(cfg.wheel_adjust.top_edge_cue_wheel_opacity);
    assert_eq!(cfg.wheel_adjust.items.len(), 6);

    cfg.wheel_adjust.toggle_idle_timeout_ms = 50;
    cfg.wheel_adjust.items = vec![
        WheelAdjustItemConfig {
            target: WheelAdjustTarget::Opacity,
            enabled: false,
            coarse_step: 999,
            fine_step: 0,
        },
        WheelAdjustItemConfig {
            target: WheelAdjustTarget::Opacity,
            enabled: true,
            coarse_step: 5,
            fine_step: 1,
        },
    ];
    cfg.validate_and_clamp().expect("validate wheel adjust");
    assert_eq!(
        cfg.wheel_adjust.toggle_idle_timeout_ms,
        WHEEL_TOGGLE_IDLE_MIN_MS
    );
    assert_eq!(cfg.wheel_adjust.items.len(), 6);
    let opacity_item = cfg.wheel_adjust.item_for(WheelAdjustTarget::Opacity);
    assert!(!opacity_item.enabled);
    assert_eq!(opacity_item.coarse_step, 50);
    assert_eq!(opacity_item.fine_step, 1);

    let patched = cfg
        .apply_json_patch(&serde_json::json!({
            "wheelAdjust": {
                "showBubble": false,
                "triggerMode": "toggle",
                "toggleIdleTimeoutMs": 999999
            }
        }))
        .expect("patch wheelAdjust");
    assert!(!patched.wheel_adjust.show_bubble);
    assert_eq!(patched.wheel_adjust.trigger_mode, WheelTriggerMode::Toggle);
    assert_eq!(
        patched.wheel_adjust.toggle_idle_timeout_ms,
        WHEEL_TOGGLE_IDLE_MAX_MS
    );
}
