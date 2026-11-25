//! Behaviour of the staged update installer and the last-attempt marker (child module of `updater_stage`, so private
//! pieces are reachable). Nothing here starts an installer: the "launch" fixtures are not executables, so the OS refuses
//! them (`SEE_MASK_FLAG_NO_UI`: no dialog) after the marker was written, which is exactly the ordering under test.
use super::*;
use std::sync::Mutex;

/// `settle_previous_attempt` reads `%LOCALAPPDATA%`; tests that redirect it hold this lock and restore it.
pub(crate) static LOCAL_APP_DATA: Mutex<()> = Mutex::new(());

struct Sandbox {
    root: PathBuf,
}

impl Sandbox {
    fn new(tag: &str) -> Self {
        let root = std::env::temp_dir().join(format!("jasonshell-stage-{tag}-{}", random_name()));
        fs::create_dir_all(&root).expect("sandbox");
        Self { root }
    }

    fn updates(&self) -> PathBuf {
        self.root.join("JasonShell").join("updates")
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// Runs `body` with `%LOCALAPPDATA%` pointing at the sandbox, then restores it.
fn with_local_app_data<T>(sandbox: &Sandbox, body: impl FnOnce() -> T) -> T {
    let _guard = LOCAL_APP_DATA
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    let previous = std::env::var_os("LOCALAPPDATA");
    std::env::set_var("LOCALAPPDATA", &sandbox.root);
    let result = body();
    match previous {
        Some(value) => std::env::set_var("LOCALAPPDATA", value),
        None => std::env::remove_var("LOCALAPPDATA"),
    }
    result
}

fn not_an_exe() -> Vec<u8> {
    b"this is not a portable executable".repeat(64)
}

#[test]
fn a_held_installer_cannot_be_written_deleted_renamed_or_have_its_directory_removed() {
    let sandbox = Sandbox::new("held");
    let staged =
        StagedInstaller::stage_in(&sandbox.updates(), "0.2.0", &not_an_exe()).expect("stage");
    let path = staged.path.clone();
    assert!(OpenOptions::new().write(true).open(&path).is_err(), "write");
    assert!(
        OpenOptions::new().append(true).open(&path).is_err(),
        "append"
    );
    assert!(fs::remove_file(&path).is_err(), "delete");
    assert!(
        fs::rename(&path, path.with_extension("swapped")).is_err(),
        "rename"
    );
    let _ = fs::remove_dir_all(&staged.dir);
    assert!(
        path.exists(),
        "the held file survives an attempt to remove its directory"
    );
    assert_eq!(
        fs::read(&path).unwrap(),
        not_an_exe(),
        "content untouched by every attempt"
    );
    drop(staged);
}

#[test]
fn staging_creates_a_random_private_directory_under_the_updates_root_and_nowhere_else() {
    let sandbox = Sandbox::new("dir");
    let a = StagedInstaller::stage_in(&sandbox.updates(), "0.2.0", &not_an_exe()).expect("a");
    let b = StagedInstaller::stage_in(&sandbox.updates(), "0.2.0", &not_an_exe()).expect("b");
    assert_ne!(a.dir, b.dir, "unpredictable per-stage directory");
    for staged in [&a, &b] {
        assert_eq!(staged.dir.parent(), Some(sandbox.updates().as_path()));
        assert_eq!(staged.path.parent(), Some(staged.dir.as_path()));
        assert!(staged
            .path
            .file_name()
            .unwrap()
            .to_string_lossy()
            .ends_with("-setup.exe"));
    }
}

#[test]
fn unsafe_versions_never_reach_the_file_system() {
    let sandbox = Sandbox::new("unsafe");
    for bad in ["", "..\\evil", "1/2", "a b", "1.0.0+meta", "x\u{0}y"] {
        assert!(
            StagedInstaller::stage_in(&sandbox.updates(), bad, &not_an_exe()).is_err(),
            "{bad:?}"
        );
    }
    assert!(
        !sandbox.updates().exists(),
        "nothing was created for a refused version"
    );
}

#[test]
fn a_hash_mismatch_refuses_the_launch_but_the_attempt_is_still_recorded() {
    let sandbox = Sandbox::new("hash");
    let mut staged =
        StagedInstaller::stage_in(&sandbox.updates(), "0.2.0", &not_an_exe()).expect("stage");
    staged.sha256[0] ^= 0xFF; // what the verified package hashed to no longer matches what is on disk
    let error = staged.launch().expect_err("must refuse");
    assert!(error.to_string().contains("does not match"), "{error}");
    assert!(!staged.launched, "nothing was started");
    // The marker is written before the re-hash by design: the exit is already irreversible, so the next start must be
    // able to say "the installer did not finish" even when the launch was refused here.
    let marker = fs::read_to_string(sandbox.updates().join(MARKER_FILE)).expect("marker exists");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&marker).unwrap(),
        serde_json::json!({"version": "0.2.0"})
    );
    assert_eq!(
        decide(Some("0.2.0"), "0.1.0"),
        PreviousAttempt::Incomplete,
        "and the next start reports it"
    );
}

#[test]
fn the_marker_is_written_before_the_installer_is_started() {
    let sandbox = Sandbox::new("marker");
    let mut staged =
        StagedInstaller::stage_in(&sandbox.updates(), "0.2.0", &not_an_exe()).expect("stage");
    // The fixture is not a PE file, so the OS refuses to start it: the launch fails AFTER the marker was recorded.
    assert!(
        staged.launch().is_err(),
        "a non-executable is never started"
    );
    assert!(!staged.launched);
    let marker = fs::read_to_string(sandbox.updates().join(MARKER_FILE)).expect("marker exists");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&marker).unwrap(),
        serde_json::json!({"version": "0.2.0"}),
        "version only"
    );
    assert!(
        staged.dir.exists(),
        "the staged file is still held for a retry or cleanup"
    );
}

#[test]
fn dropping_an_unlaunched_installer_removes_its_directory() {
    let sandbox = Sandbox::new("drop");
    let staged =
        StagedInstaller::stage_in(&sandbox.updates(), "0.2.0", &not_an_exe()).expect("stage");
    let dir = staged.dir.clone();
    drop(staged);
    assert!(!dir.exists());
}

#[test]
fn a_launched_installers_directory_survives_the_drop_so_the_running_setup_keeps_its_file() {
    let sandbox = Sandbox::new("launched");
    let mut staged =
        StagedInstaller::stage_in(&sandbox.updates(), "0.2.0", &not_an_exe()).expect("stage");
    staged.launched = true; // as after a successful ShellExecute
    let dir = staged.dir.clone();
    drop(staged);
    assert!(dir.exists(), "only the next start removes it");
}

#[test]
fn startup_removes_leftover_directories_and_the_marker_and_reports_nothing_without_one() {
    let sandbox = Sandbox::new("leftover");
    let updates = sandbox.updates();
    fs::create_dir_all(updates.join("aaaa")).unwrap();
    fs::write(
        updates.join("aaaa").join("JasonShell-0.2.0-setup.exe"),
        b"x",
    )
    .unwrap();
    fs::create_dir_all(updates.join("bbbb")).unwrap();
    let verdict = with_local_app_data(&sandbox, || settle_previous_attempt("0.1.0"));
    assert_eq!(verdict, PreviousAttempt::NoAttempt);
    assert!(
        !updates.join("aaaa").exists() && !updates.join("bbbb").exists(),
        "leftovers removed"
    );
}

#[test]
fn startup_reports_an_installer_that_never_finished_and_consumes_the_marker() {
    let sandbox = Sandbox::new("incomplete");
    let updates = sandbox.updates();
    fs::create_dir_all(&updates).unwrap();
    fs::write(updates.join(MARKER_FILE), r#"{"version":"0.2.0"}"#).unwrap();
    assert_eq!(
        with_local_app_data(&sandbox, || settle_previous_attempt("0.1.0")),
        PreviousAttempt::Incomplete
    );
    assert!(
        !updates.join(MARKER_FILE).exists(),
        "reported once, then forgotten"
    );
    assert_eq!(
        with_local_app_data(&sandbox, || settle_previous_attempt("0.1.0")),
        PreviousAttempt::NoAttempt
    );
}

#[test]
fn startup_after_a_successful_update_is_completed() {
    let sandbox = Sandbox::new("completed");
    fs::create_dir_all(sandbox.updates()).unwrap();
    fs::write(
        sandbox.updates().join(MARKER_FILE),
        r#"{"version":"0.2.0"}"#,
    )
    .unwrap();
    assert_eq!(
        with_local_app_data(&sandbox, || settle_previous_attempt("0.2.0")),
        PreviousAttempt::Completed
    );
}

#[test]
fn hostile_markers_are_ignored_not_trusted() {
    let sandbox = Sandbox::new("hostile");
    let updates = sandbox.updates();
    fs::create_dir_all(&updates).unwrap();
    let huge = format!(r#"{{"version":"{}"}}"#, "1".repeat(4096));
    for content in [
        "not json",
        r#"{"version":"..\\..\\evil"}"#,
        r#"{"version":42}"#,
        r#"{}"#,
        huge.as_str(),
    ] {
        fs::write(updates.join(MARKER_FILE), content).unwrap();
        assert_eq!(
            with_local_app_data(&sandbox, || settle_previous_attempt("0.1.0")),
            PreviousAttempt::NoAttempt,
            "{content:.40}"
        );
    }
}
