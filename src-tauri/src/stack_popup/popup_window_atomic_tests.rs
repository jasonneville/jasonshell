//! Durable-write contract for the Stack popup geometry file.
//!
//! Wiring (end of `stack_popup/popup_window.rs`, after `mod tests`):
//! ```ignore
//! #[cfg(test)]
//! #[path = "popup_window_atomic_tests.rs"]
//! mod atomic_tests;
//! ```
//! Child module of `popup_window`; only `save_stack_popup_size_to_path` /
//! `load_stack_popup_size_from_path` are used, so read-only/locked cases are behavioural RED today.
use super::*;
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
            "jasonshell-popup-geometry-atomic-{name}-{}-{nanos}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn file(&self) -> PathBuf {
        self.0.join("geometry.json")
    }

    fn leftovers(&self) -> Vec<String> {
        fs::read_dir(&self.0)
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name != "geometry.json")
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

const FIRST: StackPopupLogicalSize = StackPopupLogicalSize {
    width: 640.0,
    height: 480.0,
};
const SECOND: StackPopupLogicalSize = StackPopupLogicalSize {
    width: 900.0,
    height: 600.0,
};

#[test]
fn geometry_round_trips_overwrites_and_leaves_no_temp_file() {
    let dir = Dir::new("round-trip");
    save_stack_popup_size_to_path(&dir.file(), FIRST).unwrap();
    assert_eq!(load_stack_popup_size_from_path(&dir.file()).unwrap(), FIRST);
    save_stack_popup_size_to_path(&dir.file(), SECOND).unwrap();
    assert_eq!(
        load_stack_popup_size_from_path(&dir.file()).unwrap(),
        SECOND
    );
    assert!(dir.leftovers().is_empty(), "{:?}", dir.leftovers());
}

#[test]
fn geometry_save_creates_missing_parent_directories() {
    let dir = Dir::new("nested");
    let nested = dir.0.join("a").join("b").join("geometry.json");
    save_stack_popup_size_to_path(&nested, FIRST).unwrap();
    assert_eq!(load_stack_popup_size_from_path(&nested).unwrap(), FIRST);
    assert!(!nested.with_extension("json.tmp").exists());
}

#[test]
fn a_read_only_geometry_file_fails_the_save_and_keeps_the_old_size() {
    let dir = Dir::new("read-only");
    save_stack_popup_size_to_path(&dir.file(), FIRST).unwrap();
    let mut permissions = fs::metadata(dir.file()).unwrap().permissions();
    permissions.set_readonly(true);
    fs::set_permissions(dir.file(), permissions).unwrap();

    let error = save_stack_popup_size_to_path(&dir.file(), SECOND).unwrap_err();

    assert!(
        error.contains("Failed to write stack popup geometry"),
        "{error}"
    );
    assert_eq!(load_stack_popup_size_from_path(&dir.file()).unwrap(), FIRST);
    assert!(dir.leftovers().is_empty(), "{:?}", dir.leftovers());
}

#[test]
fn a_locked_geometry_file_fails_the_save_and_keeps_the_old_size() {
    let dir = Dir::new("locked");
    save_stack_popup_size_to_path(&dir.file(), FIRST).unwrap();
    let lock = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(dir.file())
        .unwrap();

    assert!(save_stack_popup_size_to_path(&dir.file(), SECOND).is_err());

    drop(lock);
    assert_eq!(load_stack_popup_size_from_path(&dir.file()).unwrap(), FIRST);
    assert!(dir.leftovers().is_empty(), "{:?}", dir.leftovers());
}
