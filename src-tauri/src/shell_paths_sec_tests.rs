//! SEC-05 lane A, pure-seam tests for UNC / mapped-remote-drive / dangerous-type
//! policy. These need a NEW production seam; until the fixer adds it this file is
//! intentionally NOT wired (it will not compile).
//!
//! Wire in `shell_paths.rs`:
//! `#[cfg(test)] #[path = "shell_paths_sec_tests.rs"] mod sec_tests;`
//!
//! ASSUMED SEAM (in `shell_paths.rs`):
//!
//! ```ignore
//! /// Environment probes, injectable for tests. Production impl: `Path::exists`,
//! /// `Path::is_dir`, `AssocIsDangerous` (shlwapi) on ".ext", and
//! /// `GetDriveTypeW(root) == DRIVE_REMOTE`.
//! trait ShellPathProbe {
//!     fn exists(&self, path: &Path) -> bool;
//!     fn is_dir(&self, path: &Path) -> bool;
//!     /// true when Windows reports the file's type as dangerous (by extension).
//!     fn is_dangerous_file_type(&self, path: &Path) -> bool;
//!     /// true when the path's drive-letter root is a mapped network drive.
//!     fn is_remote_drive(&self, path: &Path) -> bool;
//! }
//!
//! /// `classify_shell_open_target(path)` == this with the real probe.
//! fn classify_shell_open_target_with<'a>(
//!     path: &'a str,
//!     probe: &dyn ShellPathProbe,
//! ) -> Result<ShellOpenTarget<'a>, String>;
//! ```
//!
//! Rejections must produce an error containing "not allowed". Namespace/device
//! rejection must happen BEFORE any probe call (probes may touch network/device).
use super::*;
use std::path::Path;

#[derive(Default)]
struct Fake {
    exists: bool,
    dir: bool,
    dangerous: bool,
    remote: bool,
}

impl ShellPathProbe for Fake {
    fn exists(&self, _: &Path) -> bool {
        self.exists
    }
    fn is_dir(&self, _: &Path) -> bool {
        self.dir
    }
    fn is_dangerous_file_type(&self, _: &Path) -> bool {
        self.dangerous
    }
    fn is_remote_drive(&self, _: &Path) -> bool {
        self.remote
    }
}

fn file() -> Fake {
    Fake {
        exists: true,
        ..Fake::default()
    }
}

fn dir() -> Fake {
    Fake {
        exists: true,
        dir: true,
        ..Fake::default()
    }
}

fn rejected(path: &str, probe: &Fake) -> bool {
    classify_shell_open_target_with(path, probe)
        .as_ref()
        .is_err_and(|e| e.contains("not allowed"))
}

#[test]
fn local_files_and_folders_are_allowed() {
    assert!(classify_shell_open_target_with(r"C:\Users\u\notes.txt", &file()).is_ok());
    assert!(classify_shell_open_target_with(r"C:\Users\u\Documents", &dir()).is_ok());
}

#[test]
fn dangerous_type_reported_by_windows_is_rejected_even_with_unknown_extension() {
    let probe = Fake {
        dangerous: true,
        ..file()
    };
    assert!(rejected(r"C:\Users\u\payload.zzdanger", &probe));
}

#[test]
fn dangerous_probe_does_not_block_directories() {
    let probe = Fake {
        dangerous: true,
        ..dir()
    };
    assert!(classify_shell_open_target_with(r"C:\Users\u\Folder.app", &probe).is_ok());
}

#[test]
fn unc_files_are_rejected_but_unc_directories_are_allowed() {
    assert!(rejected(r"\\server\share\doc.txt", &file()));
    assert!(rejected(r"\\server\share\sub\doc.txt", &file()));
    assert!(classify_shell_open_target_with(r"\\server\share", &dir()).is_ok());
    assert!(classify_shell_open_target_with(r"\\server\share\folder", &dir()).is_ok());
}

#[test]
fn mapped_remote_drive_files_are_rejected_but_directories_are_allowed() {
    let remote_file = Fake {
        remote: true,
        ..file()
    };
    let remote_dir = Fake {
        remote: true,
        ..dir()
    };
    assert!(rejected(r"Z:\share\doc.txt", &remote_file));
    assert!(classify_shell_open_target_with(r"Z:\share", &remote_dir).is_ok());
    // Same path on a local drive stays allowed.
    assert!(classify_shell_open_target_with(r"Z:\share\doc.txt", &file()).is_ok());
}

#[test]
fn namespace_and_device_paths_are_rejected_without_probing() {
    struct Panics;
    impl ShellPathProbe for Panics {
        fn exists(&self, _: &Path) -> bool {
            panic!("probed exists")
        }
        fn is_dir(&self, _: &Path) -> bool {
            panic!("probed is_dir")
        }
        fn is_dangerous_file_type(&self, _: &Path) -> bool {
            panic!("probed dangerous")
        }
        fn is_remote_drive(&self, _: &Path) -> bool {
            panic!("probed remote")
        }
    }
    for input in [
        r"\\?\C:\Windows\win.ini",
        r"\\.\C:",
        r"\\?\GLOBALROOT\Device\Null",
        r"\\?\UNC\server\share\a.txt",
        r"//?/C:/a.txt",
    ] {
        let result = classify_shell_open_target_with(input, &Panics);
        assert!(
            result.as_ref().is_err_and(|e| e.contains("not allowed")),
            "{input}: {result:?}"
        );
    }
}

#[test]
fn legacy_denylist_and_protocol_rules_still_apply() {
    assert!(rejected(r"C:\x\a.exe", &file()));
    assert!(
        classify_shell_open_target_with("http://example.com", &file())
            .unwrap_err()
            .contains("protocol is not allowed")
    );
    assert!(classify_shell_open_target_with("ms-settings:display", &file()).is_ok());
}
