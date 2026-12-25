use lumapane_core::{RectI32, SpotlightShape};

use super::*;
use crate::d2d::D2dContext;

    #[test]
    fn spotlight_mask_renderer_circle_ruler_and_cutout_pixel_alphas() {
        let mut d2d = D2dContext::new().expect("D2dContext::new");

        // 1. Circle: center transparent (alpha 0), outside radius ~0.60 * 255 (153)
        let circle_spec = SpotlightRenderSpec {
            surface_rect: RectI32::new(0, 0, 400, 300),
            shape: SpotlightShape::Circle,
            dim_opacity: 0.60,
            cursor_screen: Some((200, 150)),
            circle_radius_px: 100.0,
            feather_px: 30.0,
            band_height_px: 100.0,
            laser_ring_enabled: false,
            pulse_progress: None,
            cutout_rect_screen: None,
            cutout_corner_radius_px: 0.0,
        };
        let circle_dib =
            render_spotlight_surface_for_test(&mut d2d, &circle_spec).expect("render Circle");
        assert_eq!(circle_dib.pixel_bgra(200, 150).unwrap()[3], 0);
        let outside_circle_a = circle_dib.pixel_bgra(20, 20).unwrap()[3];
        assert!(
            (145..=162).contains(&outside_circle_a),
            "expected outside Circle alpha ~153, got {outside_circle_a}"
        );

        // 2. ReadingRuler: inside band at y=150 alpha 0, far outside y=20 alpha ~153
        let ruler_spec = SpotlightRenderSpec {
            surface_rect: RectI32::new(0, 0, 400, 300),
            shape: SpotlightShape::ReadingRuler,
            dim_opacity: 0.60,
            cursor_screen: Some((200, 150)),
            circle_radius_px: 100.0,
            feather_px: 24.0,
            band_height_px: 80.0,
            laser_ring_enabled: false,
            pulse_progress: None,
            cutout_rect_screen: None,
            cutout_corner_radius_px: 0.0,
        };
        let ruler_dib =
            render_spotlight_surface_for_test(&mut d2d, &ruler_spec).expect("render ReadingRuler");
        assert_eq!(ruler_dib.pixel_bgra(200, 150).unwrap()[3], 0);
        assert_eq!(
            ruler_dib.pixel_bgra(200, 110).unwrap()[3],
            0,
            "ReadingRuler edge must have no line when laser_ring_enabled is false"
        );
        let outside_ruler_a = ruler_dib.pixel_bgra(200, 20).unwrap()[3];
        assert!(
            (145..=162).contains(&outside_ruler_a),
            "expected outside ReadingRuler alpha ~153, got {outside_ruler_a}"
        );

        // 3. WindowCutout: inside cutout (100..300, 80..220) alpha 0, outside alpha ~153
        let cutout_spec = SpotlightRenderSpec {
            surface_rect: RectI32::new(0, 0, 400, 300),
            shape: SpotlightShape::WindowCutout,
            dim_opacity: 0.60,
            cursor_screen: None,
            circle_radius_px: 100.0,
            feather_px: 24.0,
            band_height_px: 80.0,
            laser_ring_enabled: false,
            pulse_progress: None,
            cutout_rect_screen: Some(RectI32::new(100, 80, 300, 220)),
            cutout_corner_radius_px: 8.0,
        };
        let cutout_dib =
            render_spotlight_surface_for_test(&mut d2d, &cutout_spec).expect("render WindowCutout");
        assert_eq!(cutout_dib.pixel_bgra(200, 150).unwrap()[3], 0);
        let outside_cutout_a = cutout_dib.pixel_bgra(20, 20).unwrap()[3];
        assert!(
            (145..=162).contains(&outside_cutout_a),
            "expected outside WindowCutout alpha ~153, got {outside_cutout_a}"
        );
    }

    #[test]
    fn spotlight_cache_key_ignores_cursor_for_static_cutout_and_distant_monitors() {
        let cutout_a = SpotlightRenderSpec {
            surface_rect: RectI32::new(0, 0, 1920, 1080),
            shape: SpotlightShape::WindowCutout,
            dim_opacity: 0.60,
            cursor_screen: Some((100, 100)),
            circle_radius_px: 150.0,
            feather_px: 48.0,
            band_height_px: 110.0,
            laser_ring_enabled: true,
            pulse_progress: None,
            cutout_rect_screen: Some(RectI32::new(200, 200, 800, 600)),
            cutout_corner_radius_px: 8.0,
        };
        let mut cutout_b = cutout_a.clone();
        cutout_b.cursor_screen = Some((1200, 900));
        assert_eq!(cutout_a.cache_key(), cutout_b.cache_key());

        let mon2_a = SpotlightRenderSpec {
            surface_rect: RectI32::new(1920, 0, 3840, 1080),
            shape: SpotlightShape::Circle,
            dim_opacity: 0.60,
            cursor_screen: Some((400, 400)),
            circle_radius_px: 150.0,
            feather_px: 48.0,
            band_height_px: 110.0,
            laser_ring_enabled: true,
            pulse_progress: None,
            cutout_rect_screen: None,
            cutout_corner_radius_px: 0.0,
        };
        let mut mon2_b = mon2_a.clone();
        mon2_b.cursor_screen = Some((500, 500));
        assert_eq!(mon2_a.cache_key(), mon2_b.cache_key());
    }
