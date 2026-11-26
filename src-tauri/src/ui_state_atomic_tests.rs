//! Durable-write contract for the UI-state store (audit: atomic write must flush and replace).
//!
//! Wiring (end of `ui_state.rs`, next to `search_tier3_tests`):
//! ```ignore
//! #[cfg(test)]
//! #[path = "ui_state_atomic_tests.rs"]
//! mod atomic_tests;
//! ```
//! Child module of `ui_state`; only today's public store API is used, so the read-only and
//! locked-target cases are behavioural RED today.
use super::*;
use serde_json::json;
use std::os::windows::fs::OpenOptionsExt;

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "jasonshell-ui-state-atomic-{name}-{}-{nanos}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn file(&self) -> PathBuf {
        self.0.join(UI_STATE_FILE)
    }

    fn leftovers(&self) -> Vec<String> {
        fs::read_dir(&self.0)
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name != UI_STATE_FILE)
            .collect()
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        if let Ok(metadata) = fs::metadata(self.file()) {
            let mut permissions = metadata.permissions();
            #[allow(clippy::permissions_set_readonly_false)]
            permissions.set_readonly(false);
            let _ = fs::set_permissions(self.file(), permissions);
        }
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn themes(selected: &str) -> Value {
    json!({
        "version": 1,
        "revision": "ignored",
        "selectedId": selected,
        "customThemes": []
    })
}

fn save_themes(
    store: &UiStateStore,
    expected: u32,
    selected: &str,
) -> Result<UiStateSnapshot, IpcError> {
    store.save(SaveUiStateRequest {
        section: UiStateSectionName::Themes,
        expected_revision: expected,
        value: themes(selected),
    })
}

#[test]
fn ui_state_round_trips_across_a_restart_and_leaves_no_temp_file() {
    let dir = Dir::new("round-trip");
    let store = UiStateStore::new(dir.file());
    let first = save_themes(&store, 0, "nord").unwrap();
    assert_eq!((first.revision, first.themes.revision), (1, 1));
    let second = save_themes(&store, 1, "dracula").unwrap();
    assert_eq!(second.revision, 2);
    assert!(dir.leftovers().is_empty(), "{:?}", dir.leftovers());

    let reopened = UiStateStore::new(dir.file()).snapshot().unwrap();
    assert_eq!(reopened.revision, 2);
    assert_eq!(
        reopened
            .themes
            .value
            .as_ref()
            .and_then(|v| v.get("selectedId")),
        Some(&json!("dracula"))
    );
}

#[test]
fn a_stale_temp_file_is_replaced_and_never_left_behind() {
    let dir = Dir::new("stale-temp");
    let temp = dir.file().with_extension("json.tmp");
    fs::write(&temp, b"half-written garbage {").unwrap();
    save_themes(&UiStateStore::new(dir.file()), 0, "nord").unwrap();
    assert!(!temp.exists());
    assert_eq!(
        UiStateStore::new(dir.file()).snapshot().unwrap().revision,
        1
    );
}

#[test]
fn a_read_only_ui_state_file_fails_the_save_and_keeps_old_state_and_revision() {
    let dir = Dir::new("read-only");
    let store = UiStateStore::new(dir.file());
    save_themes(&store, 0, "nord").unwrap();
    let before = fs::read(dir.file()).unwrap();
    let mut permissions = fs::metadata(dir.file()).unwrap().permissions();
    permissions.set_readonly(true);
    fs::set_permissions(dir.file(), permissions).unwrap();

    assert!(
        save_themes(&store, 1, "dracula").is_err(),
        "write must report the failure"
    );

    assert_eq!(
        fs::read(dir.file()).unwrap(),
        before,
        "old document must survive"
    );
    assert!(
        dir.leftovers().is_empty(),
        "failed write must clean its temp: {:?}",
        dir.leftovers()
    );
    assert_eq!(
        store.snapshot().unwrap().revision,
        1,
        "in-memory revision is not advanced"
    );
}

#[test]
fn a_locked_ui_state_file_fails_the_save_and_keeps_old_state() {
    let dir = Dir::new("locked");
    let store = UiStateStore::new(dir.file());
    save_themes(&store, 0, "nord").unwrap();
    let before = fs::read(dir.file()).unwrap();
    let lock = fs::OpenOptions::new()
        .read(true)
        .share_mode(1) // FILE_SHARE_READ: denies write/delete sharing
        .open(dir.file())
        .unwrap();

    assert!(save_themes(&store, 1, "dracula").is_err());

    drop(lock);
    assert_eq!(fs::read(dir.file()).unwrap(), before);
    assert!(dir.leftovers().is_empty(), "{:?}", dir.leftovers());
    assert_eq!(store.snapshot().unwrap().revision, 1);
}

// ---------------------------------------------------------------- cached_snapshot

#[test]
fn cached_snapshot_is_none_until_the_store_has_loaded() {
    let dir = Dir::new("cache-unloaded");
    let store = UiStateStore::new(dir.file());
    assert!(store.cached_snapshot().is_none(), "never reads the disk");
    assert!(!dir.file().exists());
}

#[test]
fn cached_snapshot_appears_after_a_load_and_follows_each_commit() {
    let dir = Dir::new("cache-follows");
    let store = UiStateStore::new(dir.file());

    store.snapshot().unwrap();
    let loaded = store.cached_snapshot().expect("loaded");
    assert_eq!(loaded.revision, 0);
    assert!(loaded.initial && loaded.themes.value.is_none());

    save_themes(&store, 0, "nord").unwrap();
    let after_first = store.cached_snapshot().unwrap();
    assert_eq!(after_first.revision, 1);
    assert_eq!(
        after_first
            .themes
            .value
            .as_ref()
            .and_then(|v| v.get("selectedId")),
        Some(&json!("nord"))
    );

    save_themes(&store, 1, "dracula").unwrap();
    let after_second = store.cached_snapshot().unwrap();
    assert_eq!(after_second.revision, 2);
    assert_eq!(
        after_second
            .themes
            .value
            .as_ref()
            .and_then(|v| v.get("selectedId")),
        Some(&json!("dracula"))
    );
}

#[test]
fn cached_snapshot_is_loaded_by_a_save_on_a_fresh_store_too() {
    let dir = Dir::new("cache-by-save");
    let store = UiStateStore::new(dir.file());
    save_themes(&store, 0, "nord").unwrap();
    assert_eq!(store.cached_snapshot().unwrap().revision, 1);
}

#[test]
fn cached_snapshot_is_not_advanced_by_a_failed_save() {
    let dir = Dir::new("cache-failed-save");
    let store = UiStateStore::new(dir.file());
    save_themes(&store, 0, "nord").unwrap();
    let mut permissions = fs::metadata(dir.file()).unwrap().permissions();
    permissions.set_readonly(true);
    fs::set_permissions(dir.file(), permissions).unwrap();

    assert!(save_themes(&store, 1, "dracula").is_err());

    let cached = store.cached_snapshot().unwrap();
    assert_eq!(
        cached.revision, 1,
        "a write that failed never reaches the cache"
    );
    assert_eq!(
        cached
            .themes
            .value
            .as_ref()
            .and_then(|v| v.get("selectedId")),
        Some(&json!("nord"))
    );
}

#[test]
fn cached_snapshot_returns_promptly_while_the_store_lock_is_held() {
    // The UI thread calls this while a worker may be flushing under the store mutex: it must not
    // wait for that flush.
    let dir = Dir::new("cache-lock-held");
    let store = std::sync::Arc::new(UiStateStore::new(dir.file()));
    save_themes(&store, 0, "nord").unwrap();

    let held = store.inner.lock().unwrap();
    let (sender, receiver) = std::sync::mpsc::channel();
    let reader = {
        let store = store.clone();
        std::thread::spawn(move || {
            sender.send(store.cached_snapshot()).unwrap();
        })
    };
    let snapshot = receiver
        .recv_timeout(std::time::Duration::from_secs(3))
        .expect("cached_snapshot must not block on the store mutex");
    assert_eq!(snapshot.expect("loaded").revision, 1);
    drop(held);
    reader.join().unwrap();
}

#[test]
fn cached_snapshot_stays_available_while_a_save_is_in_flight() {
    // A real persist holds the store mutex for its whole write: readers keep getting the last
    // committed snapshot and never an error or a torn value.
    let dir = Dir::new("cache-in-flight");
    let store = std::sync::Arc::new(UiStateStore::new(dir.file()));
    save_themes(&store, 0, "nord").unwrap();
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let reader = {
        let (store, stop) = (store.clone(), stop.clone());
        std::thread::spawn(move || {
            let mut last = 0;
            while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                let revision = store.cached_snapshot().expect("loaded").revision;
                assert!(revision >= last, "revision never goes backwards");
                last = revision;
            }
            last
        })
    };
    for round in 1..=30u32 {
        save_themes(
            &store,
            round,
            if round % 2 == 0 { "nord" } else { "dracula" },
        )
        .unwrap();
    }
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    assert!(reader.join().unwrap() <= 31);
    assert_eq!(store.cached_snapshot().unwrap().revision, 31);
}
