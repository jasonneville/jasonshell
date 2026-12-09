//! `panel_geometry`: the resolver on a fake frame, the commit record, command authorization and the latest-wins save
//! queue (a window-free test cannot reach the command body, so these pin the pieces it is made of).

use super::*;
use crate::ipc::IpcErrorCode;
use std::sync::Arc;

fn frame() -> Frame {
    Frame {
        scale: 1.0,
        monitor_left: 0,
        monitor_top: 0,
        monitor_height: 1080,
        bar_left: 0,
        bar_bottom: 40,
        work_left: 0,
        work_right: 1920,
        work_bottom: 1040,
    }
}

fn bar(left: f64, width: f64) -> Anchor {
    Anchor::BarItem { left, width }
}

#[test]
fn a_docked_panel_sits_flush_under_the_bar_centred_on_its_item() {
    let resolved = resolve(
        &frame(),
        "terminal-panel",
        bar(1400.0, 28.0),
        860,
        520,
        None,
    )
    .unwrap();
    let g = &resolved.geometry;
    assert_eq!((g.width, g.height), (860, 520));
    assert_eq!(g.anchor_center_x, 1414.0);
    assert_eq!(g.center_x, 1414.0);
    assert!(g.docked && !g.adjusted);
    assert_eq!(g.anchor_label, "Terminal");
    assert_eq!(
        resolved.rect,
        PxRect {
            left: 984,
            top: 40,
            right: 984 + 860,
            bottom: 40 + 520
        }
    );
}

#[test]
fn an_anchor_near_the_edge_docks_at_the_margin() {
    let resolved = resolve(&frame(), "settings-panel", bar(4.0, 28.0), 960, 640, None).unwrap();
    assert_eq!(resolved.geometry.center_x, 8.0 + 480.0);
    assert_eq!(resolved.rect.left, 8);
    assert!(resolved.geometry.docked);
}

#[test]
fn a_zero_width_anchor_parks_the_process_manager_at_the_right_edge() {
    let resolved = resolve(&frame(), "process-manager", bar(0.0, 0.0), 720, 520, None).unwrap();
    assert_eq!(resolved.geometry.anchor_center_x, 1920.0);
    assert_eq!(resolved.geometry.dock_center_x, 1920.0 - 8.0 - 360.0);
    assert_eq!(resolved.rect.right, 1920 - 8);
}

#[test]
fn sizes_are_clamped_never_rejected() {
    let big = resolve(
        &frame(),
        "command-panel",
        bar(900.0, 28.0),
        9_999,
        9_999,
        None,
    )
    .unwrap();
    assert_eq!((big.geometry.width, big.geometry.height), (1200, 900));
    let small = resolve(&frame(), "command-panel", bar(900.0, 28.0), 1, 1, None).unwrap();
    assert_eq!((small.geometry.width, small.geometry.height), (416, 320));
    // The island's minimum is its default.
    let island = resolve(&frame(), "island-panel", bar(900.0, 28.0), 10, 10, None).unwrap();
    assert_eq!((island.geometry.width, island.geometry.height), (380, 600));
}

#[test]
fn a_work_area_smaller_than_the_panel_shrinks_it_to_fit_with_margins() {
    let mut narrow = frame();
    narrow.work_right = 400;
    narrow.work_bottom = 300;
    let resolved = resolve(&narrow, "terminal-panel", bar(300.0, 28.0), 860, 520, None).unwrap();
    let g = &resolved.geometry;
    assert_eq!(g.width, 384);
    assert_eq!(g.max_width, 384);
    // Room below the bar: 300 - 40 - 8.
    assert_eq!(g.height, 252);
    assert_eq!(g.max_height, 252);
    assert_eq!(g.center_x, 200.0);
}

#[test]
fn the_centre_keeps_a_margin_from_both_edges() {
    let left = resolve(
        &frame(),
        "terminal-panel",
        bar(900.0, 28.0),
        800,
        500,
        Some(-5_000.0),
    )
    .unwrap();
    assert_eq!(left.geometry.center_x, 8.0 + 400.0);
    assert!(!left.geometry.docked);
    let right = resolve(
        &frame(),
        "terminal-panel",
        bar(900.0, 28.0),
        800,
        500,
        Some(99_999.0),
    )
    .unwrap();
    assert_eq!(right.geometry.center_x, 1920.0 - 8.0 - 400.0);
}

#[test]
fn a_centre_within_a_pixel_of_the_dock_counts_as_docked() {
    let docked = resolve(
        &frame(),
        "terminal-panel",
        bar(900.0, 28.0),
        800,
        500,
        Some(914.9),
    )
    .unwrap();
    assert!(docked.geometry.docked);
    let moved = resolve(
        &frame(),
        "terminal-panel",
        bar(900.0, 28.0),
        800,
        500,
        Some(915.0),
    )
    .unwrap();
    assert!(!moved.geometry.docked);
}

#[test]
fn the_centered_search_panel_uses_the_eye_line_and_the_work_area_middle() {
    let resolved = resolve(
        &frame(),
        "search-panel",
        Anchor::WorkAreaCenter,
        720,
        560,
        None,
    )
    .unwrap();
    assert_eq!(resolved.geometry.anchor_label, "screen center");
    assert_eq!(resolved.geometry.center_x, 960.0);
    assert_eq!(
        resolved.rect,
        PxRect {
            left: 600,
            top: 270,
            right: 1320,
            bottom: 830
        }
    );
    // The height shrinks to the room below the eye line rather than the panel sliding up.
    let mut short = frame();
    short.work_bottom = 500;
    let squeezed = resolve(
        &short,
        "search-panel",
        Anchor::WorkAreaCenter,
        720,
        900,
        None,
    )
    .unwrap();
    assert_eq!(squeezed.rect.top, 270);
    assert_eq!(squeezed.geometry.height, 500 - 270 - 8);
}

#[test]
fn scale_and_a_negative_monitor_origin_convert_to_physical_px() {
    let frame = Frame {
        scale: 1.25,
        monitor_left: -2400,
        monitor_top: -100,
        monitor_height: 1200,
        bar_left: -2400,
        bar_bottom: -100 + 50,
        work_left: -2400,
        work_right: -2400 + 2400,
        work_bottom: -100 + 1150,
    };
    // Logical work width 1920; bar item at 1000..1028.
    let resolved = resolve(
        &frame,
        "speech-history-panel",
        bar(1000.0, 28.0),
        360,
        430,
        None,
    )
    .unwrap();
    let g = &resolved.geometry;
    assert_eq!(g.work_left, 0.0);
    assert_eq!(g.work_right, 1920.0);
    assert_eq!(g.center_x, 1014.0);
    assert_eq!(
        resolved.rect.left,
        -2400 + ((1014.0_f64 - 180.0) * 1.25).round() as i32
    );
    assert_eq!(resolved.rect.right - resolved.rect.left, 450);
    assert_eq!(
        resolved.rect.bottom - resolved.rect.top,
        (430.0_f64 * 1.25).round() as i32
    );
    assert_eq!(resolved.rect.top, -50);
}

#[test]
fn unknown_labels_are_unauthorized() {
    for label in ["top-bar", "audio-panel", "network-card", "nope", ""] {
        let error = resolve(&frame(), label, Anchor::WorkAreaCenter, 400, 400, None).unwrap_err();
        assert_eq!(error.code, IpcErrorCode::Unauthorized, "{label}");
    }
}

#[test]
fn the_report_carries_bounds_and_ceilings() {
    let resolved = resolve(&frame(), "island-panel", bar(900.0, 28.0), 380, 600, None).unwrap();
    let g = &resolved.geometry;
    assert_eq!(g.bounds, bounds::bounds_for("island-panel").unwrap());
    // Table max is 1600x1200; the work area (1920 wide, 1040 - 40 top - 8 margin = 992 tall) clamps the height.
    assert_eq!((g.bounds.max_width, g.bounds.max_height), (1600, 1200));
    assert_eq!((g.max_width, g.max_height), (1600, 992));
    assert_eq!((g.work_left, g.work_right), (0.0, 1920.0));
}

fn geometry(label: &str, request_center: f64, width: u32, height: u32) -> PanelGeometry {
    resolve(
        &frame(),
        label,
        bar(900.0, 28.0),
        width,
        height,
        Some(request_center),
    )
    .unwrap()
    .geometry
}

#[test]
fn a_docked_commit_omits_the_centre_and_a_moved_one_rounds_it() {
    let docked = geometry("terminal-panel", 914.0, 800, 500);
    assert_eq!(
        record_of("terminal-panel", &docked),
        StoredPanel {
            width: 800,
            height: 500,
            center_x: None
        }
    );
    let moved = geometry("terminal-panel", 1200.6, 800, 500);
    assert_eq!(
        record_of("terminal-panel", &moved),
        StoredPanel {
            width: 800,
            height: 500,
            center_x: Some(1201)
        }
    );
}

#[test]
fn a_commit_never_stores_a_size_below_the_panel_minimum() {
    let mut narrow = frame();
    narrow.work_right = 400;
    let g = resolve(
        &narrow,
        "terminal-panel",
        bar(300.0, 28.0),
        860,
        520,
        Some(200.0),
    )
    .unwrap()
    .geometry;
    assert_eq!(g.width, 384);
    let record = record_of("terminal-panel", &g);
    assert_eq!(record.width, 480);
    let value = store::merged(&Default::default(), "terminal-panel", record).unwrap();
    assert!(store::validate(&value).is_ok());
}

#[test]
fn the_request_rejects_unknown_fields_and_reads_camel_case() {
    let ok: SetPanelGeometryRequest =
        serde_json::from_str(r#"{"centerX":12.5,"width":400,"height":300,"commit":true}"#).unwrap();
    assert_eq!(
        (ok.center_x, ok.width, ok.height, ok.commit),
        (12.5, 400, 300, true)
    );
    for bad in [
        r#"{"centerX":1,"width":400,"height":300,"commit":true,"label":"x"}"#,
        r#"{"centerX":1,"width":400,"height":300}"#,
        r#"{"centerX":1,"width":-4,"height":300,"commit":true}"#,
    ] {
        assert!(
            serde_json::from_str::<SetPanelGeometryRequest>(bad).is_err(),
            "{bad}"
        );
    }
}

#[test]
fn the_command_is_granted_to_exactly_the_seven_panels() {
    for label in bounds::labels() {
        assert!(
            crate::ipc::policy::authorize_label(label, COMMAND).is_ok(),
            "{label}"
        );
    }
    for label in [
        "top-bar",
        "bottom-bar",
        "tray-panel",
        "audio-panel",
        "network-card",
        "unknown",
    ] {
        let error = crate::ipc::policy::authorize_label(label, COMMAND).unwrap_err();
        assert_eq!(error.code, IpcErrorCode::Unauthorized, "{label}");
    }
}

#[test]
fn the_anchor_map_remembers_the_last_show_per_panel() {
    remember_anchor("speech-history-panel", bar(10.0, 20.0));
    remember_anchor("process-manager", bar(0.0, 0.0));
    remember_anchor("speech-history-panel", bar(30.0, 40.0));
    assert_eq!(last_anchor("speech-history-panel"), bar(30.0, 40.0));
    assert_eq!(last_anchor("process-manager"), bar(0.0, 0.0));
    assert_eq!(last_anchor("never-shown"), Anchor::WorkAreaCenter);
}

fn rec(width: u32, height: u32) -> StoredPanel {
    StoredPanel {
        width,
        height,
        center_x: None,
    }
}

fn recorder() -> (
    Arc<Mutex<Vec<(&'static str, StoredPanel)>>>,
    impl Fn(&'static str, StoredPanel) + Clone,
) {
    let saved = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&saved);
    (saved, move |label, record| {
        sink.lock().unwrap().push((label, record));
    })
}

fn pending() -> Pending {
    Mutex::new(HashMap::new())
}

#[test]
fn two_back_to_back_commits_end_with_the_latest_saved_per_panel() {
    let pending = pending();
    let save_lock = Mutex::new(());
    let (saved, save) = recorder();
    queue_record(&pending, "island-panel", rec(400, 620));
    queue_record(&pending, "island-panel", rec(700, 880));
    queue_record(&pending, "terminal-panel", rec(900, 500));
    // Both blocking tasks run: the first saves the newest of each panel, the second finds nothing to do.
    save_latest(&pending, &save_lock, &save);
    save_latest(&pending, &save_lock, &save);
    let mut saved = saved.lock().unwrap().clone();
    saved.sort_by_key(|(label, _)| *label);
    assert_eq!(
        saved,
        vec![
            ("island-panel", rec(700, 880)),
            ("terminal-panel", rec(900, 500))
        ]
    );
}

#[test]
fn an_older_task_that_runs_last_cannot_overwrite_a_newer_record() {
    let pending = pending();
    let save_lock = Mutex::new(());
    let (saved, save) = recorder();
    queue_record(&pending, "island-panel", rec(400, 620));
    save_latest(&pending, &save_lock, &save);
    queue_record(&pending, "island-panel", rec(700, 880));
    save_latest(&pending, &save_lock, &save);
    // The first commit's task arrives late: nothing newer than what was saved is pending.
    save_latest(&pending, &save_lock, &save);
    assert_eq!(
        *saved.lock().unwrap(),
        vec![
            ("island-panel", rec(400, 620)),
            ("island-panel", rec(700, 880))
        ]
    );
}

#[test]
fn concurrent_tasks_save_in_a_serialised_order_and_the_latest_wins() {
    let pending = Arc::new(pending());
    let save_lock = Arc::new(Mutex::new(()));
    let (saved, save) = recorder();
    for step in 0..20u32 {
        queue_record(&pending, "terminal-panel", rec(480 + step, 240));
    }
    let workers: Vec<_> = (0..4)
        .map(|_| {
            let (pending, save_lock, save) =
                (Arc::clone(&pending), Arc::clone(&save_lock), save.clone());
            std::thread::spawn(move || save_latest(&pending, &save_lock, &save))
        })
        .collect();
    for worker in workers {
        worker.join().unwrap();
    }
    assert_eq!(
        *saved.lock().unwrap(),
        vec![("terminal-panel", rec(499, 240))]
    );
}
