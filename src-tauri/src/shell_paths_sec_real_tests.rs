//! SEC-05 lane A, real-machine tests (no new seam needed): drive
//! `classify_shell_open_target` / `open_shell_path_blocking` against real temp
//! files and the real Windows file-type database (`AssocIsDangerous`).
//!
//! Wired in `shell_paths.rs` as `#[cfg(test)] #[path = "shell_paths_sec_real_tests.rs"] mod sec_real_tests;`
use super::*;
use std::path::PathBuf;

fn temp_root(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "jasonshell-sec05-{name}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&root).unwrap();
    root
}

#[cfg(windows)]
fn windows_says_dangerous(extension: &str) -> bool {
    use windows::core::PCWSTR;
    use windows::Win32::UI::Shell::AssocIsDangerous;
    let wide: Vec<u16> = format!(".{extension}")
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: `wide` is a NUL-terminated UTF-16 buffer alive for the call.
    unsafe { AssocIsDangerous(PCWSTR(wide.as_ptr())).as_bool() }
}

/// Launchable types the current hard-coded denylist does not contain.
const DENYLIST_GAPS: &[&str] = &[
    "appref-ms",
    "settingcontent-ms",
    "library-ms",
    "scf",
    "hta",
    "pif",
    "wsh",
    "vbe",
    "inf",
    "application",
    "gadget",
    "jar",
    "chm",
    "msp",
    "mst",
    "ps1xml",
    "psc1",
];

#[test]
fn shell_open_rejects_launchable_types_missing_from_the_current_denylist() {
    let root = temp_root("gaps");
    let mut missed = Vec::new();
    for ext in DENYLIST_GAPS {
        let file = root.join(format!("payload.{ext}"));
        std::fs::write(&file, b"x").unwrap();
        let path = file.to_string_lossy().into_owned();
        let result = classify_shell_open_target(&path);
        if !result.as_ref().is_err_and(|e| e.contains("not allowed")) {
            missed.push(*ext);
        }
    }
    std::fs::remove_dir_all(root).ok();
    assert!(missed.is_empty(), "types wrongly allowed: {missed:?}");
}

#[cfg(windows)]
#[test]
fn shell_open_rejects_every_type_windows_reports_as_dangerous() {
    let root = temp_root("assoc");
    let candidates = [
        "exe",
        "bat",
        "cmd",
        "com",
        "scr",
        "pif",
        "hta",
        "vbs",
        "vbe",
        "js",
        "jse",
        "wsf",
        "wsh",
        "ps1",
        "msi",
        "msp",
        "lnk",
        "url",
        "reg",
        "cpl",
        "inf",
        "scf",
        "jar",
        "chm",
        "application",
        "gadget",
        "appref-ms",
        "settingcontent-ms",
        "library-ms",
        "txt",
        "png",
        "pdf",
        "md",
    ];
    let mut dangerous_seen = 0;
    let mut allowed_but_dangerous = Vec::new();
    for ext in candidates {
        if !windows_says_dangerous(ext) {
            continue;
        }
        dangerous_seen += 1;
        let file = root.join(format!("payload.{ext}"));
        std::fs::write(&file, b"x").unwrap();
        let path = file.to_string_lossy().into_owned();
        let result = classify_shell_open_target(&path);
        if !result.as_ref().is_err_and(|e| e.contains("not allowed")) {
            allowed_but_dangerous.push(ext);
        }
    }
    std::fs::remove_dir_all(root).ok();
    eprintln!("AssocIsDangerous true for {dangerous_seen} candidate types");
    assert!(
        dangerous_seen >= 5,
        "oracle returned too few dangerous types"
    );
    assert!(
        allowed_but_dangerous.is_empty(),
        "AssocIsDangerous true but open allowed: {allowed_but_dangerous:?}"
    );
}

#[test]
fn shell_open_still_allows_ordinary_documents_and_folders() {
    let root = temp_root("benign");
    let doc = root.join("notes.txt");
    std::fs::write(&doc, b"hi").unwrap();
    assert!(classify_shell_open_target(&doc.to_string_lossy()).is_ok());
    assert!(classify_shell_open_target(&root.to_string_lossy()).is_ok());
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn shell_open_rejects_win32_device_and_namespace_paths_even_for_real_files() {
    let root = temp_root("namespace");
    let doc = root.join("notes.txt");
    std::fs::write(&doc, b"hi").unwrap();
    let plain = doc.to_string_lossy().into_owned();
    let inputs = [
        format!(r"\\?\{plain}"),
        format!(r"\\.\{plain}"),
        format!(r"\\?\{}", root.to_string_lossy()),
        r"\\?\GLOBALROOT\Device\HarddiskVolume1\Windows\notepad.exe".to_string(),
        r"\\.\GLOBALROOT\Device\HarddiskVolume1\Windows\notepad.exe".to_string(),
        r"\\?\UNC\server\share\a.txt".to_string(),
        r"\\.\C:".to_string(),
        r"\\.\PhysicalDrive0".to_string(),
        r"//?/C:/Windows/win.ini".to_string(),
        r"//./C:/Windows/win.ini".to_string(),
    ];
    let mut wrongly_handled = Vec::new();
    for input in inputs {
        let result = classify_shell_open_target(&input);
        if !result.as_ref().is_err_and(|e| e.contains("not allowed")) {
            wrongly_handled.push(format!("{input} -> {result:?}"));
        }
    }
    std::fs::remove_dir_all(root).ok();
    assert!(
        wrongly_handled.is_empty(),
        "must be rejected as 'not allowed' (not merely missing): {wrongly_handled:#?}"
    );
}

#[test]
fn open_shell_path_blocking_refuses_namespace_paths_before_any_shell_call() {
    // The Err path returns before ShellExecute; accepted inputs are never run here.
    let result = open_shell_path_blocking(r"\\?\GLOBALROOT\Device\Null".to_string());
    assert!(
        result.as_ref().is_err_and(|e| e.contains("not allowed")),
        "{result:?}"
    );
}

#[test]
fn open_with_picker_applies_the_same_hardening() {
    let root = temp_root("picker");
    let file = root.join("payload.hta");
    std::fs::write(&file, b"x").unwrap();
    assert!(classify_open_with_picker_target(&file.to_string_lossy()).is_err());
    let doc = root.join("a.txt");
    std::fs::write(&doc, b"x").unwrap();
    let namespace = format!(r"\\?\{}", doc.to_string_lossy());
    assert!(classify_open_with_picker_target(&namespace).is_err());
    std::fs::remove_dir_all(root).ok();
}
