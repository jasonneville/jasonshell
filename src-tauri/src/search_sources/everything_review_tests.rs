//! SEC-02 review follow-ups: release gate, signer pinning, cache verdict stability, path-free reason.
//! Seams used: `admit_for_load_with(allow_dev, path, known, verify)`, `pinned_signature_valid(path, None)`,
//! `cached_pinned_signature_valid(path)`, `SIGNATURE_SKIP_REASON`.
use super::*;
use std::cell::Cell;
use std::fs;
use std::path::{Path, PathBuf};

fn known() -> KnownFolders {
    KnownFolders {
        program_files: Some(PathBuf::from(r"C:\Program Files")),
        program_files_x86: Some(PathBuf::from(r"C:\Program Files (x86)")),
    }
}

fn system_root() -> PathBuf {
    PathBuf::from(std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_string()))
}

struct TempDir(PathBuf);
impl TempDir {
    fn new(tag: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("jasonshell-sec02r-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("temp dir");
        Self(dir)
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn release_gate_refuses_unsigned_user_writable_dll_with_path_free_reason() {
    let tmp = TempDir::new("gate");
    let dll = tmp.0.join("Everything64.dll");
    fs::write(&dll, b"MZ unsigned").unwrap();
    let reason = admit_for_load_with(false, &dll, &known(), &cached_pinned_signature_valid)
        .expect_err("release gate refuses unsigned user-writable DLL");
    assert!(
        reason.to_ascii_lowercase().contains("signature"),
        "{reason}"
    );
    let dir = tmp.0.to_string_lossy().to_ascii_lowercase();
    assert!(!reason.to_ascii_lowercase().contains(&dir), "{reason}");
    assert!(!reason.contains("Everything64.dll"), "{reason}");
}

#[test]
fn surfaced_skip_reason_is_path_free() {
    assert!(SIGNATURE_SKIP_REASON
        .to_ascii_lowercase()
        .contains("signature"));
    assert!(!SIGNATURE_SKIP_REASON.contains('\\') && !SIGNATURE_SKIP_REASON.contains(":\\"));
}

#[test]
fn dev_leniency_only_applies_when_allow_dev_is_set() {
    let path = Path::new(r"C:\Users\jane\scoop\apps\everything\current\Everything64.dll");
    assert!(admit_for_load_with(true, path, &known(), &|_| false).is_ok());
    assert!(admit_for_load_with(false, path, &known(), &|_| false).is_err());
}

#[test]
fn admin_only_locations_never_consult_the_verifier_in_release_mode() {
    let calls = Cell::new(0);
    let verify = |_: &Path| {
        calls.set(calls.get() + 1);
        false
    };
    admit_for_load_with(
        false,
        Path::new(r"C:\Program Files\Everything\Everything64.dll"),
        &known(),
        &verify,
    )
    .expect("admin-only admitted");
    assert_eq!(calls.get(), 0);
}

#[test]
fn validly_signed_non_voidtools_binary_in_user_writable_dir_is_refused() {
    let tmp = TempDir::new("pin");
    for source in ["explorer.exe", r"System32\kernel32.dll"] {
        let copy = tmp.0.join("Everything64.dll");
        fs::copy(system_root().join(source), &copy).unwrap();
        assert!(
            authenticode_signature_valid(&copy),
            "{source}: trust alone passes"
        );
        assert!(
            !pinned_signature_valid(&copy, None),
            "{source}: signer pin must refuse"
        );
        assert!(
            admit_for_load_with(false, &copy, &known(), &cached_pinned_signature_valid).is_err(),
            "Microsoft-signed {source} must not pass as the Everything SDK DLL"
        );
    }
}

#[test]
fn admission_cache_returns_stable_verdicts_and_tracks_file_changes() {
    let tmp = TempDir::new("cache");
    let dll = tmp.0.join("Everything64.dll");
    fs::copy(system_root().join("explorer.exe"), &dll).unwrap();
    let first = cached_pinned_signature_valid(&dll);
    assert_eq!(first, cached_pinned_signature_valid(&dll));
    assert_eq!(first, pinned_signature_valid(&dll, None));
    // Replacing the file (different size) must not reuse the earlier verdict.
    fs::write(&dll, b"MZ replaced").unwrap();
    assert!(!cached_pinned_signature_valid(&dll));
}

fn sharing_violation(error: &std::io::Error) -> bool {
    error.raw_os_error() == Some(32)
}

#[test]
fn held_handle_denies_write_and_delete_but_not_read_until_dropped() {
    let tmp = TempDir::new("held");
    let dll = tmp.0.join("version.dll");
    fs::copy(system_root().join(r"System32\version.dll"), &dll).unwrap();
    let held = open_held_file(&dll).expect("open held");
    let write = fs::OpenOptions::new().write(true).open(&dll);
    assert!(
        write.as_ref().is_err_and(sharing_violation),
        "write while held: {write:?}"
    );
    let delete = fs::remove_file(&dll);
    assert!(
        delete.as_ref().is_err_and(sharing_violation),
        "delete while held: {delete:?}"
    );
    assert!(fs::File::open(&dll).is_ok(), "read sharing stays allowed");
    drop(held);
    fs::OpenOptions::new()
        .write(true)
        .open(&dll)
        .expect("write allowed after the hold is released");
}

#[test]
fn production_hold_verify_load_path_loads_a_real_dll_and_releases_everything() {
    let tmp = TempDir::new("load");
    let dll = tmp.0.join("version.dll");
    fs::copy(system_root().join(r"System32\version.dll"), &dll).unwrap();
    // allow_dev skips only the admission verdict; the hold + load path is the production one.
    let library = load_admitted_library(&dll, &known(), true).expect("loader accepts held handle");
    // SAFETY: symbol lookup only, never called.
    let symbol =
        unsafe { library.get::<unsafe extern "system" fn()>(b"GetFileVersionInfoSizeW\0") };
    assert!(symbol.is_ok(), "module really loaded from the copy");
    drop(symbol);
    drop(library);
    // Hold released and module unloaded: nothing keeps the file or directory alive.
    fs::remove_file(&dll).expect("no leaked handle or mapped image after unload");
}

#[test]
fn refused_candidate_does_not_leak_the_held_handle() {
    let tmp = TempDir::new("refuse");
    let dll = tmp.0.join("Everything64.dll");
    fs::write(&dll, b"MZ unsigned").unwrap();
    assert!(load_admitted_library(&dll, &known(), false).is_err());
    fs::remove_file(&dll).expect("handle released after refusal");
}

#[test]
fn signed_non_voidtools_dll_is_refused_by_the_production_load_path_in_release_mode() {
    let tmp = TempDir::new("relpin");
    let dll = tmp.0.join("Everything64.dll");
    fs::copy(system_root().join(r"System32\version.dll"), &dll).unwrap();
    assert!(load_admitted_library(&dll, &known(), false).is_err());
    fs::remove_file(&dll).expect("handle released after refusal");
}

#[test]
fn signer_pin_is_exact_not_substring() {
    for ok in [
        "voidtools",
        "VoidTools",
        " voidtools ",
        "VOIDTOOLS",
        "voidtools PTY LTD",
        "VOIDTOOLS pty ltd",
        " voidtools PTY LTD ",
    ] {
        assert!(signer_matches_pin(ok), "{ok:?} should match");
    }
    for bad in [
        "voidtools-evil Ltd",
        "notvoidtools",
        "voidtools evil",
        "evil voidtools",
        "voidtoolsx",
        "",
        "voidtools PTY LTD evil",
        "evil voidtools PTY LTD",
        "voidtools PTY",
        "voidtools PTY LTDx",
        "voidtools  PTY LTD",
    ] {
        assert!(!signer_matches_pin(bad), "{bad:?} must not match");
    }
}

#[test]
fn genuine_voidtools_sdk_dll_passes_pinned_signature_check() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join(".local/Everything-SDK/dll/Everything64.dll");
    if !path.exists() {
        eprintln!("SKIP: {} not present", path.display());
        return;
    }
    assert!(
        pinned_signature_valid(&path, None),
        "genuine voidtools-signed DLL must satisfy the signer pin"
    );
}

#[test]
fn load_flags_depend_on_location_class() {
    use libloading::os::windows::{LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32};
    assert_eq!(
        load_flags_for(DllLocationClass::UserWritable),
        LOAD_LIBRARY_SEARCH_SYSTEM32,
        "user-writable: System32 only, never the DLL's own (attacker-writable) directory"
    );
    assert_eq!(
        load_flags_for(DllLocationClass::AdminOnly),
        LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32
    );
}
