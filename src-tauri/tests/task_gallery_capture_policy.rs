//! H8: the gallery thumbnail sync must not run the GDI capture + PNG encode when the live DWM
//! registration succeeded. Capture only when live registration fails or the source is minimized
//! (DWM thumbnails of minimized windows are blank). Window identity is reused from the scan's
//! process-identity cache (NAT-08) instead of being re-probed per row.
//!
//! RED until the std-only module `src/task_gallery/capture_policy.rs` exists:
//!
//! ```ignore
//! /// True when `sync_thumbnails` must call `capture_task_window_preview` for this frame.
//! pub fn should_capture(live_registered: bool, is_minimized: bool) -> bool;
//!
//! /// Identity reuse. `cached` comes from the scan cache (the accessor lane A adds next to
//! /// `PROCESS_INFO_CACHE`). `probe` is the expensive OpenProcess path and runs ONLY on a miss;
//! /// a successful probe result is passed to `store` exactly once; a failed probe is returned and
//! /// never stored.
//! pub fn resolve_identity<I: Clone>(
//!     cached: Option<I>,
//!     probe: impl FnOnce() -> Result<I, String>,
//!     store: impl FnOnce(&I),
//! ) -> Result<I, String>;
//! ```
#[path = "../src/task_gallery/capture_policy.rs"]
mod capture_policy;

use capture_policy::{resolve_identity, should_capture};
use std::cell::Cell;

#[test]
fn live_success_on_a_normal_window_never_captures() {
    assert!(!should_capture(true, false));
}

#[test]
fn live_failure_captures() {
    assert!(should_capture(false, false));
}

#[test]
fn minimized_windows_capture_even_when_live_registered() {
    assert!(should_capture(true, true));
    assert!(should_capture(false, true));
}

#[test]
fn identity_cache_hit_never_probes_or_stores() {
    let probes = Cell::new(0);
    let stores = Cell::new(0);
    let got = resolve_identity(
        Some("cached".to_string()),
        || {
            probes.set(probes.get() + 1);
            Ok("fresh".to_string())
        },
        |_| stores.set(stores.get() + 1),
    );
    assert_eq!(got, Ok("cached".to_string()));
    assert_eq!((probes.get(), stores.get()), (0, 0));
}

#[test]
fn identity_miss_probes_once_and_stores_the_result() {
    let probes = Cell::new(0);
    let stored = Cell::new(None);
    let got = resolve_identity(
        None,
        || {
            probes.set(probes.get() + 1);
            Ok(7u32)
        },
        |v| stored.set(Some(*v)),
    );
    assert_eq!(got, Ok(7));
    assert_eq!(probes.get(), 1);
    assert_eq!(stored.get(), Some(7));
}

#[test]
fn identity_probe_failure_is_returned_and_not_cached() {
    let stores = Cell::new(0);
    let got: Result<u32, String> = resolve_identity(None, || Err("gone".into()), |_| stores.set(1));
    assert_eq!(got, Err("gone".to_string()));
    assert_eq!(stores.get(), 0, "identity failures are never cached");
}
