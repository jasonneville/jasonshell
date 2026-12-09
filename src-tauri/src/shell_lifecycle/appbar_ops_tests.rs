//! Tests for `appbar_ops`: the real `apply`/`verify_only`/`apply_layout`/
//! `rehide_with` code paths against scripted desktops, including uncooperative
//! ones (writes that do not stick, settings that disagree with the runtime).

use super::*;
use crate::explorer::ExplorerTaskbarIdentity;
use crate::shell_lifecycle::window::registered_message_ids;
use std::cell::Cell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;

fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
    RECT {
        left,
        top,
        right,
        bottom,
    }
}

const TOP_HWND: isize = 10;
const BOTTOM_HWND: isize = 20;

fn hwnd(value: isize) -> HWND {
    HWND(value as *mut _)
}

fn monitor_1080() -> RECT {
    rect(0, 0, 1920, 1080)
}

fn layout_for(monitor: RECT, dpi: u32, heights: (f64, f64)) -> ShellSurfaceLayout {
    let (top, bottom) = target_rects(monitor, dpi, heights.0, heights.1);
    ShellSurfaceLayout {
        monitor_rect: monitor,
        top_hwnd: TOP_HWND,
        bottom_hwnd: BOTTOM_HWND,
        top_rect: top,
        bottom_rect: bottom,
    }
}

fn runtime_for(
    layout: ShellSurfaceLayout,
    heights: Option<(f64, f64)>,
    fullscreen: FullscreenAppBarState,
) -> Mutex<ShellRuntimeState> {
    let mut state = ShellRuntimeState::default();
    state.activation_phase = ActivationPhase::CommittedReserved;
    state.shell_layout = Some(layout);
    state.bar_heights_logical = heights;
    state.fullscreen_state = fullscreen;
    state.baseline_work_area = Some(rect(0, 0, 1920, 1040));
    state.registered_appbars = vec![TOP_HWND, BOTTOM_HWND];
    Mutex::new(state)
}

type Hook = Box<dyn FnMut(usize)>;

struct Fake {
    geometry: PrimaryGeometry,
    settings: (f64, f64),
    work_area: RECT,
    work_area_sticks: bool,
    windows: HashMap<isize, RECT>,
    query_override: HashMap<isize, RECT>,
    reserve_override: HashMap<isize, RECT>,
    clock: Rc<Cell<Instant>>,
    live: Vec<ExplorerTaskbarSnapshot>,
    exit: Rc<Cell<bool>>,
    exit_after_reserves: Option<usize>,
    on_reserve: Option<Hook>,
    reserves: usize,
    // recorded effects
    calls: Vec<String>,
    registered: Vec<isize>,
    unregistered: Vec<isize>,
    reserved: Vec<RECT>,
    set_areas: Vec<RECT>,
    moved: Vec<(isize, RECT)>,
    rebased: Vec<(RECT, RECT)>,
    committed_bottoms: Vec<i32>,
    parked: usize,
}

impl Fake {
    fn for_layout(layout: &ShellSurfaceLayout, dpi: u32) -> Self {
        let mut windows = HashMap::new();
        windows.insert(TOP_HWND, layout.top_rect);
        windows.insert(BOTTOM_HWND, layout.bottom_rect);
        Self {
            geometry: PrimaryGeometry {
                monitor_rect: layout.monitor_rect,
                dpi,
            },
            settings: (23.4, 32.4),
            work_area: reserved_work_area(layout.monitor_rect, layout.top_rect, layout.bottom_rect),
            work_area_sticks: true,
            windows,
            query_override: HashMap::new(),
            reserve_override: HashMap::new(),
            clock: Rc::new(Cell::new(Instant::now())),
            live: Vec::new(),
            exit: Rc::new(Cell::new(false)),
            exit_after_reserves: None,
            on_reserve: None,
            reserves: 0,
            calls: Vec::new(),
            registered: Vec::new(),
            unregistered: Vec::new(),
            reserved: Vec::new(),
            set_areas: Vec::new(),
            moved: Vec::new(),
            rebased: Vec::new(),
            committed_bottoms: Vec::new(),
            parked: 0,
        }
    }

    fn wrote_anything(&self) -> bool {
        !(self.reserved.is_empty()
            && self.set_areas.is_empty()
            && self.moved.is_empty()
            && self.registered.is_empty()
            && self.unregistered.is_empty())
    }
}

impl Desktop for Fake {
    fn primary_geometry(&mut self) -> AppResult<PrimaryGeometry> {
        Ok(self.geometry)
    }
    fn settings_heights(&mut self) -> (f64, f64) {
        self.calls.push("settings".into());
        self.settings
    }
    fn register(&mut self, hwnd: HWND, tolerate_stale: bool) -> AppResult<()> {
        self.calls
            .push(format!("register tolerate={tolerate_stale}"));
        self.registered.push(hwnd.0 as isize);
        Ok(())
    }
    fn unregister(&mut self, hwnd: HWND) -> AppResult<()> {
        self.unregistered.push(hwnd.0 as isize);
        Ok(())
    }
    fn query_pos(&mut self, hwnd: HWND, _: AppBarEdge, desired: RECT) -> AppResult<RECT> {
        Ok(self
            .query_override
            .get(&(hwnd.0 as isize))
            .copied()
            .unwrap_or(desired))
    }
    fn reserve(&mut self, hwnd: HWND, _: AppBarEdge, desired: RECT) -> AppResult<RECT> {
        self.reserves += 1;
        self.reserved.push(desired);
        let desired = self
            .reserve_override
            .get(&(hwnd.0 as isize))
            .copied()
            .unwrap_or(desired);
        if let Some(limit) = self.exit_after_reserves {
            if self.reserves >= limit {
                self.exit.set(true);
            }
        }
        if let Some(hook) = self.on_reserve.as_mut() {
            hook(self.reserves);
        }
        Ok(desired)
    }
    fn window_rect(&mut self, hwnd: HWND) -> AppResult<WindowRectSnapshot> {
        let r = self.windows[&(hwnd.0 as isize)];
        Ok(WindowRectSnapshot {
            left: r.left,
            top: r.top,
            right: r.right,
            bottom: r.bottom,
            width: r.right - r.left,
            height: r.bottom - r.top,
        })
    }
    fn move_window(&mut self, hwnd: HWND, rect: RECT) -> AppResult<()> {
        self.moved.push((hwnd.0 as isize, rect));
        self.windows.insert(hwnd.0 as isize, rect);
        Ok(())
    }
    fn park(&mut self, _: ShellSurfaceLayout) -> AppResult<()> {
        self.parked += 1;
        Ok(())
    }
    fn work_area(&mut self) -> AppResult<RECT> {
        Ok(self.work_area)
    }
    fn set_work_area(&mut self, rect: RECT) -> AppResult<()> {
        self.set_areas.push(rect);
        if self.work_area_sticks {
            self.work_area = rect;
        }
        Ok(())
    }
    fn live_taskbars(&mut self) -> Vec<ExplorerTaskbarSnapshot> {
        self.live.clone()
    }
    fn rebase_owned_taskbars(&mut self, old: RECT, new: RECT) {
        self.rebased.push((old, new));
    }
    fn layout_committed(&mut self, bottom_top: i32) {
        self.committed_bottoms.push(bottom_top);
    }
}

fn run(fake: &mut Fake, runtime: &Mutex<ShellRuntimeState>, force: bool) -> Outcome {
    let exit = fake.exit.clone();
    let exit_fn = move || exit.get();
    let clock = fake.clock.clone();
    let now_fn = move || clock.get();
    let env = Env {
        runtime,
        exit_accepted: &exit_fn,
        now: &now_fn,
    };
    apply_with(fake, &env, force)
}

fn committed_layout(runtime: &Mutex<ShellRuntimeState>) -> ShellSurfaceLayout {
    runtime.lock().unwrap().shell_layout.unwrap()
}

// ------------------------------------------------------------------- H1

#[test]
fn drag_resize_committed_but_unsaved_is_not_snapped_back() {
    // The user dragged the bars to 30/40 logical px; the settings file still
    // holds the pre-drag 23.4/32.4 because it is written on pointer-up.
    let layout = layout_for(monitor_1080(), 96, (30.0, 40.0));
    let runtime = runtime_for(layout, Some((30.0, 40.0)), FullscreenAppBarState::Reserved);
    let mut fake = Fake::for_layout(&layout, 96);
    fake.settings = (23.4, 32.4);

    // The drag's own SPI_SETWORKAREA / ABM_SETPOS echo arrives as WorkAreaChanged.
    let outcome = run(&mut fake, &runtime, false);

    assert_eq!(outcome, Outcome::Unchanged);
    assert!(!fake.wrote_anything(), "no ABM/SPI/move: {:?}", fake.calls);
    assert!(
        !fake.calls.contains(&"settings".to_string()),
        "the settings file must not even be consulted when heights are committed"
    );
    assert_eq!(
        rect_thickness(committed_layout(&runtime).top_rect, AppBarEdge::Top),
        30
    );
}

#[test]
fn settings_are_only_a_fallback_before_anything_is_committed() {
    let layout = layout_for(monitor_1080(), 96, (30.0, 40.0));
    let runtime = runtime_for(layout, None, FullscreenAppBarState::Reserved);
    let mut fake = Fake::for_layout(&layout, 96);
    fake.settings = (30.0, 40.0);
    assert_eq!(run(&mut fake, &runtime, false), Outcome::Unchanged);
    assert!(fake.calls.contains(&"settings".to_string()));

    // A different persisted height with no committed heights does re-reserve.
    let runtime = runtime_for(layout, None, FullscreenAppBarState::Reserved);
    let mut fake = Fake::for_layout(&layout, 96);
    fake.settings = (23.4, 32.4);
    assert_eq!(run(&mut fake, &runtime, false), Outcome::Changed);
}

#[test]
fn resolve_heights_prefers_the_runtime() {
    assert_eq!(resolve_heights(Some((1.0, 2.0)), || (9.0, 9.0)), (1.0, 2.0));
    assert_eq!(resolve_heights(None, || (9.0, 8.0)), (9.0, 8.0));
}

#[test]
fn resize_bookkeeping_keeps_the_other_bar_and_derives_missing_heights() {
    let layout = layout_for(monitor_1080(), 144, (23.4, 32.4));
    let top = heights_after_resize(
        Some((23.4, 32.4)),
        &layout,
        1.5,
        ShellBarResizeEdge::Top,
        40.0,
    );
    assert_eq!(top, (40.0, 32.4));
    // Nothing committed yet: the untouched bar is derived from the layout.
    let bottom = heights_after_resize(None, &layout, 1.5, ShellBarResizeEdge::Bottom, 50.0);
    assert_eq!(bottom.1, 50.0);
    assert!((bottom.0 - 23.0).abs() < 1.0, "{bottom:?}");
}

// ---------------------------------------------------------- display / DPI

#[test]
fn dpi_change_re_reserves_with_the_new_thickness_and_commits_it() {
    let layout = layout_for(monitor_1080(), 96, (23.4, 32.4));
    let runtime = runtime_for(layout, Some((23.4, 32.4)), FullscreenAppBarState::Reserved);
    let mut fake = Fake::for_layout(&layout, 144);
    fake.windows.insert(TOP_HWND, layout.top_rect);

    assert_eq!(run(&mut fake, &runtime, false), Outcome::Changed);

    assert_eq!(fake.reserved.len(), 2);
    assert_eq!(rect_thickness(fake.reserved[0], AppBarEdge::Top), 35);
    assert_eq!(rect_thickness(fake.reserved[1], AppBarEdge::Bottom), 49);
    let committed = committed_layout(&runtime);
    assert_eq!(rect_thickness(committed.top_rect, AppBarEdge::Top), 35);
    assert_eq!(fake.committed_bottoms, vec![committed.bottom_rect.top]);
    assert!(fake.rebased.is_empty(), "same monitor: nothing to rebase");
    // And it settles: the next pass is a read-only no-op.
    let calls_before = fake.reserved.len() + fake.set_areas.len() + fake.moved.len();
    fake.work_area = reserved_work_area(
        committed.monitor_rect,
        committed.top_rect,
        committed.bottom_rect,
    );
    assert_eq!(run(&mut fake, &runtime, false), Outcome::Unchanged);
    assert_eq!(
        fake.reserved.len() + fake.set_areas.len() + fake.moved.len(),
        calls_before
    );
}

fn primary_taskbar(
    hwnd: isize,
    pid: u32,
    monitor: RECT,
    rect: RECT,
    edge: TaskbarEdge,
) -> ExplorerTaskbarSnapshot {
    ExplorerTaskbarSnapshot {
        identity: ExplorerTaskbarIdentity {
            hwnd,
            process_id: pid,
            class_name: ExplorerTaskbarClass::Primary,
        },
        monitor_rect: monitor,
        taskbar_rect: rect,
        edge,
        originally_visible: true,
        hidden_by_jasonshell: false,
    }
}

#[test]
fn resolution_change_rebases_owned_taskbars_and_refreshes_the_baseline() {
    let layout = layout_for(monitor_1080(), 96, (23.4, 32.4));
    let runtime = runtime_for(layout, Some((23.4, 32.4)), FullscreenAppBarState::Reserved);
    let big = rect(0, 0, 2560, 1440);
    let mut fake = Fake::for_layout(&layout, 96);
    fake.geometry.monitor_rect = big;
    fake.live = vec![primary_taskbar(
        7,
        100,
        big,
        rect(0, 1400, 2560, 1440),
        TaskbarEdge::Bottom,
    )];

    assert_eq!(run(&mut fake, &runtime, false), Outcome::Changed);

    assert_eq!(fake.rebased, vec![(monitor_1080(), big)]);
    let state = runtime.lock().unwrap();
    assert_eq!(state.shell_layout.unwrap().monitor_rect, big);
    assert_eq!(state.baseline_work_area, Some(rect(0, 0, 2560, 1400)));
}

#[test]
fn released_fullscreen_state_only_refreshes_geometry_and_reparks() {
    let layout = layout_for(monitor_1080(), 96, (23.4, 32.4));
    let runtime = runtime_for(layout, Some((23.4, 32.4)), FullscreenAppBarState::Parked);
    let big = rect(0, 0, 2560, 1440);
    let mut fake = Fake::for_layout(&layout, 96);
    fake.geometry.monitor_rect = big;

    assert_eq!(run(&mut fake, &runtime, false), Outcome::Changed);

    assert!(
        fake.reserved.is_empty() && fake.registered.is_empty(),
        "no AppBar calls while released"
    );
    assert_eq!(fake.parked, 1);
    assert_eq!(committed_layout(&runtime).monitor_rect, big);
    assert_eq!(fake.rebased, vec![(monitor_1080(), big)]);
}

// ------------------------------------------------------------ verify only

#[test]
fn a_more_restrictive_work_area_is_never_erased() {
    let layout = layout_for(monitor_1080(), 96, (23.4, 32.4));
    let runtime = runtime_for(layout, Some((23.4, 32.4)), FullscreenAppBarState::Reserved);
    let mut fake = Fake::for_layout(&layout, 96);
    // A foreign AppBar took 40 px at the bottom as well.
    fake.work_area = rect(0, layout.top_rect.bottom, 1920, layout.bottom_rect.top - 40);
    assert_eq!(run(&mut fake, &runtime, false), Outcome::Unchanged);
    assert!(fake.set_areas.is_empty());
}

#[test]
fn a_work_area_that_lost_our_space_is_repaired_once_and_reported_as_repaired() {
    let layout = layout_for(monitor_1080(), 96, (23.4, 32.4));
    let runtime = runtime_for(layout, Some((23.4, 32.4)), FullscreenAppBarState::Reserved);
    let mut fake = Fake::for_layout(&layout, 96);
    fake.work_area = rect(60, 0, 1920, 1080); // foreign left AppBar, our space gone
    assert_eq!(run(&mut fake, &runtime, false), Outcome::Repaired);
    assert_eq!(fake.set_areas.len(), 1);
    assert_eq!(fake.set_areas[0].left, 60, "foreign left reservation kept");
    assert_eq!(fake.set_areas[0].top, layout.top_rect.bottom);
    assert!(
        fake.moved.is_empty(),
        "a work-area repair must not move (or close popups for) the bars"
    );
    assert_eq!(runtime.lock().unwrap().work_area_repair_failures, 0);
}

#[test]
fn an_uncooperative_desktop_stops_the_rewrite_loop() {
    let layout = layout_for(monitor_1080(), 96, (23.4, 32.4));
    let runtime = runtime_for(layout, Some((23.4, 32.4)), FullscreenAppBarState::Reserved);
    let mut fake = Fake::for_layout(&layout, 96);
    fake.work_area = rect(0, 0, 1920, 1080);
    fake.work_area_sticks = false; // every SPI write is silently ignored

    let outcomes: Vec<_> = (0..6).map(|_| run(&mut fake, &runtime, false)).collect();

    assert_eq!(fake.set_areas.len(), MAX_FAILED_WORK_AREA_REPAIRS as usize);
    assert_eq!(&outcomes[..2], &[Outcome::Repaired, Outcome::Repaired]);
    assert!(
        outcomes[2..].iter().all(|o| *o == Outcome::Unchanged),
        "{outcomes:?}"
    );
}

#[test]
fn a_geometry_change_re_arms_work_area_repairs() {
    let layout = layout_for(monitor_1080(), 96, (23.4, 32.4));
    let runtime = runtime_for(layout, Some((23.4, 32.4)), FullscreenAppBarState::Reserved);
    runtime.lock().unwrap().work_area_repair_failures = MAX_FAILED_WORK_AREA_REPAIRS;
    let mut fake = Fake::for_layout(&layout, 144);
    assert_eq!(run(&mut fake, &runtime, false), Outcome::Changed);
    assert_eq!(runtime.lock().unwrap().work_area_repair_failures, 0);
}

#[test]
fn a_displaced_bar_is_moved_back_without_touching_appbar_state() {
    let layout = layout_for(monitor_1080(), 96, (23.4, 32.4));
    let runtime = runtime_for(layout, Some((23.4, 32.4)), FullscreenAppBarState::Reserved);
    let mut fake = Fake::for_layout(&layout, 96);
    // tao applied its own WM_DPICHANGED rectangle to the top bar.
    fake.windows.insert(TOP_HWND, rect(0, 0, 1000, 80));
    assert_eq!(run(&mut fake, &runtime, false), Outcome::Changed);
    assert_eq!(fake.moved.len(), 2);
    assert!(fake.reserved.is_empty() && fake.set_areas.is_empty());
}

#[test]
fn another_appbar_claiming_space_triggers_a_fresh_reservation() {
    let layout = layout_for(monitor_1080(), 96, (23.4, 32.4));
    let runtime = runtime_for(layout, Some((23.4, 32.4)), FullscreenAppBarState::Reserved);
    let mut fake = Fake::for_layout(&layout, 96);
    // ABM_QUERYPOS now proposes a position pushed down by a foreign top AppBar.
    fake.query_override
        .insert(TOP_HWND, rect(0, 30, 1920, 30 + 23));
    // SETPOS still commits the very same rectangles, so nothing actually changed.
    assert_eq!(run(&mut fake, &runtime, false), Outcome::Unchanged);
    assert_eq!(fake.reserved.len(), 2, "re-reserved after the re-query");
}

#[test]
fn a_foreign_appbar_that_really_moves_us_is_a_change() {
    let layout = layout_for(monitor_1080(), 96, (23.4, 32.4));
    let runtime = runtime_for(layout, Some((23.4, 32.4)), FullscreenAppBarState::Reserved);
    let mut fake = Fake::for_layout(&layout, 96);
    // Both QUERYPOS and SETPOS now say the top bar must sit 30 px lower.
    let lowered = rect(0, 30, 1920, 30 + 23);
    fake.query_override.insert(TOP_HWND, lowered);
    fake.reserve_override.insert(TOP_HWND, lowered);
    assert_eq!(run(&mut fake, &runtime, false), Outcome::Changed);
    assert_eq!(committed_layout(&runtime).top_rect, lowered);
    // Converged: the next pass is a read-only no-op.
    fake.windows.insert(TOP_HWND, lowered);
    fake.work_area = reserved_work_area(
        monitor_1080(),
        lowered,
        committed_layout(&runtime).bottom_rect,
    );
    let reserves = fake.reserved.len();
    assert_eq!(run(&mut fake, &runtime, false), Outcome::Unchanged);
    assert_eq!(fake.reserved.len(), reserves);
}

// ---------------------------------------------- QUERYPOS convergence latch

fn secs(n: u64) -> Duration {
    Duration::from_secs(n)
}

#[test]
fn a_reserve_that_disagrees_with_query_pos_is_attempted_once_not_forever() {
    // R4: ABM_SETPOS commits the desired rectangles but ABM_QUERYPOS keeps
    // proposing a different position (for example a foreign auto-hide bar).
    let layout = layout_for(monitor_1080(), 96, (23.4, 32.4));
    let runtime = runtime_for(layout, Some((23.4, 32.4)), FullscreenAppBarState::Reserved);
    let mut fake = Fake::for_layout(&layout, 96);
    fake.query_override
        .insert(TOP_HWND, rect(0, 12, 1920, 12 + 23));

    assert_eq!(run(&mut fake, &runtime, false), Outcome::Unchanged);
    assert_eq!(fake.reserved.len(), 2);
    assert!(runtime.lock().unwrap().query_latch.is_some());
    let (areas_after_first, moves_after_first) = (fake.set_areas.len(), fake.moved.len());

    // Same disagreement, any amount of later notifications: no more rewrites.
    for step in 1..=50 {
        fake.clock.set(fake.clock.get() + secs(step));
        assert_eq!(run(&mut fake, &runtime, false), Outcome::Unchanged);
    }
    assert_eq!(fake.reserved.len(), 2, "latched: no further ABM_SETPOS");
    assert_eq!(
        (fake.set_areas.len(), fake.moved.len()),
        (areas_after_first, moves_after_first),
        "no further SPI writes or window moves either"
    );
}

#[test]
fn a_changing_disagreement_is_rate_limited_with_a_growing_cooldown() {
    let layout = layout_for(monitor_1080(), 96, (23.4, 32.4));
    let runtime = runtime_for(layout, Some((23.4, 32.4)), FullscreenAppBarState::Reserved);
    let mut fake = Fake::for_layout(&layout, 96);
    let start = fake.clock.get();
    let mut reservations_at = Vec::new();
    // The proposal moves on every pass (a churning foreign AppBar); sample 5 minutes.
    for second in 0..300u64 {
        fake.clock.set(start + secs(second));
        fake.query_override.insert(
            TOP_HWND,
            rect(0, 5 + (second % 40) as i32, 1920, 28 + (second % 40) as i32),
        );
        let before = fake.reserved.len();
        run(&mut fake, &runtime, false);
        if fake.reserved.len() > before {
            reservations_at.push(second);
        }
    }
    // 0, +5, +10(→15), +20(→35), +40(→75), then every 60 s: far fewer than 300.
    assert_eq!(
        &reservations_at[..4],
        &[0, 5, 15, 35],
        "{reservations_at:?}"
    );
    assert!(
        reservations_at
            .windows(2)
            .all(|pair| pair[1] - pair[0] <= 60),
        "{reservations_at:?}"
    );
    assert!(reservations_at.len() <= 10, "{reservations_at:?}");
    let gaps: Vec<_> = reservations_at.windows(2).map(|p| p[1] - p[0]).collect();
    assert!(
        gaps.windows(2).all(|g| g[1] >= g[0]),
        "cooldown never shrinks: {gaps:?}"
    );
    assert_eq!(next_query_cooldown(None), 5);
    assert_eq!(next_query_cooldown(Some(40)), 60);
    assert_eq!(next_query_cooldown(Some(60)), 60);
}

#[test]
fn display_or_dpi_change_rearms_the_latch() {
    let layout = layout_for(monitor_1080(), 96, (23.4, 32.4));
    let runtime = runtime_for(layout, Some((23.4, 32.4)), FullscreenAppBarState::Reserved);
    let mut fake = Fake::for_layout(&layout, 96);
    fake.query_override
        .insert(TOP_HWND, rect(0, 12, 1920, 12 + 23));
    run(&mut fake, &runtime, false);
    assert!(runtime.lock().unwrap().query_latch.is_some());
    // A DPI change re-reserves for real and clears the latch.
    fake.geometry.dpi = 144;
    assert_eq!(run(&mut fake, &runtime, false), Outcome::Changed);
    assert!(runtime.lock().unwrap().query_latch.is_none());
}

#[test]
fn a_resolved_disagreement_forgets_the_latch() {
    let layout = layout_for(monitor_1080(), 96, (23.4, 32.4));
    let runtime = runtime_for(layout, Some((23.4, 32.4)), FullscreenAppBarState::Reserved);
    let mut fake = Fake::for_layout(&layout, 96);
    fake.query_override
        .insert(TOP_HWND, rect(0, 12, 1920, 12 + 23));
    run(&mut fake, &runtime, false);
    assert!(runtime.lock().unwrap().query_latch.is_some());
    fake.query_override.clear();
    fake.clock.set(fake.clock.get() + secs(1));
    assert_eq!(run(&mut fake, &runtime, false), Outcome::Unchanged);
    assert!(runtime.lock().unwrap().query_latch.is_none());
}

// ------------------------------------------------------ force registration

#[test]
fn explorer_restart_registers_afresh_without_removing_stale_registrations() {
    let layout = layout_for(monitor_1080(), 96, (23.4, 32.4));
    let runtime = runtime_for(layout, Some((23.4, 32.4)), FullscreenAppBarState::Reserved);
    let mut fake = Fake::for_layout(&layout, 96);
    assert_eq!(run(&mut fake, &runtime, true), Outcome::Changed);
    assert_eq!(fake.registered, vec![TOP_HWND, BOTTOM_HWND]);
    assert!(
        fake.unregistered.is_empty(),
        "no ABM_REMOVE for stale tracking"
    );
    assert!(fake.calls.iter().all(|c| !c.contains("tolerate=false")));
    let mut tracked = runtime.lock().unwrap().registered_appbars.clone();
    tracked.sort_unstable();
    assert_eq!(
        tracked,
        vec![TOP_HWND, BOTTOM_HWND],
        "tracked exactly once each"
    );
}

// -------------------------------------------------------------- exit races

#[test]
fn exit_accepted_before_the_run_skips_everything() {
    let layout = layout_for(monitor_1080(), 144, (23.4, 32.4));
    let runtime = runtime_for(layout, Some((23.4, 32.4)), FullscreenAppBarState::Reserved);
    let mut fake = Fake::for_layout(&layout, 96);
    fake.exit.set(true);
    assert_eq!(run(&mut fake, &runtime, true), Outcome::Skipped);
    assert!(!fake.wrote_anything());
}

#[test]
fn exit_during_reserve_unregisters_and_leaves_the_work_area_on_the_baseline() {
    let layout = layout_for(monitor_1080(), 96, (23.4, 32.4));
    let runtime = runtime_for(layout, Some((23.4, 32.4)), FullscreenAppBarState::Reserved);
    let mut fake = Fake::for_layout(&layout, 96);
    fake.exit_after_reserves = Some(1); // exit accepted while reserving the top bar

    assert_eq!(run(&mut fake, &runtime, true), Outcome::Skipped);

    assert_eq!(fake.reserved.len(), 1, "no further reservation after exit");
    assert_eq!(
        fake.unregistered,
        vec![TOP_HWND],
        "what this attempt registered is released"
    );
    assert!(
        fake.set_areas == vec![rect(0, 0, 1920, 1040)] || fake.set_areas.is_empty(),
        "never a reserved work area after exit, at most the baseline: {:?}",
        fake.set_areas
    );
    assert!(fake.moved.is_empty());
    assert_eq!(
        runtime.lock().unwrap().registered_appbars.len(),
        0,
        "stale tracking was dropped, not re-added"
    );
}

#[test]
fn exit_after_the_work_area_write_restores_the_baseline() {
    let layout = layout_for(monitor_1080(), 96, (23.4, 32.4));
    let runtime = runtime_for(layout, Some((23.4, 32.4)), FullscreenAppBarState::Reserved);
    let mut fake = Fake::for_layout(&layout, 96);
    fake.exit_after_reserves = Some(2); // exit accepted by the second reserve
    assert_eq!(run(&mut fake, &runtime, true), Outcome::Skipped);
    assert_eq!(fake.unregistered.len(), 2, "both registrations released");
    assert!(fake.moved.is_empty(), "no window moves after exit");
    assert!(
        !fake
            .set_areas
            .iter()
            .any(|area| *area
                == reserved_work_area(monitor_1080(), layout.top_rect, layout.bottom_rect)),
        "the reserved area must not be applied after exit: {:?}",
        fake.set_areas
    );
}

#[test]
fn a_resize_committed_during_the_attempt_wins_and_the_work_area_is_left_alone() {
    let layout = layout_for(monitor_1080(), 96, (23.4, 32.4));
    let runtime = Rc::new(runtime_for(
        layout,
        Some((23.4, 32.4)),
        FullscreenAppBarState::Reserved,
    ));
    let mut fake = Fake::for_layout(&layout, 144); // DPI change makes this a re-reserve
    let resized = layout_for(monitor_1080(), 96, (40.0, 32.4));
    let hook_runtime = Rc::clone(&runtime);
    fake.on_reserve = Some(Box::new(move |count| {
        if count == 1 {
            // A drag-resize commits while we are mid-flight.
            hook_runtime.lock().unwrap().shell_layout = Some(resized);
        }
    }));

    assert_eq!(run(&mut fake, &runtime, false), Outcome::Busy);

    assert!(
        fake.set_areas.is_empty(),
        "the resize owns the work area now"
    );
    assert_eq!(
        committed_layout(&runtime).top_rect,
        resized.top_rect,
        "our stale layout must not overwrite the resize"
    );
}

#[test]
fn busy_runtime_lock_reports_busy_instead_of_blocking() {
    let layout = layout_for(monitor_1080(), 96, (23.4, 32.4));
    let runtime = runtime_for(layout, Some((23.4, 32.4)), FullscreenAppBarState::Reserved);
    let mut fake = Fake::for_layout(&layout, 96);
    let _held = runtime.lock().unwrap(); // a resize command holds it
                                         // try_lock on the same thread fails while the guard lives.
    let exit_fn = || false;
    let env = Env {
        runtime: &runtime,
        exit_accepted: &exit_fn,
        now: &Instant::now,
    };
    assert_eq!(apply_with(&mut fake, &env, false), Outcome::Busy);
}

// ------------------------------------------------------- pure geometry

#[test]
fn thickness_is_logical_height_times_dpi_over_96() {
    let monitor = monitor_1080();
    let (top, bottom) = target_rects(monitor, 96, 23.4, 32.4);
    assert_eq!(rect_thickness(top, AppBarEdge::Top), 23);
    assert_eq!(rect_thickness(bottom, AppBarEdge::Bottom), 32);
    let (top, bottom) = target_rects(monitor, 144, 23.4, 32.4);
    assert_eq!(rect_thickness(top, AppBarEdge::Top), 35);
    assert_eq!(rect_thickness(bottom, AppBarEdge::Bottom), 49);
    assert_eq!((top.top, bottom.bottom), (0, 1080));
}

#[test]
fn unchanged_geometry_matches_even_when_another_appbar_shifts_the_edge() {
    let monitor = monitor_1080();
    let (top, bottom) = target_rects(monitor, 96, 23.4, 32.4);
    let committed = ShellSurfaceLayout {
        top_rect: rect(40, 0, 1920, 23),
        bottom_rect: rect(40, 1048, 1920, 1080),
        ..layout_for(monitor, 96, (23.4, 32.4))
    };
    assert!(layout_matches_target(&committed, monitor, top, bottom));
}

#[test]
fn work_area_protection_and_repair_rules() {
    let expected = rect(0, 23, 1920, 1048);
    assert!(work_area_protects_bars(expected, expected));
    assert!(
        work_area_protects_bars(rect(60, 23, 1920, 1000), expected),
        "more restrictive"
    );
    assert!(!work_area_protects_bars(rect(0, 0, 1920, 1080), expected));
    assert_eq!(corrected_work_area(expected, expected), None);
    assert_eq!(
        corrected_work_area(rect(60, 0, 1900, 1080), expected),
        Some(rect(60, 23, 1900, 1048))
    );
    // A repair is stable: the corrected rectangle needs no further repair.
    let repaired = corrected_work_area(rect(0, 0, 1920, 1080), expected).unwrap();
    assert_eq!(corrected_work_area(repaired, expected), None);
    // Only the unprotected side is corrected.
    assert_eq!(
        corrected_work_area(rect(0, 100, 1920, 1080), expected),
        Some(rect(0, 100, 1920, 1048))
    );
}

#[test]
fn outcomes_map_to_planner_results() {
    assert_eq!(Outcome::Changed.into_result(), ActionResult::Done);
    assert_eq!(Outcome::Repaired.into_result(), ActionResult::Done);
    assert_eq!(Outcome::Unchanged.into_result(), ActionResult::Unchanged);
    assert_eq!(Outcome::Skipped.into_result(), ActionResult::Unchanged);
    assert_eq!(Outcome::Busy.into_result(), ActionResult::Retry);
    assert_eq!(Outcome::Failed.into_result(), ActionResult::Retry);
}

#[test]
fn baseline_is_computed_for_all_four_taskbar_edges() {
    let m = rect(0, 0, 1920, 1080);
    assert_eq!(
        baseline_for_taskbar(m, TaskbarEdge::Bottom, rect(0, 1040, 1920, 1080)),
        Some(rect(0, 0, 1920, 1040))
    );
    assert_eq!(
        baseline_for_taskbar(m, TaskbarEdge::Top, rect(0, 0, 1920, 40)),
        Some(rect(0, 40, 1920, 1080))
    );
    assert_eq!(
        baseline_for_taskbar(m, TaskbarEdge::Left, rect(0, 0, 60, 1080)),
        Some(rect(60, 0, 1920, 1080))
    );
    assert_eq!(
        baseline_for_taskbar(m, TaskbarEdge::Right, rect(1860, 0, 1920, 1080)),
        Some(rect(0, 0, 1860, 1080))
    );
    // Degenerate or implausible geometry is "unknown", never a bad baseline.
    assert_eq!(
        baseline_for_taskbar(m, TaskbarEdge::Bottom, rect(0, 0, 0, 0)),
        None
    );
    assert_eq!(
        // A "taskbar" covering the whole monitor would leave no work area at all.
        baseline_for_taskbar(m, TaskbarEdge::Bottom, rect(0, 0, 1920, 1080)),
        None
    );
}

#[test]
fn unknown_taskbar_keeps_the_old_baseline_only_while_the_monitor_is_unchanged() {
    let m = rect(0, 0, 1920, 1080);
    let old = Some(rect(0, 0, 1920, 1040));
    assert_eq!(fresh_baseline(&[], m, old, false), rect(0, 0, 1920, 1040));
    assert_eq!(fresh_baseline(&[], m, old, true), m);
    assert_eq!(fresh_baseline(&[], m, None, false), m);
    let left = primary_taskbar(1, 1, m, rect(0, 0, 60, 1080), TaskbarEdge::Left);
    assert_eq!(
        fresh_baseline(&[left], m, old, false),
        rect(60, 0, 1920, 1080)
    );
}

// ---------------------------------------------------------------- rehide

#[derive(Default)]
struct FakeTaskbars {
    sequence: VecDeque<Vec<ExplorerTaskbarSnapshot>>,
    last: Vec<ExplorerTaskbarSnapshot>,
    visible: HashSet<isize>,
    hide_ok: bool,
    hide_effective: bool,
    hidden: Vec<isize>,
}

impl TaskbarEnv for FakeTaskbars {
    fn live(&mut self) -> Result<Vec<ExplorerTaskbarSnapshot>, WindowsError> {
        if let Some(next) = self.sequence.pop_front() {
            self.last = next;
        }
        Ok(self.last.clone())
    }
    fn hide(&mut self, snapshot: ExplorerTaskbarSnapshot) -> Result<bool, WindowsError> {
        self.hidden.push(snapshot.identity.hwnd);
        if self.hide_effective {
            self.visible.remove(&snapshot.identity.hwnd);
        }
        Ok(self.hide_ok)
    }
    fn is_visible(&mut self, snapshot: &ExplorerTaskbarSnapshot) -> bool {
        self.visible.contains(&snapshot.identity.hwnd)
    }
}

fn owned_1080() -> Vec<ExplorerTaskbarSnapshot> {
    vec![ExplorerTaskbarSnapshot {
        hidden_by_jasonshell: true,
        ..primary_taskbar(
            1,
            100,
            monitor_1080(),
            rect(0, 1040, 1920, 1080),
            TaskbarEdge::Bottom,
        )
    }]
}

#[test]
fn recreated_taskbar_on_a_new_resolution_is_hidden_and_re_owned() {
    let big = rect(0, 0, 2560, 1440);
    let new_taskbar = primary_taskbar(2, 200, big, rect(0, 1400, 2560, 1440), TaskbarEdge::Bottom);
    for all_monitors in [false, true] {
        let mut owned = owned_1080();
        let mut env = FakeTaskbars {
            last: vec![new_taskbar],
            visible: HashSet::from([2]),
            hide_ok: true,
            hide_effective: true,
            ..Default::default()
        };
        let outcome = rehide_with(&mut env, &mut owned, all_monitors, monitor_1080(), big);
        assert_eq!(outcome, Outcome::Changed, "all_monitors={all_monitors}");
        assert_eq!(env.hidden, vec![2]);
        assert_eq!(owned.len(), 1);
        assert_eq!(owned[0].identity.hwnd, 2, "the new window is owned now");
        assert_eq!(owned[0].monitor_rect, big);
        assert!(owned[0].hidden_by_jasonshell);
    }
}

#[test]
fn surviving_taskbar_after_a_resolution_change_is_rebased_for_exit_revalidation() {
    let big = rect(0, 0, 2560, 1440);
    let mut owned = owned_1080();
    // Same window (hwnd/pid/class), new geometry; still hidden.
    let live = ExplorerTaskbarSnapshot {
        originally_visible: false,
        ..primary_taskbar(1, 100, big, rect(0, 1400, 2560, 1440), TaskbarEdge::Bottom)
    };
    let mut env = FakeTaskbars {
        last: vec![live],
        ..Default::default()
    };
    let outcome = rehide_with(&mut env, &mut owned, false, monitor_1080(), big);
    assert_eq!(outcome, Outcome::Changed);
    assert_eq!(owned[0].monitor_rect, big);
    assert_eq!(owned[0].taskbar_rect, live.taskbar_rect);
    assert_eq!(owned[0].edge, live.edge);
    // Everything restore_taskbar's revalidation compares now equals the live window.
    assert_eq!(owned[0].identity, live.identity);
    assert!(owned[0].hidden_by_jasonshell && owned[0].originally_visible);
}

#[test]
fn rehide_waits_while_explorer_has_no_taskbar_and_when_hiding_does_not_stick() {
    let mut owned = owned_1080();
    let mut empty = FakeTaskbars::default();
    assert_eq!(
        rehide_with(
            &mut empty,
            &mut owned,
            false,
            monitor_1080(),
            monitor_1080()
        ),
        Outcome::Busy
    );

    let new_taskbar = primary_taskbar(
        2,
        200,
        monitor_1080(),
        rect(0, 1040, 1920, 1080),
        TaskbarEdge::Bottom,
    );
    let mut stubborn = FakeTaskbars {
        last: vec![new_taskbar],
        visible: HashSet::from([2]),
        hide_ok: true,
        hide_effective: false, // reports success but the window stays visible
        ..Default::default()
    };
    let mut owned = owned_1080();
    assert_eq!(
        rehide_with(
            &mut stubborn,
            &mut owned,
            false,
            monitor_1080(),
            monitor_1080()
        ),
        Outcome::Busy,
        "verification must look at the live window, not at the hide call's result"
    );

    let mut failing = FakeTaskbars {
        last: vec![new_taskbar],
        visible: HashSet::from([2]),
        hide_ok: false,
        hide_effective: false,
        ..Default::default()
    };
    let mut owned = owned_1080();
    assert_eq!(
        rehide_with(
            &mut failing,
            &mut owned,
            false,
            monitor_1080(),
            monitor_1080()
        ),
        Outcome::Busy
    );
}

#[test]
fn v2_ignores_visible_taskbars_on_monitors_it_does_not_own() {
    // We own the primary taskbar on monitor A. A secondary taskbar on monitor C
    // (never hidden by us, or hidden by the user) is visible: not our problem.
    let c_monitor = rect(3840, 0, 5760, 1080);
    let b_monitor = rect(1920, 0, 3840, 1080);
    let mut owned = owned_1080();
    // We also own (and keep hidden) the secondary taskbar on monitor B, so the
    // *class* Secondary is owned; only the monitor tells C's taskbar apart.
    let secondary_on_b = ExplorerTaskbarSnapshot {
        identity: ExplorerTaskbarIdentity {
            hwnd: 40,
            process_id: 100,
            class_name: ExplorerTaskbarClass::Secondary,
        },
        monitor_rect: b_monitor,
        taskbar_rect: rect(1920, 1040, 3840, 1080),
        edge: TaskbarEdge::Bottom,
        originally_visible: true,
        hidden_by_jasonshell: true,
    };
    owned.push(secondary_on_b);
    let secondary_on_c = ExplorerTaskbarSnapshot {
        identity: ExplorerTaskbarIdentity {
            hwnd: 50,
            process_id: 100,
            class_name: ExplorerTaskbarClass::Secondary,
        },
        monitor_rect: c_monitor,
        taskbar_rect: rect(3840, 1040, 5760, 1080),
        edge: TaskbarEdge::Bottom,
        originally_visible: false, // the user keeps it hidden/auto-hidden themselves
        hidden_by_jasonshell: false,
    };
    let mut env = FakeTaskbars {
        last: vec![
            ExplorerTaskbarSnapshot {
                hidden_by_jasonshell: false,
                ..owned_1080()[0]
            },
            ExplorerTaskbarSnapshot {
                hidden_by_jasonshell: false,
                ..secondary_on_b
            },
            secondary_on_c,
        ],
        visible: HashSet::from([50]),
        hide_ok: true,
        hide_effective: true,
        ..Default::default()
    };
    let outcome = rehide_with(&mut env, &mut owned, true, monitor_1080(), monitor_1080());
    assert_ne!(
        outcome,
        Outcome::Busy,
        "a foreign visible taskbar must not wedge the rehide"
    );
}

#[test]
fn nothing_owned_means_nothing_to_rehide() {
    let mut none = Vec::new();
    let mut env = FakeTaskbars {
        last: vec![primary_taskbar(
            2,
            200,
            monitor_1080(),
            rect(0, 1040, 1920, 1080),
            TaskbarEdge::Bottom,
        )],
        visible: HashSet::from([2]),
        ..Default::default()
    };
    assert_eq!(
        rehide_with(&mut env, &mut none, false, monitor_1080(), monitor_1080()),
        Outcome::Unchanged
    );
    assert!(env.hidden.is_empty());
}

#[test]
fn rebase_is_idempotent_and_leaves_foreign_monitors_alone() {
    let big = rect(0, 0, 2560, 1440);
    let other_monitor = rect(1920, 0, 3840, 1080);
    let mut owned = owned_1080();
    let mut secondary = owned_1080()[0];
    secondary.identity.hwnd = 9;
    secondary.identity.class_name = ExplorerTaskbarClass::Secondary;
    secondary.monitor_rect = other_monitor;
    owned.push(secondary);

    assert!(explorer::rebase_owned_snapshots(
        &mut owned,
        monitor_1080(),
        big,
        &[]
    ));
    assert_eq!(owned[0].monitor_rect, big, "re-homed from the old primary");
    assert_eq!(
        owned[1].monitor_rect, other_monitor,
        "another monitor is untouched"
    );
    assert!(
        !explorer::rebase_owned_snapshots(&mut owned, monitor_1080(), big, &[]),
        "a second identical rebase changes nothing"
    );
}

#[test]
fn the_legacy_guard_reads_the_current_monitor_not_a_start_time_copy() {
    let before = explorer::guard_monitor_rect();
    let big = rect(0, 0, 2560, 1440);
    explorer::set_guard_monitor_rect(big);
    assert_eq!(explorer::guard_monitor_rect(), Some(big));
    if let Some(previous) = before {
        explorer::set_guard_monitor_rect(previous);
    }
}

// -------------------------------------------------------- misc / smoke

#[test]
fn appbar_callback_message_is_the_one_the_lifecycle_window_listens_for() {
    let data = new_appbar_data(HWND(std::ptr::null_mut()), RECT::default());
    assert_eq!(
        data.uCallbackMessage,
        registered_message_ids().appbar_callback
    );
}

#[test]
fn primary_geometry_reads_a_real_monitor_without_touching_anything() {
    let geometry = primary_geometry().expect("primary monitor");
    assert!(geometry.monitor_rect.right > geometry.monitor_rect.left);
    assert!(geometry.monitor_rect.bottom > geometry.monitor_rect.top);
    assert!(
        geometry.dpi >= 48,
        "effective DPI falls back to 96 when unreadable"
    );
}

#[test]
fn stale_snapshot_is_detected_on_any_layout_or_state_change() {
    let layout = layout_for(monitor_1080(), 96, (23.4, 32.4));
    let snapshot = Snapshot {
        layout,
        fullscreen: FullscreenAppBarState::Reserved,
        baseline: None,
        heights: None,
        repair_failures: 0,
        query_latch: None,
    };
    let state_with = |edit: &dyn Fn(&mut ShellRuntimeState)| {
        let mut state = ShellRuntimeState::default();
        state.activation_phase = ActivationPhase::CommittedReserved;
        state.shell_layout = Some(layout);
        edit(&mut state);
        state
    };
    assert!(still_current(&state_with(&|_| {}), &snapshot));
    assert!(!still_current(
        &state_with(&|s| {
            s.shell_layout = Some(ShellSurfaceLayout {
                top_rect: rect(0, 0, 1920, 40),
                ..layout
            })
        }),
        &snapshot
    ));
    assert!(!still_current(
        &state_with(&|s| s.cleaned_up = true),
        &snapshot
    ));
    assert!(!still_current(
        &state_with(&|s| s.fullscreen_state = FullscreenAppBarState::Parked),
        &snapshot
    ));
    assert!(!still_current(
        &state_with(&|s| s.activation_phase = ActivationPhase::CleanupInProgress),
        &snapshot
    ));
}

// ------------------------------------------- legacy rehide: multi-monitor targets

fn suppression_primary_monitor() -> RECT {
    rect(0, 0, 2048, 1152)
}

fn suppression_display2() -> RECT {
    rect(2048, 0, 3328, 720)
}

fn suppression_display3() -> RECT {
    rect(3328, 0, 4608, 720)
}

fn suppression_taskbar(
    hwnd: isize,
    class_name: ExplorerTaskbarClass,
    monitor: RECT,
) -> ExplorerTaskbarSnapshot {
    ExplorerTaskbarSnapshot {
        identity: ExplorerTaskbarIdentity {
            hwnd,
            process_id: 500,
            class_name,
        },
        monitor_rect: monitor,
        taskbar_rect: rect(
            monitor.left,
            monitor.bottom - 40,
            monitor.right,
            monitor.bottom,
        ),
        edge: TaskbarEdge::Bottom,
        originally_visible: true,
        hidden_by_jasonshell: false,
    }
}

fn owned_suppression_targets() -> Vec<ExplorerTaskbarSnapshot> {
    vec![
        ExplorerTaskbarSnapshot {
            hidden_by_jasonshell: true,
            ..suppression_taskbar(1, ExplorerTaskbarClass::Primary, suppression_display2())
        },
        ExplorerTaskbarSnapshot {
            hidden_by_jasonshell: true,
            ..suppression_taskbar(
                3,
                ExplorerTaskbarClass::Secondary,
                suppression_primary_monitor(),
            )
        },
    ]
}

#[test]
fn legacy_rehide_rehides_offprimary_primary_class_and_onprimary_secondary_class() {
    let p = suppression_primary_monitor();
    let mut owned = owned_suppression_targets();
    // Explorer restarted: new windows, both visible; plus a user-managed secondary on a third
    // monitor that JasonShell never hid and must not fight.
    let user_secondary = ExplorerTaskbarSnapshot {
        originally_visible: false,
        ..suppression_taskbar(5, ExplorerTaskbarClass::Secondary, suppression_display3())
    };
    let mut env = FakeTaskbars {
        last: vec![
            suppression_taskbar(2, ExplorerTaskbarClass::Primary, suppression_display2()),
            suppression_taskbar(4, ExplorerTaskbarClass::Secondary, p),
            user_secondary,
        ],
        visible: HashSet::from([2, 4, 5]),
        hide_ok: true,
        hide_effective: true,
        ..Default::default()
    };
    let outcome = rehide_with(&mut env, &mut owned, false, p, p);
    assert_eq!(
        outcome,
        Outcome::Changed,
        "visible third-monitor secondary must not cause Busy"
    );
    assert_eq!(env.hidden, vec![2, 4]);
    let hwnds: Vec<isize> = owned.iter().map(|s| s.identity.hwnd).collect();
    assert_eq!(hwnds, vec![2, 4], "recreated windows become the owned ones");
    assert!(owned.iter().all(|s| s.hidden_by_jasonshell));
}

#[test]
fn legacy_rehide_is_busy_while_offprimary_primary_class_taskbar_stays_visible() {
    let p = suppression_primary_monitor();
    let mut owned = owned_suppression_targets();
    let mut env = FakeTaskbars {
        last: vec![
            suppression_taskbar(2, ExplorerTaskbarClass::Primary, suppression_display2()),
            suppression_taskbar(4, ExplorerTaskbarClass::Secondary, p),
        ],
        visible: HashSet::from([2, 4]),
        hide_ok: true,
        hide_effective: false, // reports success, window stays visible
        ..Default::default()
    };
    assert_eq!(
        rehide_with(&mut env, &mut owned, false, p, p),
        Outcome::Busy,
        "verification must cover the off-primary Shell_TrayWnd and on-primary secondary"
    );
}
