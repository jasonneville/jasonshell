//! Durable-write contract for the settings store (audit: atomic write must flush and replace).
//!
//! Wiring (end of `settings.rs`, next to the other tier test modules):
//! ```ignore
//! #[cfg(test)]
//! #[path = "settings_atomic_tests.rs"]
//! mod atomic_tests;
//! ```
//! Child module of `settings`; uses only today's APIs (`save_settings_to_path`,
//! `load_settings_from_path`) so the read-only-target case is a behavioural RED today.
use super::*;
use std::os::windows::fs::OpenOptionsExt;

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "jasonshell-settings-atomic-{name}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn file(&self) -> PathBuf {
        self.0.join(SETTINGS_FILE)
    }

    fn temp(&self) -> PathBuf {
        self.file().with_extension("json.tmp")
    }

    fn leftovers(&self) -> Vec<String> {
        fs::read_dir(&self.0)
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name != SETTINGS_FILE)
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

fn changed() -> ShellSettings {
    let mut settings = ShellSettings::default();
    settings.ui.enable_diagnostics_export = true;
    settings
}

fn as_value(settings: &ShellSettings) -> Value {
    serde_json::to_value(settings).unwrap()
}

#[test]
fn settings_round_trip_through_the_atomic_write_and_leave_no_temp_file() {
    let dir = Dir::new("round-trip");
    let saved = save_settings_to_path(&dir.file(), changed()).unwrap();
    assert!(saved.ui.enable_diagnostics_export);
    assert_eq!(
        as_value(&load_settings_from_path(&dir.file()).unwrap()),
        as_value(&saved)
    );
    assert!(dir.leftovers().is_empty(), "{:?}", dir.leftovers());

    // Overwrite an existing document.
    let again = save_settings_to_path(&dir.file(), ShellSettings::default()).unwrap();
    assert!(!again.ui.enable_diagnostics_export);
    assert!(
        !load_settings_from_path(&dir.file())
            .unwrap()
            .ui
            .enable_diagnostics_export
    );
    assert!(dir.leftovers().is_empty(), "{:?}", dir.leftovers());
}

#[test]
fn a_stale_temp_file_from_a_crashed_write_is_replaced_and_never_left_behind() {
    let dir = Dir::new("stale-temp");
    fs::write(dir.temp(), b"half-written garbage {").unwrap();
    save_settings_to_path(&dir.file(), changed()).unwrap();
    assert!(!dir.temp().exists());
    assert!(
        load_settings_from_path(&dir.file())
            .unwrap()
            .ui
            .enable_diagnostics_export
    );
}

#[test]
fn a_read_only_settings_file_reports_the_failure_and_keeps_the_old_document() {
    let dir = Dir::new("read-only");
    save_settings_to_path(&dir.file(), ShellSettings::default()).unwrap();
    let before = fs::read(dir.file()).unwrap();
    let mut permissions = fs::metadata(dir.file()).unwrap().permissions();
    permissions.set_readonly(true);
    fs::set_permissions(dir.file(), permissions).unwrap();

    let error = save_settings_to_path(&dir.file(), changed()).unwrap_err();

    assert!(error.contains("failed to write shell settings"), "{error}");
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
}

#[test]
fn a_locked_settings_file_reports_the_failure_and_keeps_the_old_document() {
    let dir = Dir::new("locked");
    save_settings_to_path(&dir.file(), ShellSettings::default()).unwrap();
    let before = fs::read(dir.file()).unwrap();
    // Reader that denies write and delete sharing: replacing the file must fail.
    let _lock = fs::OpenOptions::new()
        .read(true)
        .share_mode(1) // FILE_SHARE_READ
        .open(dir.file())
        .unwrap();

    let error = save_settings_to_path(&dir.file(), changed()).unwrap_err();

    assert!(error.contains("failed to write shell settings"), "{error}");
    drop(_lock);
    assert_eq!(fs::read(dir.file()).unwrap(), before);
    assert!(dir.leftovers().is_empty(), "{:?}", dir.leftovers());
}
