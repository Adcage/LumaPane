use lumapane_core::{
    SpotlightScope, SpotlightShape, ToolbarTheme, ToolbarTriggerMode, WindowShaderEffects,
};
use lumapane_win32::{SystemAppearance, BASE_DPI};

use super::layout::*;
use super::render_capsule::*;
use super::render_subpanel::*;
use super::types::*;
use super::*;
use crate::d2d::{PixelSize, PremultipliedDibSurface};

    #[test]
    fn center_arrow_hotzone_scales_with_dpi_and_clamps_to_narrow_windows() {
        // 600px wide window -> 40% central band = ±120px around center (400) = [280..520].
        let medium_bounds = RectI32::new(100, 200, 700, 600);
        let hz_96 = compute_center_arrow_hotzone(medium_bounds, BASE_DPI);
        assert_eq!(hz_96, RectI32::new(400 - 120, 200 - 6, 400 + 120, 212));

        // 1200px wide window -> 40% central band = ±240px around center (700) = [460..940].
        let wide_bounds = RectI32::new(100, 200, 1300, 800);
        let hz_wide = compute_center_arrow_hotzone(wide_bounds, BASE_DPI);
        assert_eq!(hz_wide, RectI32::new(700 - 240, 200 - 6, 700 + 240, 212));

        // At 144 DPI on 600px window, min_half (80dp * 1.5 = 120px) matches 20% = 120px,
        // while outer_pad = 9px and inner_h = 18px.
        let hz_144 = compute_center_arrow_hotzone(medium_bounds, 144);
        assert_eq!(hz_144, RectI32::new(400 - 120, 200 - 9, 400 + 120, 218));

        // Narrow window clamps cleanly to [left..right].
        let narrow_bounds = RectI32::new(300, 150, 360, 156);
        let hz_clamped = compute_center_arrow_hotzone(narrow_bounds, BASE_DPI);
        assert_eq!(hz_clamped, RectI32::new(300, 150 - 6, 360, 156));
    }

    #[test]
    fn top_edge_hotzone_spans_full_width_excludes_caption_buttons_and_covers_resize_border() {
        let bounds = RectI32::new(100, 200, 900, 700);
        let hz = compute_top_edge_hotzone(bounds, 196, Some(760), BASE_DPI);
        assert_eq!(hz, RectI32::new(108, 194, 760, 212));

        // When raw window top extends even higher than the default 6dp outer pad, cover it too.
        let hz_tall_frame = compute_top_edge_hotzone(bounds, 190, Some(760), BASE_DPI);
        assert_eq!(hz_tall_frame.top, 190);

        // On narrow windows where caption exclusion would collapse the span, fall back gracefully.
        let narrow = RectI32::new(100, 200, 220, 400);
        let hz_narrow = compute_top_edge_hotzone(narrow, 200, Some(120), BASE_DPI);
        assert_eq!(hz_narrow, RectI32::new(108, 194, 212, 212));
    }

    #[test]
    fn slider_and_wheel_mappings_clamp_and_interpolate_accurately() {
        assert_eq!(map_x_to_opacity_percent(0, 20, 120), 3);
        assert_eq!(map_x_to_opacity_percent(20, 20, 120), 3);
        assert_eq!(map_x_to_opacity_percent(70, 20, 120), 52);
        assert_eq!(map_x_to_opacity_percent(120, 20, 120), 100);
        assert_eq!(map_x_to_opacity_percent(999, 20, 120), 100);

        assert_eq!(map_x_to_u8_range(0, 20, 120, 35, 95), 35);
        assert_eq!(map_x_to_u8_range(70, 20, 120, 35, 95), 65);
        assert_eq!(map_x_to_u8_range(120, 20, 120, 35, 95), 95);
        assert_eq!(map_x_to_u32_range(20, 20, 120, 60, 320), 60);
        assert_eq!(map_x_to_u32_range(70, 20, 120, 60, 320), 190);
        assert_eq!(map_x_to_u32_range(120, 20, 120, 60, 320), 320);

        // Extreme i32 bounds must saturate without signed subtraction overflow.
        assert_eq!(map_x_to_opacity_percent(i32::MIN, 100, 300), 3);
        assert_eq!(map_x_to_opacity_percent(i32::MAX, -100, 100), 100);
        assert_eq!(map_x_to_u8_range(i32::MIN, 100, 300, 35, 95), 35);
        assert_eq!(map_x_to_u32_range(i32::MAX, -100, 100, 60, 320), 320);

        assert_eq!(step_opacity_percent_by_wheel(75, 120), 80);
        assert_eq!(step_opacity_percent_by_wheel(75, -240), 65);
        assert_eq!(step_opacity_percent_by_wheel(98, 120), 100);
        assert_eq!(step_opacity_percent_by_wheel(6, -120), 3);
    }

    #[test]
    fn direct2d_capsule_and_subpanels_render_distinct_themes_without_empty_surfaces() {
        let mut d2d = D2dContext::new().expect("D2dContext::new");
        let bounds = RectI32::new(100, 100, 700, 500);
        let trigger = compute_center_arrow_hotzone(bounds, BASE_DPI);
        let work = RectI32::new(0, 0, 1920, 1040);
        let layout = compute_capsule_layout(
            bounds,
            trigger,
            work,
            BASE_DPI,
            ToolbarTriggerMode::CenterArrow,
            None,
            &ToolbarButtonId::ALL,
        );
        let state = ToolbarTargetState {
            topmost: true,
            opacity_percent: 75,
            click_through: true,
            pip_active: true,
            pip_interact: true,
            shader_effects: WindowShaderEffects {
                smart_dark: false,
                monochrome: true,
                paper_tint: true,
                dimmer: false,
            },
            acrylic_active: false,
            spotlight_active: true,
            anchor_active: false,
            pip_hide_original: true,
            paper_warmth: 40,
            acrylic_opacity_percent: 78,
            acrylic_blur_radius: 14,
            spotlight_scope: SpotlightScope::Window,
            spotlight_shape: SpotlightShape::Circle,
            spotlight_circle_radius_px: 150,
            spotlight_dim_opacity_percent: 60,
        };

        let text_format = d2d
            .create_text_format(UI_FONT_FAMILY, 11.0, true)
            .expect("text format");

        let mut theme_samples = Vec::new();
        for theme in [
            ResolvedToolbarTheme::Dark,
            ResolvedToolbarTheme::Light,
            ResolvedToolbarTheme::Accent((0x1D, 0x4E, 0xD8)),
        ] {
            let mut dib = PremultipliedDibSurface::new(layout.size).expect("capsule dib");
            d2d.render_to_dib(&mut dib, |rt, _dw, sz| {
                draw_main_capsule_frame(
                    rt,
                    sz,
                    &layout,
                    theme,
                    &state,
                    Some(ToolbarButtonId::Dark),
                    &text_format,
                )
            })
            .expect("render capsule theme");

            // Sample inside top-left capsule padding (x = 5, y = h / 2) for pure capsule surface bg.
            let sample = dib
                .pixel_bgra(5, layout.size.height / 2)
                .expect("capsule bg sample");
            assert!(sample[3] > 200, "capsule background must be opaque-ish");
            theme_samples.push(sample);
        }

        // Dark has low brightness, Light has high brightness, Accent has strong blue channel.
        assert!(theme_samples[0][2] < 50 && theme_samples[0][0] < 50);
        assert!(theme_samples[1][2] > 200 && theme_samples[1][0] > 200);
        assert!(theme_samples[2][0] > theme_samples[2][2] + 80);

        // Render all 4 sub-panel kinds cleanly onto DIB surfaces.
        let label_fmt = d2d
            .create_text_format(UI_FONT_FAMILY, 12.0, false)
            .expect("label fmt");
        let value_fmt = d2d
            .create_text_format(UI_FONT_FAMILY, 12.0, true)
            .expect("value fmt");

        for kind in [
            ToolbarSubPanelKind::Opacity,
            ToolbarSubPanelKind::Pip,
            ToolbarSubPanelKind::Filters,
            ToolbarSubPanelKind::Spotlight,
        ] {
            let anchor_rect = layout
                .button_slot(kind.anchor_button())
                .expect("anchor slot")
                .screen_rect;
            let sub_layout =
                compute_subpanel_layout(kind, layout.screen_rect, anchor_rect, work, BASE_DPI);
            let mut sub_dib = PremultipliedDibSurface::new(sub_layout.size).expect("subpanel dib");
            d2d.render_to_dib(&mut sub_dib, |rt, _dw, sz| {
                draw_subpanel_frame(
                    rt,
                    sz,
                    &sub_layout,
                    ResolvedToolbarTheme::Dark,
                    &state,
                    None,
                    &label_fmt,
                    &value_fmt,
                )
            })
            .expect("render subpanel");

            let center_px = sub_dib
                .pixel_bgra(sub_layout.size.width / 2, sub_layout.size.height / 2)
                .expect("subpanel center pixel");
            assert!(center_px[3] > 200);
        }
    }

    #[test]
    fn system_theme_and_dynamic_accent_contrast_resolve_cleanly() {
        let dark_sys = SystemAppearance {
            apps_dark_mode: true,
            accent_rgb: (0x1D, 0x4E, 0xD8),
        };
        let light_sys = SystemAppearance {
            apps_dark_mode: false,
            accent_rgb: (0xFA, 0xCC, 0x15),
        };

        assert_eq!(
            resolve_toolbar_theme(ToolbarTheme::System, dark_sys),
            ResolvedToolbarTheme::Dark
        );
        assert_eq!(
            resolve_toolbar_theme(ToolbarTheme::System, light_sys),
            ResolvedToolbarTheme::Light
        );
        assert_eq!(
            resolve_toolbar_theme(ToolbarTheme::Accent, light_sys),
            ResolvedToolbarTheme::Accent((0xFA, 0xCC, 0x15))
        );

        let dark_accent_pal =
            ToolbarPalette::for_resolved(ResolvedToolbarTheme::Accent((0x1D, 0x4E, 0xD8)));
        assert!(
            dark_accent_pal.icon_fg.r > 0.85,
            "dark Windows accent should use light foreground ink"
        );

        let light_accent_pal =
            ToolbarPalette::for_resolved(ResolvedToolbarTheme::Accent((0xFA, 0xCC, 0x15)));
        assert!(
            light_accent_pal.icon_fg.r < 0.2,
            "bright Windows accent should automatically use dark foreground ink"
        );
    }

    #[test]
    fn cue_zero_opacity_keeps_hittest_alpha_floor_and_reveals_hover_backdrop_and_custom_color() {
        let mut d2d = D2dContext::new().expect("d2d context");
        let cue_size = PixelSize::new_clamped(44, 20);
        let appearance = CueAppearance {
            bg_opacity_percent: 0,
            icon_rgb_override: Some((0xF5, 0x9E, 0x0B)),
        };

        let mut rest_dib = PremultipliedDibSurface::new(cue_size).expect("rest cue dib");
        d2d.render_to_dib(&mut rest_dib, |rt, _dw, sz| {
            draw_collapsed_chevron_cue(
                rt,
                sz,
                BASE_DPI,
                ResolvedToolbarTheme::Dark,
                appearance,
                true,
                false,
                false,
            )
        })
        .expect("render rest cue");

        // Top-left interior pixel (away from chevron) should be practically invisible yet >= 1 alpha for hit-testing.
        let rest_bg = rest_dib.pixel_bgra(6, 6).expect("rest bg px");
        assert!(
            (1..=4).contains(&rest_bg[3]),
            "0% opacity rest cue must keep minimal hit-testable alpha floor (got {:?})",
            rest_bg
        );

        // Hovering the 0% cue should softly reveal a visible pill backdrop while keeping custom amber chevron.
        let mut hover_dib = PremultipliedDibSurface::new(cue_size).expect("hover cue dib");
        d2d.render_to_dib(&mut hover_dib, |rt, _dw, sz| {
            draw_collapsed_chevron_cue(
                rt,
                sz,
                BASE_DPI,
                ResolvedToolbarTheme::Dark,
                appearance,
                true,
                true,
                false,
            )
        })
        .expect("render hover cue");

        let hover_bg = hover_dib.pixel_bgra(6, 6).expect("hover bg px");
        assert!(
            hover_bg[3] >= 40,
            "hovering 0% cue should reveal gentle backdrop feedback (got {:?})",
            hover_bg
        );

        // Find the peak amber chevron pixel near the center and confirm R > G > B and opaque.
        let mut found_amber = false;
        for y in 6..16 {
            for x in 16..28 {
                let px = rest_dib.pixel_bgra(x, y).expect("chevron pixel");
                if px[3] >= 180 && px[2] > px[1] && px[1] > px[0] {
                    found_amber = true;
                    break;
                }
            }
        }
        assert!(
            found_amber,
            "custom amber chevron color (#F59E0B) must render crisply even at 0% bg opacity"
        );
    }
