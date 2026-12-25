    use super::*;

    #[test]
    fn crop_pixel_rect_handles_non_finite_and_tiny_sources() {
        let rc = compute_crop_pixel_rect(
            1,
            1,
            Some(NormalizedCropRect {
                x: f32::NAN,
                y: f32::INFINITY,
                width: -2.0,
                height: 0.0,
            }),
        );
        assert_eq!(rc, RectI32::new(0, 0, 1, 1));
    }

    #[test]
    fn corner_resize_clamps_to_min_and_max_widths() {
        let start = RectI32::new(300, 300, 500, 400); // 200x100, aspect 2.0
        let shrunk = compute_aspect_locked_corner_resize(
            start,
            PipCorner::BottomRight,
            310,
            305,
            2.0,
            140,
            600,
        );
        assert_eq!((shrunk.width(), shrunk.height()), (140, 70));

        let grown = compute_aspect_locked_corner_resize(
            start,
            PipCorner::TopRight,
            2000,
            -500,
            2.0,
            140,
            600,
        );
        assert_eq!((grown.left, grown.bottom), (300, 400));
        assert_eq!((grown.width(), grown.height()), (600, 300));
    }
