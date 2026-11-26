//! SEC-02 acceptance (RED until implemented): Everything SDK DLL trust policy.
//!
//! Required seams in `everything_ffi.rs` (all `pub(crate)`):
//!
//! ```ignore
//! pub(crate) struct KnownFolders { pub program_files: Option<PathBuf>, pub program_files_x86: Option<PathBuf> }
//! pub(crate) enum DllLocationClass { AdminOnly, UserWritable }   // Debug + PartialEq
//! pub(crate) fn known_program_files_folders() -> KnownFolders;   // SHGetKnownFolderPath, never env vars
//! pub(crate) fn classify_dll_location(path: &Path, known: &KnownFolders) -> DllLocationClass; // pure, lexical, case-insensitive, `..`-safe
//! pub(crate) fn authenticode_signature_valid(path: &Path) -> bool; // WinVerifyTrust, WTD_REVOKE_NONE, no network
//! pub(crate) fn admit_dll_candidate(path: &Path, known: &KnownFolders, signature_valid: &dyn Fn(&Path) -> bool) -> Result<(), String>;
//! ```
//! AdminOnly => admitted without a signature check. UserWritable => admitted only when `signature_valid`.
use super::*;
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
            std::env::temp_dir().join(format!("jasonshell-sec02-{tag}-{}", std::process::id()));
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
fn classify_accepts_only_paths_under_known_program_files_folders() {
    for path in [
        r"C:\Program Files\Everything\Everything64.dll",
        r"C:\Program Files (x86)\Everything\Everything.dll",
        r"c:\program files\everything\everything64.dll",
        r"C:\PROGRAM FILES (X86)\Everything\Everything64.dll",
        r"C:\Program Files\Everything SDK\dll\Everything64.dll",
    ] {
        assert_eq!(
            classify_dll_location(Path::new(path), &known()),
            DllLocationClass::AdminOnly,
            "{path}"
        );
    }
}

#[test]
fn classify_treats_user_writable_and_lookalike_locations_as_untrusted() {
    for path in [
        r"C:\Users\jane\scoop\apps\everything\current\Everything64.dll",
        r"C:\Users\jane\AppData\Local\Programs\Everything\Everything64.dll",
        r"C:\Program Files Evil\Everything64.dll",
        r"C:\Program Files (x86)Evil\Everything64.dll",
        r"C:\Program Files\..\Users\jane\Everything64.dll",
        r"C:\Program Files\Everything\..\..\Temp\Everything64.dll",
        r"D:\Program Files\Everything\Everything64.dll",
        r"\\server\share\Program Files\Everything64.dll",
        r"Everything64.dll",
        r"Program Files\Everything\Everything64.dll",
        r"C:\Program Files",
    ] {
        assert_eq!(
            classify_dll_location(Path::new(path), &known()),
            DllLocationClass::UserWritable,
            "{path}"
        );
    }
}

#[test]
fn classify_without_resolved_known_folders_trusts_nothing() {
    let none = KnownFolders {
        program_files: None,
        program_files_x86: None,
    };
    assert_eq!(
        classify_dll_location(
            Path::new(r"C:\Program Files\Everything\Everything64.dll"),
            &none
        ),
        DllLocationClass::UserWritable
    );
}

#[test]
fn classify_ignores_environment_variables() {
    // An attacker-controlled %ProgramFiles% must never widen the trusted set; only `KnownFolders` matter.
    let dll = std::env::temp_dir()
        .join("evil-pf")
        .join("Everything64.dll");
    assert_eq!(
        classify_dll_location(&dll, &known()),
        DllLocationClass::UserWritable
    );
}

#[test]
fn admit_skips_signature_check_for_admin_only_locations() {
    let never =
        |_: &Path| -> bool { panic!("signature must not be consulted for admin-only paths") };
    admit_dll_candidate(
        Path::new(r"C:\Program Files\Everything\Everything64.dll"),
        &known(),
        &never,
    )
    .expect("admin-only path admitted");
}

#[test]
fn admit_requires_valid_signature_for_user_writable_locations() {
    let path = Path::new(r"C:\Users\jane\scoop\apps\everything\current\Everything64.dll");
    let reason = admit_dll_candidate(path, &known(), &|_| false)
        .expect_err("unsigned user-writable DLL refused");
    assert!(
        reason.to_ascii_lowercase().contains("signature"),
        "reason mentions signature: {reason}"
    );
    admit_dll_candidate(path, &known(), &|_| true).expect("signed user-writable DLL admitted");
}

#[test]
fn known_folders_come_from_shell_api() {
    let folders = known_program_files_folders();
    let pf = folders
        .program_files
        .expect("FOLDERID_ProgramFiles resolves");
    assert!(pf.is_absolute() && pf.is_dir());
    assert!(pf
        .file_name()
        .unwrap()
        .to_string_lossy()
        .eq_ignore_ascii_case("Program Files"));
    let x86 = folders
        .program_files_x86
        .expect("FOLDERID_ProgramFilesX86 resolves on 64-bit Windows");
    assert!(x86
        .to_string_lossy()
        .to_ascii_lowercase()
        .ends_with("program files (x86)"));
}

#[test]
fn authenticode_accepts_files_with_embedded_microsoft_signature() {
    for file in ["explorer.exe", r"System32\kernel32.dll"] {
        let path = system_root().join(file);
        assert!(
            authenticode_signature_valid(&path),
            "{} should verify",
            path.display()
        );
    }
}

#[test]
fn authenticode_rejects_unsigned_missing_and_tampered_files() {
    let tmp = TempDir::new("sig");
    let unsigned = tmp.0.join("Everything64.dll");
    fs::write(&unsigned, b"MZ not really a signed dll").unwrap();
    assert!(!authenticode_signature_valid(&unsigned), "unsigned file");
    assert!(
        !authenticode_signature_valid(&tmp.0.join("missing.dll")),
        "missing file"
    );

    let tampered = tmp.0.join("kernel32-tampered.dll");
    let mut bytes = fs::read(system_root().join(r"System32\kernel32.dll")).unwrap();
    let offset = bytes.len() / 3;
    bytes[offset] ^= 0xFF;
    fs::write(&tampered, bytes).unwrap();
    assert!(
        !authenticode_signature_valid(&tampered),
        "tampered signed file"
    );
}

#[test]
fn signed_binary_in_user_writable_dir_is_admitted_but_unsigned_is_not() {
    let tmp = TempDir::new("admit");
    let signed = tmp.0.join("Everything64.dll");
    fs::copy(system_root().join(r"System32\kernel32.dll"), &signed).unwrap();
    admit_dll_candidate(&signed, &known(), &authenticode_signature_valid)
        .expect("signature travels with the file");

    let unsigned = tmp.0.join("Everything.dll");
    fs::write(&unsigned, b"MZ fake").unwrap();
    admit_dll_candidate(&unsigned, &known(), &authenticode_signature_valid)
        .expect_err("unsigned DLL in user-writable dir refused");
}
