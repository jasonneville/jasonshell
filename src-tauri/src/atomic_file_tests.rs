//! Contract tests for the shared durable atomic file write (audit: settings, UI state, pins and
//! popup geometry must flush the data before replacing, and must not leak temp files).
//!
//! Wiring (`main.rs`, next to the other test modules; the production module is `mod atomic_file;`):
//! ```ignore
//! #[cfg(test)]
//! #[path = "atomic_file_tests.rs"]
//! mod atomic_file_tests;
//! ```
//!
//! Required seam (`src-tauri/src/atomic_file.rs`):
//! ```ignore
//! /// Steps of one atomic write, injectable so ORDER and each FAILURE can be asserted.
//! pub(crate) trait AtomicOps {
//!     /// Create `temp` (truncating a stale one) and write all `bytes`. The implementation keeps the
//!     /// open handle until `sync_temp`.
//!     fn write_temp(&mut self, temp: &Path, bytes: &[u8]) -> io::Result<()>;
//!     /// Flush data to disk (`File::sync_all`) and CLOSE the handle (replace needs it closed).
//!     fn sync_temp(&mut self) -> io::Result<()>;
//!     /// Windows: MoveFileExW(MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH).
//!     fn replace(&mut self, temp: &Path, target: &Path) -> io::Result<()>;
//!     /// Best-effort removal of the temp file after a failure. Never errors.
//!     fn discard_temp(&mut self, temp: &Path);
//! }
//! /// temp = `path.with_extension("json.tmp")`. Order write_temp -> sync_temp -> replace. Any step
//! /// failing calls `discard_temp(temp)` once, stops, and returns the ORIGINAL io::Error (kind and
//! /// raw OS error preserved). `discard_temp` is not called on success.
//! pub(crate) fn write_atomic_with(path: &Path, bytes: &[u8], ops: &mut impl AtomicOps) -> io::Result<()>;
//! /// `write_atomic_with` over the real filesystem.
//! pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()>;
//! ```
use crate::atomic_file::{write_atomic, write_atomic_with, AtomicOps};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

// ---------------------------------------------------------------- ordering / failure (fake steps)

#[derive(Default)]
struct Recorder {
    events: Vec<String>,
    fail_at: Option<&'static str>,
    seen_temp: Option<PathBuf>,
    seen_replace: Option<(PathBuf, PathBuf)>,
    seen_bytes: Vec<u8>,
}

impl Recorder {
    fn failing(step: &'static str) -> Self {
        Self {
            fail_at: Some(step),
            ..Self::default()
        }
    }

    fn step(&mut self, name: &'static str) -> io::Result<()> {
        self.events.push(name.to_string());
        if self.fail_at == Some(name) {
            Err(io::Error::from_raw_os_error(5)) // ERROR_ACCESS_DENIED / EACCES
        } else {
            Ok(())
        }
    }
}

impl AtomicOps for Recorder {
    fn write_temp(&mut self, temp: &Path, bytes: &[u8]) -> io::Result<()> {
        self.seen_temp = Some(temp.to_path_buf());
        self.seen_bytes = bytes.to_vec();
        self.step("write_temp")
    }

    fn sync_temp(&mut self) -> io::Result<()> {
        self.step("sync_temp")
    }

    fn replace(&mut self, temp: &Path, target: &Path) -> io::Result<()> {
        self.seen_replace = Some((temp.to_path_buf(), target.to_path_buf()));
        self.step("replace")
    }

    fn discard_temp(&mut self, temp: &Path) {
        assert_eq!(
            Some(temp),
            self.seen_temp.as_deref(),
            "discard targets the temp file"
        );
        self.events.push("discard_temp".to_string());
    }
}

#[test]
fn writes_flushes_then_replaces_in_that_order_and_keeps_the_temp_name() {
    let target = Path::new(r"C:\data\settings.json");
    let mut ops = Recorder::default();
    write_atomic_with(target, b"{\"a\":1}", &mut ops).unwrap();

    assert_eq!(ops.events, ["write_temp", "sync_temp", "replace"]);
    assert_eq!(ops.seen_bytes, b"{\"a\":1}");
    let temp = PathBuf::from(r"C:\data\settings.json.tmp");
    assert_eq!(ops.seen_temp.as_deref(), Some(temp.as_path()));
    assert_eq!(
        ops.seen_replace,
        Some((temp, target.to_path_buf())),
        "replace(temp -> target)"
    );
}

#[test]
fn temp_name_is_a_sibling_derived_with_the_json_tmp_extension() {
    for (target, temp) in [
        (r"C:\d\ui-state.json", r"C:\d\ui-state.json.tmp"),
        (
            r"C:\d\stack-folders-v1.json",
            r"C:\d\stack-folders-v1.json.tmp",
        ),
        (r"C:\d\noext", r"C:\d\noext.json.tmp"),
    ] {
        let mut ops = Recorder::default();
        write_atomic_with(Path::new(target), b"x", &mut ops).unwrap();
        assert_eq!(ops.seen_temp.as_deref(), Some(Path::new(temp)), "{target}");
    }
}

#[test]
fn a_failure_at_each_step_stops_discards_the_temp_once_and_keeps_the_original_error() {
    let cases: [(&'static str, &[&str]); 3] = [
        ("write_temp", &["write_temp", "discard_temp"]),
        ("sync_temp", &["write_temp", "sync_temp", "discard_temp"]),
        (
            "replace",
            &["write_temp", "sync_temp", "replace", "discard_temp"],
        ),
    ];
    for (failing, expected_events) in cases {
        let mut ops = Recorder::failing(failing);
        let error = write_atomic_with(Path::new(r"C:\data\x.json"), b"new", &mut ops).unwrap_err();
        assert_eq!(ops.events, expected_events, "failing step {failing}");
        assert_eq!(
            error.raw_os_error(),
            Some(5),
            "{failing}: raw OS error preserved"
        );
        assert_eq!(
            error.kind(),
            io::Error::from_raw_os_error(5).kind(),
            "{failing}: kind preserved"
        );
    }
}

#[test]
fn data_is_never_replaced_before_it_is_flushed() {
    // If the flush fails, replace must not run (the old file must keep its good content).
    let mut ops = Recorder::failing("sync_temp");
    let _ = write_atomic_with(Path::new(r"C:\data\x.json"), b"new", &mut ops);
    assert!(ops.seen_replace.is_none());
}

// ---------------------------------------------------------------- real filesystem

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "jasonshell-atomic-file-{name}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    fn names(&self) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(&self.0)
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        if let Ok(entries) = fs::read_dir(&self.0) {
            for entry in entries.flatten() {
                if let Ok(metadata) = entry.metadata() {
                    let mut permissions = metadata.permissions();
                    #[allow(clippy::permissions_set_readonly_false)]
                    permissions.set_readonly(false);
                    let _ = fs::set_permissions(entry.path(), permissions);
                }
            }
        }
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn creates_a_new_file_with_exact_bytes_and_no_temp_file() {
    let dir = Dir::new("create");
    write_atomic(&dir.path("a.json"), b"{\"v\":1}").unwrap();
    assert_eq!(fs::read(dir.path("a.json")).unwrap(), b"{\"v\":1}");
    assert_eq!(dir.names(), ["a.json"]);
}

#[test]
fn replaces_an_existing_file_completely() {
    let dir = Dir::new("replace");
    fs::write(dir.path("a.json"), vec![b'x'; 4096]).unwrap();
    write_atomic(&dir.path("a.json"), b"short").unwrap();
    assert_eq!(
        fs::read(dir.path("a.json")).unwrap(),
        b"short",
        "no tail of the longer old file"
    );
    assert_eq!(dir.names(), ["a.json"]);
}

#[test]
fn empty_and_large_payloads_round_trip() {
    let dir = Dir::new("sizes");
    write_atomic(&dir.path("empty.json"), b"").unwrap();
    assert_eq!(fs::read(dir.path("empty.json")).unwrap(), b"");
    let large: Vec<u8> = (0..3_000_000u32).map(|n| (n % 251) as u8).collect();
    write_atomic(&dir.path("large.json"), &large).unwrap();
    assert_eq!(fs::read(dir.path("large.json")).unwrap(), large);
    assert_eq!(dir.names(), ["empty.json", "large.json"]);
}

#[test]
fn a_stale_temp_file_from_a_crashed_write_is_overwritten_not_appended() {
    let dir = Dir::new("stale");
    fs::write(dir.path("a.json.tmp"), b"STALE-STALE-STALE-STALE").unwrap();
    write_atomic(&dir.path("a.json"), b"fresh").unwrap();
    assert_eq!(fs::read(dir.path("a.json")).unwrap(), b"fresh");
    assert_eq!(dir.names(), ["a.json"]);
}

#[test]
fn repeated_writes_never_accumulate_files() {
    let dir = Dir::new("repeat");
    for round in 0..25u8 {
        write_atomic(&dir.path("a.json"), &[b'0' + round % 10; 64]).unwrap();
    }
    assert_eq!(fs::read(dir.path("a.json")).unwrap(), vec![b'4'; 64]);
    assert_eq!(dir.names(), ["a.json"]);
}

#[test]
fn a_missing_parent_directory_is_a_not_found_error_and_creates_nothing() {
    let dir = Dir::new("no-parent");
    let error = write_atomic(&dir.path("missing").join("a.json"), b"x").unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::NotFound);
    assert!(dir.names().is_empty());
}

#[cfg(windows)]
#[test]
fn a_read_only_target_reports_an_error_keeps_the_old_content_and_leaves_no_temp() {
    let dir = Dir::new("read-only");
    let target = dir.path("a.json");
    fs::write(&target, b"old").unwrap();
    let mut permissions = fs::metadata(&target).unwrap().permissions();
    permissions.set_readonly(true);
    fs::set_permissions(&target, permissions).unwrap();

    let error = write_atomic(&target, b"new").unwrap_err();

    assert!(
        error.raw_os_error().is_some(),
        "raw OS error is preserved: {error:?}"
    );
    assert_eq!(fs::read(&target).unwrap(), b"old");
    assert_eq!(
        dir.names(),
        ["a.json"],
        "temp must be removed after the failed replace"
    );
}

#[cfg(windows)]
#[test]
fn a_locked_target_reports_an_error_keeps_the_old_content_and_leaves_no_temp() {
    use std::os::windows::fs::OpenOptionsExt;
    let dir = Dir::new("locked");
    let target = dir.path("a.json");
    fs::write(&target, b"old").unwrap();
    // Open without FILE_SHARE_WRITE/DELETE, like a scanner or editor holding the file.
    let lock = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&target)
        .unwrap();

    let error = write_atomic(&target, b"new").unwrap_err();

    assert!(error.raw_os_error().is_some(), "{error:?}");
    drop(lock);
    assert_eq!(fs::read(&target).unwrap(), b"old");
    assert_eq!(dir.names(), ["a.json"]);
}

#[test]
fn a_directory_at_the_target_path_is_an_error_and_stays_intact() {
    let dir = Dir::new("dir-target");
    fs::create_dir(dir.path("a.json")).unwrap();
    fs::write(dir.path("a.json").join("keep.txt"), b"keep").unwrap();

    assert!(write_atomic(&dir.path("a.json"), b"new").is_err());

    assert_eq!(
        fs::read(dir.path("a.json").join("keep.txt")).unwrap(),
        b"keep"
    );
    assert_eq!(dir.names(), ["a.json"], "temp must be removed");
}

#[test]
fn a_read_only_stale_temp_does_not_leave_the_store_unwritable_forever() {
    // A previous crash may leave a read-only temp. Either the write recovers, or it fails WITHOUT
    // touching the live file; it must never silently drop the update and report success.
    let dir = Dir::new("readonly-stale");
    fs::write(dir.path("a.json"), b"old").unwrap();
    fs::write(dir.path("a.json.tmp"), b"stale").unwrap();
    let mut permissions = fs::metadata(dir.path("a.json.tmp")).unwrap().permissions();
    permissions.set_readonly(true);
    fs::set_permissions(dir.path("a.json.tmp"), permissions).unwrap();

    match write_atomic(&dir.path("a.json"), b"new") {
        Ok(()) => assert_eq!(fs::read(dir.path("a.json")).unwrap(), b"new"),
        Err(_) => assert_eq!(fs::read(dir.path("a.json")).unwrap(), b"old"),
    }
}
