    use std::collections::HashSet;

    use lumapane_core::{OriginalWindowSnapshot, RecoveryLedger, RecoveryLedgerStore};

    use super::attach::compute_thread_attach_pairs;
    use super::reconcile_crash_ledger_with;
    use crate::error::Win32Error;
    use crate::window::WindowProcessInfo;

    #[test]
    fn thread_attach_pairs_never_self_attach_zero_attach_or_duplicate_unordered_pairs() {
        let tids = [0_u32, 10, 20, 30];

        for &current_tid in &tids {
            for &fg_tid in &tids {
                for &window_tid in &tids {
                    for ok_mask in 0_u8..8 {
                        let mut call_idx = 0_u8;
                        let mut attempted = Vec::new();
                        let pairs =
                            compute_thread_attach_pairs(current_tid, fg_tid, window_tid, |a, b| {
                                attempted.push((a, b));
                                let bit = (ok_mask >> call_idx) & 1 != 0;
                                call_idx += 1;
                                bit
                            });

                        let mut seen_attempted = HashSet::new();
                        for &(a, b) in &attempted {
                            assert_ne!(
                                a, 0,
                                "must never attach from tid 0 (cur={current_tid}, fg={fg_tid}, win={window_tid})"
                            );
                            assert_ne!(
                                b, 0,
                                "must never attach to tid 0 (cur={current_tid}, fg={fg_tid}, win={window_tid})"
                            );
                            assert_ne!(
                                a, b,
                                "must never self-attach tid {a} (cur={current_tid}, fg={fg_tid}, win={window_tid})"
                            );
                            let unordered = (a.min(b), a.max(b));
                            assert!(
                                seen_attempted.insert(unordered),
                                "duplicate unordered pair {unordered:?} attempted for (cur={current_tid}, fg={fg_tid}, win={window_tid}, mask={ok_mask}): {attempted:?}"
                            );
                        }

                        let mut seen_attached = HashSet::new();
                        for &(a, b, attached) in &pairs {
                            if attached {
                                assert_ne!(a, 0);
                                assert_ne!(b, 0);
                                assert_ne!(a, b);
                                let unordered = (a.min(b), a.max(b));
                                assert!(
                                    seen_attached.insert(unordered),
                                    "duplicate unordered pair {unordered:?} marked attached for (cur={current_tid}, fg={fg_tid}, win={window_tid}, mask={ok_mask})"
                                );
                            }
                        }
                    }
                }
            }
        }

        // Explicit spot checks for common production topologies
        let mut calls_fg_same_as_win = Vec::new();
        let _ = compute_thread_attach_pairs(10, 20, 20, |a, b| {
            calls_fg_same_as_win.push((a, b));
            true
        });
        assert_eq!(calls_fg_same_as_win, vec![(10, 20)]);

        let mut calls_fg_same_as_cur = Vec::new();
        let _ = compute_thread_attach_pairs(10, 10, 30, |a, b| {
            calls_fg_same_as_cur.push((a, b));
            true
        });
        assert_eq!(calls_fg_same_as_cur, vec![(10, 30)]);

        let mut calls_three_distinct_ok = Vec::new();
        let _ = compute_thread_attach_pairs(10, 20, 30, |a, b| {
            calls_three_distinct_ok.push((a, b));
            true
        });
        assert_eq!(calls_three_distinct_ok, vec![(10, 20), (30, 20)]);
    }

    #[test]
    fn reconcile_crash_ledger_retains_unresolved_live_entries_and_discards_stale_or_recovered() {
        let dir = std::env::temp_dir().join(format!(
            "lumapane_reconcile_retain_{}",
            std::process::id()
        ));
        let _ = std::fs::create_dir_all(&dir);
        let store = RecoveryLedgerStore::new(dir.join("test_reconcile_ledger.json"));

        let make_snap = |hwnd: i64, pid: u32, exe: &str| OriginalWindowSnapshot {
            hwnd,
            pid,
            exe_name: exe.to_string(),
            had_topmost: false,
            had_layered: false,
            had_transparent: false,
            had_toolwindow: Some(false),
            had_appwindow: Some(true),
            initial_alpha: 255,
            saved_rect: None,
            taskbar_removed: false,
        };

        let mut ledger = RecoveryLedger::default();
        // 1: dead window -> discard
        ledger.record_first_touch(make_snap(101, 1001, "dead.exe"));
        // 2: live window, unresolvable proc info, PID changed -> recycled -> discard
        ledger.record_first_touch(make_snap(102, 1002, "old.exe"));
        // 3: live window, unresolvable proc info, SAME PID (e.g. elevated UIPI) -> RETAIN
        ledger.record_first_touch(make_snap(103, 1003, "elevated.exe"));
        // 4: live window, matching identity, restore succeeds -> recovered & discard
        ledger.record_first_touch(make_snap(104, 1004, "ok.exe"));
        // 5: live window, matching identity, restore fails while still live -> RETAIN
        ledger.record_first_touch(make_snap(105, 1005, "blocked.exe"));
        // 6: live window, matching identity, restore fails because window died mid-restore -> discard
        ledger.record_first_touch(make_snap(106, 1006, "dying.exe"));
        // 7: live window, exe mismatch -> recycled -> discard
        ledger.record_first_touch(make_snap(107, 1007, "stale.exe"));
        store.save(&ledger).expect("save initial crash ledger");

        let mut dying_valid_checks = 0_usize;
        let recovered = reconcile_crash_ledger_with(
            &store,
            |hwnd| match hwnd.as_i64() {
                101 => false,
                106 => {
                    dying_valid_checks += 1;
                    dying_valid_checks == 1
                }
                _ => true,
            },
            |hwnd| match hwnd.as_i64() {
                102 | 103 => None,
                104 => Some(WindowProcessInfo {
                    pid: 1004,
                    exe_name: "ok.exe".to_string(),
                    exe_path: "C:\\ok.exe".to_string(),
                }),
                105 => Some(WindowProcessInfo {
                    pid: 1005,
                    exe_name: "blocked.exe".to_string(),
                    exe_path: "C:\\blocked.exe".to_string(),
                }),
                106 => Some(WindowProcessInfo {
                    pid: 1006,
                    exe_name: "dying.exe".to_string(),
                    exe_path: "C:\\dying.exe".to_string(),
                }),
                107 => Some(WindowProcessInfo {
                    pid: 1007,
                    exe_name: "reused.exe".to_string(),
                    exe_path: "C:\\reused.exe".to_string(),
                }),
                _ => None,
            },
            |hwnd| match hwnd.as_i64() {
                102 => Some(9999),
                103 => Some(1003),
                _ => None,
            },
            |hwnd, _| match hwnd.as_i64() {
                104 => Ok(()),
                105 | 106 => Err(Win32Error::AccessDenied {
                    action: "SetWindowLongPtrW",
                    detail: "simulated UIPI access denied".to_string(),
                }),
                _ => Ok(()),
            },
        )
        .expect("reconcile_crash_ledger_with must succeed");

        assert_eq!(recovered, 1);

        let remaining = store.load_or_empty().expect("reload retained ledger");
        let remaining_hwnds: Vec<i64> = remaining.entries.iter().map(|s| s.hwnd).collect();
        assert_eq!(
            remaining_hwnds,
            vec![103, 105],
            "only unresolved live entries (unresolvable same-PID & failed live restore) must be retained"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
