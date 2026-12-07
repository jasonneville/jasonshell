//! H4 (taskbar hover/click audit): the renderer no longer pays an IPC to allocate a preview request
//! id. `show_task_window_preview` / `hide_task_window_preview` take an OPTIONAL `requestId`; when it
//! is omitted Rust allocates the next id synchronously at command entry and the show command returns
//! the id it used.
//!
//! RED until the std-only module `src/task_preview/request_ids.rs` exists. Required seam (no tauri,
//! no windows; `task_preview.rs` re-uses it for its runtime state and its commands):
//!
//! ```ignore
//! #[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
//! pub struct RequestIds { /* latest: u64, allocated: u64 */ }
//! impl RequestIds {
//!     pub fn new(latest: u64) -> Self;           // latest = already-claimed newest id
//!     pub fn latest(&self) -> u64;
//!     /// Existing `allocate_task_preview_request_id` semantics: max(allocated, latest) + 1.
//!     pub fn allocate(&mut self) -> u64;
//!     /// Claims a show. `None` => allocate first (the id follows ARRIVAL order). `Some(id)` => unchanged.
//!     /// Returns the id used and whether it is now the newest (`id > latest` before the claim).
//!     pub fn begin_show(&mut self, supplied: Option<u64>) -> Claim;
//!     /// Same rules for hide. `None` hides unconditionally (it always becomes newest).
//!     pub fn begin_hide(&mut self, supplied: Option<u64>) -> Claim;
//!     pub fn is_current(&self, id: u64) -> bool; // latest == id
//! }
//! #[derive(Debug, Clone, Copy, PartialEq, Eq)]
//! pub struct Claim { pub id: u64, pub accepted: bool }
//! ```
#[path = "../src/task_preview/request_ids.rs"]
mod request_ids;

use request_ids::{Claim, RequestIds};

#[test]
fn omitted_show_id_is_allocated_at_entry_and_returned() {
    let mut ids = RequestIds::new(41);
    let claim = ids.begin_show(None);
    assert_eq!(
        claim,
        Claim {
            id: 42,
            accepted: true
        }
    );
    assert!(ids.is_current(42));
    assert_eq!(ids.latest(), 42);
}

#[test]
fn omitted_show_ids_are_strictly_monotonic_in_arrival_order() {
    let mut ids = RequestIds::new(0);
    let a = ids.begin_show(None).id;
    let b = ids.begin_show(None).id;
    let c = ids.begin_show(None).id;
    assert!(a < b && b < c, "{a} {b} {c}");
    assert!(ids.is_current(c) && !ids.is_current(a) && !ids.is_current(b));
}

#[test]
fn supplied_show_id_is_returned_unchanged_and_claims_when_newer() {
    let mut ids = RequestIds::new(5);
    assert_eq!(
        ids.begin_show(Some(9)),
        Claim {
            id: 9,
            accepted: true
        }
    );
    assert!(ids.is_current(9));
}

#[test]
fn supplied_stale_show_id_is_returned_unchanged_but_not_accepted() {
    let mut ids = RequestIds::new(10);
    assert_eq!(
        ids.begin_show(Some(7)),
        Claim {
            id: 7,
            accepted: false
        }
    );
    assert_eq!(
        ids.begin_show(Some(10)),
        Claim {
            id: 10,
            accepted: false
        },
        "equal is stale"
    );
    assert_eq!(ids.latest(), 10, "stale claims never move latest");
}

#[test]
fn omitted_hide_allocates_and_supersedes_an_earlier_show() {
    let mut ids = RequestIds::new(0);
    let show = ids.begin_show(None);
    let hide = ids.begin_hide(None);
    assert!(hide.accepted, "hide without an id is unconditional");
    assert!(hide.id > show.id);
    assert!(!ids.is_current(show.id), "the earlier show is now stale");
    assert!(ids.is_current(hide.id));
}

#[test]
fn a_show_arriving_after_an_omitted_hide_wins() {
    let mut ids = RequestIds::new(0);
    let hide = ids.begin_hide(None);
    let show = ids.begin_show(None);
    assert!(show.id > hide.id && show.accepted);
    assert!(ids.is_current(show.id));
}

#[test]
fn supplied_hide_follows_newest_wins_like_before() {
    let mut ids = RequestIds::new(20);
    assert!(!ids.begin_hide(Some(15)).accepted);
    assert!(ids.begin_hide(Some(21)).accepted);
    assert_eq!(ids.latest(), 21);
}

#[test]
fn legacy_allocate_and_omitted_claims_never_hand_out_the_same_id() {
    let mut ids = RequestIds::new(0);
    let legacy = ids.allocate();
    let implicit = ids.begin_show(None).id;
    assert_ne!(legacy, implicit);
    assert!(implicit > legacy);
    // A legacy-allocated id that arrives after a newer implicit show is stale.
    assert!(!ids.begin_show(Some(legacy)).accepted);
}

#[test]
fn allocation_never_overflows() {
    let mut ids = RequestIds::new(u64::MAX - 1);
    let _ = ids.begin_show(None);
    let _ = ids.begin_show(None);
    let _ = ids.allocate();
}
