//! Durable-write contract for the pinned-folder store (compile-RED: needs a path-based seam).
//!
//! Wiring (end of `stack_popup/pins.rs`):
//! ```ignore
//! #[cfg(test)]
//! #[path = "pins_atomic_tests.rs"]
//! mod atomic_tests;
//! ```
//!
//! Required seam in `pins.rs` (child module, so it may stay private):
//! ```ignore
//! /// `save_pins(app_handle, pins)` resolves the path and delegates here:
//! /// create parent dirs, serialize pretty JSON, `crate::atomic_file::write_atomic(path, &bytes)`.
//! fn save_pins_to_path(path: &Path, pins: &[PinnedStackFolder]) -> Result<(), String>;
//! ```
//! Error text on write failure must keep the existing prefix "Failed to write stack folder pins".
use super::*;
use std::os::windows::fs::OpenOptionsExt;

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "jasonshell-pins-atomic-{name}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn file(&self) -> PathBuf {
        self.0.join("stack-folders-v1.json")
    }

    fn leftovers(&self) -> Vec<String> {
        fs::read_dir(&self.0)
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name != "stack-folders-v1.json")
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

fn pin(name: &str, path: &str) -> PinnedStackFolder {
    PinnedStackFolder {
        id: path.to_string(),
        name: name.to_string(),
        path: path.to_string(),
    }
}

fn pair(name: &str, path: &str) -> (String, String) {
    (name.to_string(), path.to_string())
}

fn read_back(path: &Path) -> Vec<(String, String)> {
    serde_json::from_slice::<Vec<PinnedStackFolder>>(&fs::read(path).unwrap())
        .unwrap()
        .into_iter()
        .map(|pin| (pin.name, pin.path))
        .collect()
}

#[test]
fn pins_round_trip_overwrite_and_leave_no_temp_file() {
    let dir = Dir::new("round-trip");
    save_pins_to_path(
        &dir.file(),
        &[pin("One", r"C:\Pins\One"), pin("Two", r"C:\Pins\Two")],
    )
    .unwrap();
    assert_eq!(
        read_back(&dir.file()),
        vec![pair("One", r"C:\Pins\One"), pair("Two", r"C:\Pins\Two")]
    );
    save_pins_to_path(&dir.file(), &[pin("Three", r"C:\Pins\Three")]).unwrap();
    assert_eq!(
        read_back(&dir.file()),
        vec![pair("Three", r"C:\Pins\Three")]
    );
    assert!(dir.leftovers().is_empty(), "{:?}", dir.leftovers());
}

#[test]
fn saving_creates_the_missing_store_directory() {
    let dir = Dir::new("nested");
    let nested = dir.0.join("x").join("y").join("stack-folders-v1.json");
    save_pins_to_path(&nested, &[pin("One", r"C:\Pins\One")]).unwrap();
    assert_eq!(read_back(&nested).len(), 1);
}

#[test]
fn a_read_only_store_fails_the_save_and_keeps_the_old_pins() {
    let dir = Dir::new("read-only");
    save_pins_to_path(&dir.file(), &[pin("One", r"C:\Pins\One")]).unwrap();
    let before = fs::read(dir.file()).unwrap();
    let mut permissions = fs::metadata(dir.file()).unwrap().permissions();
    permissions.set_readonly(true);
    fs::set_permissions(dir.file(), permissions).unwrap();

    let error = save_pins_to_path(&dir.file(), &[pin("Two", r"C:\Pins\Two")]).unwrap_err();

    assert!(
        error.contains("Failed to write stack folder pins"),
        "{error}"
    );
    assert_eq!(fs::read(dir.file()).unwrap(), before);
    assert!(dir.leftovers().is_empty(), "{:?}", dir.leftovers());
}

#[test]
fn a_locked_store_fails_the_save_and_keeps_the_old_pins() {
    let dir = Dir::new("locked");
    save_pins_to_path(&dir.file(), &[pin("One", r"C:\Pins\One")]).unwrap();
    let before = fs::read(dir.file()).unwrap();
    let lock = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(dir.file())
        .unwrap();

    assert!(save_pins_to_path(&dir.file(), &[pin("Two", r"C:\Pins\Two")]).is_err());

    drop(lock);
    assert_eq!(fs::read(dir.file()).unwrap(), before);
    assert!(dir.leftovers().is_empty(), "{:?}", dir.leftovers());
}
