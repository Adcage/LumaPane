    use std::thread;
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

    use super::*;

    #[test]
    fn occlusion_ratio_handles_inverted_rects_and_negative_quadrants() {
        assert_eq!(
            compute_occlusion_ratio(
                RectI32::new(100, 100, 50, 200),
                &[RectI32::new(0, 0, 300, 300)]
            ),
            0.0
        );
        let neg_target = RectI32::new(-1920, -1080, -1600, -760);
        let neg_cover = RectI32::new(-1920, -1080, -1760, -760);
        assert!((compute_occlusion_ratio(neg_target, &[neg_cover]) - 0.50).abs() < f32::EPSILON);
    }

    #[test]
    fn ole_sta_guard_degrades_gracefully_on_mta_thread() {
        let handle = thread::spawn(|| {
            let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            assert!(hr.is_ok());
            let mut mgr = AnchorOverlayManager::new();
            assert_eq!(mgr.active_anchor_count(), 0);
            mgr.shutdown_all();
            drop(mgr);
            unsafe {
                CoUninitialize();
            }
        });
        handle.join().expect("MTA thread must not panic");
    }
