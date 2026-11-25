//! Tier 3 item 3 (R3) RED tests: pure window snap geometry, eligibility, identity revalidation, previous-window slot.
//!
//! UNWIRED on purpose. Wire in `main.rs`:
//!   `mod window_snap;`
//!   `#[cfg(test)] #[path = "window_snap_tier3_tests.rs"] mod window_snap_tier3_tests;`
//! Seams are specified in the item-3 contract (R3). Nothing here touches Win32.

use crate::search::actions::WindowIdentity;
use crate::window_snap::{
    check_snap_eligibility, revalidate_identity, snap_plan, FrameInsets, IdentityError,
    PreviousWindowSlot, RectPx, SnapAction, SnapError, SnapPlan, SnapRefusal, WindowFacts,
};

const NO_INSETS: FrameInsets = FrameInsets {
    left: 0,
    top: 0,
    right: 0,
    bottom: 0,
};
const WIN11_INSETS: FrameInsets = FrameInsets {
    left: 7,
    top: 0,
    right: 7,
    bottom: 7,
};

const TILING: [SnapAction; 13] = [
    SnapAction::Left,
    SnapAction::Right,
    SnapAction::Top,
    SnapAction::Bottom,
    SnapAction::TopLeft,
    SnapAction::TopRight,
    SnapAction::BottomLeft,
    SnapAction::BottomRight,
    SnapAction::LeftThird,
    SnapAction::CenterThird,
    SnapAction::RightThird,
    SnapAction::LeftTwoThirds,
    SnapAction::RightTwoThirds,
];

fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RectPx {
    RectPx {
        left,
        top,
        right,
        bottom,
    }
}

fn window() -> RectPx {
    rect(100, 100, 900, 700)
}

fn moved(action: SnapAction, work: RectPx) -> RectPx {
    match snap_plan(action, work, window(), NO_INSETS, None).expect("plan") {
        SnapPlan::Move(target) => target,
        other => panic!("{action:?} should move, got {other:?}"),
    }
}

fn identity(hwnd: isize, process_id: u32, creation_time: u64) -> WindowIdentity {
    WindowIdentity {
        hwnd,
        process_id,
        creation_time,
    }
}

// ---- geometry: exact values -------------------------------------------------------------------

#[test]
fn halves_of_a_1920x1040_work_area_are_exact() {
    let work = rect(0, 0, 1920, 1040);
    assert_eq!(moved(SnapAction::Left, work), rect(0, 0, 960, 1040));
    assert_eq!(moved(SnapAction::Right, work), rect(960, 0, 1920, 1040));
    assert_eq!(moved(SnapAction::Top, work), rect(0, 0, 1920, 520));
    assert_eq!(moved(SnapAction::Bottom, work), rect(0, 520, 1920, 1040));
}

#[test]
fn quarters_are_exact() {
    let work = rect(0, 0, 1920, 1040);
    assert_eq!(moved(SnapAction::TopLeft, work), rect(0, 0, 960, 520));
    assert_eq!(moved(SnapAction::TopRight, work), rect(960, 0, 1920, 520));
    assert_eq!(moved(SnapAction::BottomLeft, work), rect(0, 520, 960, 1040));
    assert_eq!(
        moved(SnapAction::BottomRight, work),
        rect(960, 520, 1920, 1040)
    );
}

#[test]
fn thirds_and_two_thirds_are_exact_on_a_divisible_width() {
    let work = rect(0, 0, 1800, 1000);
    assert_eq!(moved(SnapAction::LeftThird, work), rect(0, 0, 600, 1000));
    assert_eq!(
        moved(SnapAction::CenterThird, work),
        rect(600, 0, 1200, 1000)
    );
    assert_eq!(
        moved(SnapAction::RightThird, work),
        rect(1200, 0, 1800, 1000)
    );
    assert_eq!(
        moved(SnapAction::LeftTwoThirds, work),
        rect(0, 0, 1200, 1000)
    );
    assert_eq!(
        moved(SnapAction::RightTwoThirds, work),
        rect(600, 0, 1800, 1000)
    );
}

#[test]
fn odd_sizes_give_the_remainder_to_the_right_and_bottom() {
    let work = rect(0, 0, 1001, 601);
    assert_eq!(moved(SnapAction::Left, work), rect(0, 0, 500, 601));
    assert_eq!(moved(SnapAction::Right, work), rect(500, 0, 1001, 601));
    assert_eq!(moved(SnapAction::Top, work), rect(0, 0, 1001, 300));
    assert_eq!(moved(SnapAction::Bottom, work), rect(0, 300, 1001, 601));
}

#[test]
fn thirds_of_1000_tile_as_333_333_334() {
    let work = rect(0, 0, 1000, 500);
    assert_eq!(moved(SnapAction::LeftThird, work), rect(0, 0, 333, 500));
    assert_eq!(moved(SnapAction::CenterThird, work), rect(333, 0, 666, 500));
    assert_eq!(moved(SnapAction::RightThird, work), rect(666, 0, 1000, 500));
}

// ---- geometry: invariants over awkward work areas ---------------------------------------------

fn awkward_work_areas() -> Vec<RectPx> {
    vec![
        rect(0, 0, 1920, 1040),
        rect(0, 0, 1001, 601),
        rect(0, 0, 7, 5),
        rect(0, 0, 3, 3),
        rect(-1920, 0, 0, 1040),
        rect(-1921, -33, 0, 1007),
        rect(1920, -200, 3841, 880),
        rect(-3000, -1500, -1001, -500),
        rect(0, 0, 2559, 1439),
    ]
}

fn assert_tiles_exactly(parts: &[RectPx], whole: RectPx, context: &str) {
    assert!(
        parts.iter().all(|p| p.width() > 0 && p.height() > 0),
        "{context}: empty tile in {parts:?}"
    );
    let area: i64 = parts
        .iter()
        .map(|p| i64::from(p.width()) * i64::from(p.height()))
        .sum();
    assert_eq!(
        area,
        i64::from(whole.width()) * i64::from(whole.height()),
        "{context}: tiles must cover the work area exactly"
    );
    for (index, a) in parts.iter().enumerate() {
        assert!(
            a.left >= whole.left
                && a.top >= whole.top
                && a.right <= whole.right
                && a.bottom <= whole.bottom,
            "{context}: {a:?} escapes {whole:?}"
        );
        for b in &parts[index + 1..] {
            let overlap_x = a.left.max(b.left) < a.right.min(b.right);
            let overlap_y = a.top.max(b.top) < a.bottom.min(b.bottom);
            assert!(!(overlap_x && overlap_y), "{context}: {a:?} overlaps {b:?}");
        }
    }
}

#[test]
fn every_complementary_set_tiles_the_work_area_without_gap_or_overlap() {
    for work in awkward_work_areas() {
        let sets: [(&str, Vec<SnapAction>); 6] = [
            ("columns", vec![SnapAction::Left, SnapAction::Right]),
            ("rows", vec![SnapAction::Top, SnapAction::Bottom]),
            (
                "quarters",
                vec![
                    SnapAction::TopLeft,
                    SnapAction::TopRight,
                    SnapAction::BottomLeft,
                    SnapAction::BottomRight,
                ],
            ),
            (
                "thirds",
                vec![
                    SnapAction::LeftThird,
                    SnapAction::CenterThird,
                    SnapAction::RightThird,
                ],
            ),
            (
                "third + two thirds (left)",
                vec![SnapAction::LeftThird, SnapAction::RightTwoThirds],
            ),
            (
                "two thirds + third (right)",
                vec![SnapAction::LeftTwoThirds, SnapAction::RightThird],
            ),
        ];
        for (name, actions) in sets {
            let parts: Vec<RectPx> = actions.iter().map(|action| moved(*action, work)).collect();
            assert_tiles_exactly(&parts, work, &format!("{name} on {work:?}"));
        }
    }
}

#[test]
fn every_tiling_action_stays_inside_negative_coordinate_work_areas() {
    let work = rect(-1921, -33, 0, 1007);
    for action in TILING {
        let target = moved(action, work);
        assert!(
            target.left >= work.left
                && target.top >= work.top
                && target.right <= work.right
                && target.bottom <= work.bottom,
            "{action:?} -> {target:?} escapes {work:?}"
        );
    }
    assert_eq!(moved(SnapAction::Left, work).left, -1921);
    assert_eq!(moved(SnapAction::Right, work).right, 0);
}

#[test]
fn left_half_on_a_left_monitor_with_negative_origin_is_exact() {
    let work = rect(-1920, 0, 0, 1040);
    assert_eq!(moved(SnapAction::Left, work), rect(-1920, 0, -960, 1040));
    assert_eq!(moved(SnapAction::Right, work), rect(-960, 0, 0, 1040));
}

#[test]
fn work_area_offset_by_an_appbar_is_respected() {
    // Our top bar reserves 40 px and the bottom bar 48 px: rcWork starts at y=40 and ends at 1032.
    let work = rect(0, 40, 1920, 1032);
    assert_eq!(moved(SnapAction::TopLeft, work), rect(0, 40, 960, 536));
    assert_eq!(
        moved(SnapAction::BottomRight, work),
        rect(960, 536, 1920, 1032)
    );
}

#[test]
fn huge_coordinates_do_not_overflow() {
    let work = rect(i32::MIN / 2, i32::MIN / 2, i32::MAX / 2, i32::MAX / 2);
    for action in TILING {
        let target = moved(action, work);
        assert!(target.width() > 0 && target.height() > 0, "{action:?}");
    }
}

// ---- insets (DWM extended frame bounds) -------------------------------------------------------

#[test]
fn outer_rect_expands_the_visible_tile_by_the_invisible_frame() {
    let work = rect(0, 0, 1920, 1040);
    let plan = snap_plan(SnapAction::Left, work, window(), WIN11_INSETS, None).unwrap();
    assert_eq!(plan, SnapPlan::Move(rect(-7, 0, 967, 1047)));
    let plan = snap_plan(SnapAction::Right, work, window(), WIN11_INSETS, None).unwrap();
    assert_eq!(plan, SnapPlan::Move(rect(953, 0, 1927, 1047)));
}

#[test]
fn visible_tiles_still_abut_after_insets_are_applied() {
    let work = rect(0, 0, 1920, 1040);
    let SnapPlan::Move(left) =
        snap_plan(SnapAction::Left, work, window(), WIN11_INSETS, None).unwrap()
    else {
        panic!("move expected");
    };
    let SnapPlan::Move(right) =
        snap_plan(SnapAction::Right, work, window(), WIN11_INSETS, None).unwrap()
    else {
        panic!("move expected");
    };
    assert_eq!(
        left.right - WIN11_INSETS.right,
        right.left + WIN11_INSETS.left
    );
}

// ---- center / maximize / restore --------------------------------------------------------------

#[test]
fn center_keeps_the_visible_size_and_floors_odd_remainders() {
    let work = rect(0, 0, 1001, 601);
    let current = rect(10, 10, 410, 310); // 400 x 300 outer
    let plan = snap_plan(SnapAction::Center, work, current, NO_INSETS, None).unwrap();
    assert_eq!(plan, SnapPlan::Move(rect(300, 150, 700, 450)));
}

#[test]
fn center_accounts_for_insets_by_centering_the_visible_rect() {
    let work = rect(0, 0, 1000, 600);
    // Outer 414 x 307 with 7/0/7/7 insets => visible 400 x 300.
    let current = rect(0, 0, 414, 307);
    let SnapPlan::Move(target) =
        snap_plan(SnapAction::Center, work, current, WIN11_INSETS, None).unwrap()
    else {
        panic!("move expected");
    };
    assert_eq!(target, rect(293, 150, 707, 457));
}

#[test]
fn center_shrinks_a_window_larger_than_the_work_area() {
    let work = rect(0, 0, 800, 600);
    let current = rect(-50, -50, 2000, 1500);
    let SnapPlan::Move(target) =
        snap_plan(SnapAction::Center, work, current, NO_INSETS, None).unwrap()
    else {
        panic!("move expected");
    };
    assert_eq!(target, work);
}

#[test]
fn center_works_in_negative_coordinate_work_areas() {
    let work = rect(-1920, 0, 0, 1040);
    let current = rect(5000, 5000, 5800, 5600); // off-screen, 800 x 600
    let plan = snap_plan(SnapAction::Center, work, current, NO_INSETS, None).unwrap();
    assert_eq!(plan, SnapPlan::Move(rect(-1360, 220, -560, 820)));
}

#[test]
fn maximize_and_restore_never_compute_geometry() {
    let work = rect(0, 0, 1920, 1040);
    assert_eq!(
        snap_plan(SnapAction::Maximize, work, window(), WIN11_INSETS, None).unwrap(),
        SnapPlan::Maximize
    );
    assert_eq!(
        snap_plan(SnapAction::Restore, work, window(), WIN11_INSETS, None).unwrap(),
        SnapPlan::Restore
    );
}

// ---- minimum sizes and degenerate input -------------------------------------------------------

#[test]
fn a_tile_smaller_than_the_window_minimum_is_refused_not_clamped() {
    let work = rect(0, 0, 1000, 600);
    let error = snap_plan(
        SnapAction::LeftThird,
        work,
        window(),
        NO_INSETS,
        Some((400, 200)),
    )
    .unwrap_err();
    assert_eq!(
        error,
        SnapError::BelowMinimumSize {
            required: (400, 200),
            available: (333, 600)
        }
    );
}

#[test]
fn minimum_size_is_compared_against_the_outer_rect() {
    let work = rect(0, 0, 1000, 600);
    // Outer width of the left half is 500 + 14 = 514; a 510 minimum fits only because of the insets.
    assert!(snap_plan(
        SnapAction::Left,
        work,
        window(),
        WIN11_INSETS,
        Some((510, 100))
    )
    .is_ok());
    assert!(snap_plan(
        SnapAction::Left,
        work,
        window(),
        WIN11_INSETS,
        Some((515, 100))
    )
    .is_err());
}

#[test]
fn a_window_exactly_at_its_minimum_is_accepted() {
    let work = rect(0, 0, 1000, 600);
    assert!(snap_plan(
        SnapAction::Left,
        work,
        window(),
        NO_INSETS,
        Some((500, 600))
    )
    .is_ok());
}

#[test]
fn minimum_size_never_blocks_maximize_or_restore() {
    let work = rect(0, 0, 100, 100);
    assert!(snap_plan(
        SnapAction::Maximize,
        work,
        window(),
        NO_INSETS,
        Some((5000, 5000))
    )
    .is_ok());
    assert!(snap_plan(
        SnapAction::Restore,
        work,
        window(),
        NO_INSETS,
        Some((5000, 5000))
    )
    .is_ok());
}

#[test]
fn empty_or_inverted_work_areas_are_refused() {
    for work in [
        rect(0, 0, 0, 0),
        rect(10, 10, 10, 500),
        rect(500, 0, 100, 600),
    ] {
        assert_eq!(
            snap_plan(SnapAction::Left, work, window(), NO_INSETS, None).unwrap_err(),
            SnapError::EmptyWorkArea,
            "{work:?}"
        );
    }
}

#[test]
fn a_work_area_too_small_to_split_is_refused_instead_of_producing_an_empty_tile() {
    let work = rect(0, 0, 2, 2);
    let result = snap_plan(SnapAction::LeftThird, work, window(), NO_INSETS, None);
    match result {
        Err(_) => {}
        Ok(SnapPlan::Move(target)) => assert!(target.width() > 0 && target.height() > 0),
        Ok(other) => panic!("unexpected {other:?}"),
    }
}

// ---- eligibility ------------------------------------------------------------------------------

fn facts() -> WindowFacts {
    WindowFacts {
        is_own_process: false,
        is_elevated_above_us: false,
        is_hung: false,
        is_visible: true,
        is_cloaked: false,
    }
}

#[test]
fn an_ordinary_window_is_eligible() {
    assert_eq!(check_snap_eligibility(&facts()), Ok(()));
}

#[test]
fn own_elevated_hung_and_hidden_windows_are_refused_with_their_reason() {
    let own = WindowFacts {
        is_own_process: true,
        ..facts()
    };
    let elevated = WindowFacts {
        is_elevated_above_us: true,
        ..facts()
    };
    let hung = WindowFacts {
        is_hung: true,
        ..facts()
    };
    let hidden = WindowFacts {
        is_visible: false,
        ..facts()
    };
    let cloaked = WindowFacts {
        is_cloaked: true,
        ..facts()
    };
    assert_eq!(check_snap_eligibility(&own), Err(SnapRefusal::OwnWindow));
    assert_eq!(
        check_snap_eligibility(&elevated),
        Err(SnapRefusal::Elevated)
    );
    assert_eq!(check_snap_eligibility(&hung), Err(SnapRefusal::Hung));
    assert_eq!(
        check_snap_eligibility(&hidden),
        Err(SnapRefusal::NotVisible)
    );
    assert_eq!(
        check_snap_eligibility(&cloaked),
        Err(SnapRefusal::NotVisible)
    );
}

#[test]
fn refusal_precedence_is_own_then_elevated_then_hung_then_hidden() {
    let all = WindowFacts {
        is_own_process: true,
        is_elevated_above_us: true,
        is_hung: true,
        is_visible: false,
        is_cloaked: true,
    };
    assert_eq!(check_snap_eligibility(&all), Err(SnapRefusal::OwnWindow));
    let no_own = WindowFacts {
        is_own_process: false,
        ..all
    };
    assert_eq!(check_snap_eligibility(&no_own), Err(SnapRefusal::Elevated));
    let no_elevated = WindowFacts {
        is_elevated_above_us: false,
        ..no_own
    };
    assert_eq!(check_snap_eligibility(&no_elevated), Err(SnapRefusal::Hung));
}

#[test]
fn refusal_messages_are_truthful_and_distinct() {
    assert!(SnapRefusal::Elevated.message().contains("administrator"));
    assert!(SnapRefusal::Hung.message().contains("not responding"));
    assert!(SnapRefusal::OwnWindow.message().contains("JasonShell"));
    let all = [
        SnapRefusal::OwnWindow,
        SnapRefusal::Elevated,
        SnapRefusal::Hung,
        SnapRefusal::NotVisible,
    ];
    for (index, a) in all.iter().enumerate() {
        assert!(!a.message().is_empty());
        for b in &all[index + 1..] {
            assert_ne!(a.message(), b.message());
        }
    }
}

// ---- identity revalidation --------------------------------------------------------------------

#[test]
fn identity_matches_only_when_hwnd_pid_and_start_time_all_match() {
    let expected = identity(0x1234, 77, 1_000);
    assert_eq!(
        revalidate_identity(&expected, Some(&identity(0x1234, 77, 1_000))),
        Ok(())
    );
    assert_eq!(
        revalidate_identity(&expected, None),
        Err(IdentityError::Gone)
    );
    for changed in [
        identity(0x9999, 77, 1_000),
        identity(0x1234, 78, 1_000),
        identity(0x1234, 77, 1_001),
    ] {
        assert_eq!(
            revalidate_identity(&expected, Some(&changed)),
            Err(IdentityError::Changed),
            "{changed:?}"
        );
    }
}

#[test]
fn a_recycled_hwnd_with_a_new_process_start_time_is_a_change() {
    let expected = identity(0x42, 500, 10);
    let recycled = identity(0x42, 500, 99);
    assert_eq!(
        revalidate_identity(&expected, Some(&recycled)),
        Err(IdentityError::Changed)
    );
}

// ---- previous-window slot ---------------------------------------------------------------------

#[test]
fn slot_stores_a_foreign_window_and_clears() {
    let mut slot = PreviousWindowSlot::new();
    assert_eq!(slot.get(), None);
    assert!(slot.capture(identity(1, 100, 5), 4242));
    assert_eq!(slot.get(), Some(identity(1, 100, 5)));
    slot.clear();
    assert_eq!(slot.get(), None);
}

#[test]
fn slot_never_stores_a_window_of_the_shell_itself() {
    let mut slot = PreviousWindowSlot::new();
    assert!(!slot.capture(identity(1, 4242, 5), 4242));
    assert_eq!(slot.get(), None);
}

#[test]
fn a_refused_capture_does_not_keep_an_older_target() {
    let mut slot = PreviousWindowSlot::new();
    assert!(slot.capture(identity(1, 100, 5), 4242));
    assert!(!slot.capture(identity(2, 4242, 6), 4242));
    assert_eq!(
        slot.get(),
        None,
        "a stale target must not survive a newer own-window foreground"
    );
}

#[test]
fn a_later_capture_replaces_the_earlier_one() {
    let mut slot = PreviousWindowSlot::new();
    slot.capture(identity(1, 100, 5), 4242);
    slot.capture(identity(2, 200, 6), 4242);
    assert_eq!(slot.get(), Some(identity(2, 200, 6)));
}
