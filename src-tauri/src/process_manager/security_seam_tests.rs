//! SEC-07 acceptance, new seams (RED until implemented).
//!
//! ```ignore
//! /// Pure. Some(reason) => refuse kill. Reason text contains "protected process <pid>".
//! /// Refuses: pid 0, pid 4, current_pid, and name (with/without ".exe", case-insensitive) in
//! /// {smss,csrss,wininit,winlogon,services,lsass,lsaiso} when the image path is under `system32_dir`
//! /// (`<SystemRoot>\System32`, lowercase-normalised compare) OR the path is unknown (fail closed).
//! /// A known path elsewhere (e.g. C:\tmp\lsass.exe) is NOT protected by name.
//! fn critical_process_refusal(pid: u32, name: &str, image_path: Option<&str>, current_pid: u32, system32_dir: &str) -> Option<String>;
//! /// Real: IsProcessCritical via PROCESS_QUERY_LIMITED_INFORMATION handle; false if it cannot be opened.
//! /// (windows_impl, pub(super)) kill_process must refuse when this is true.
//! fn is_process_critical(pid: u32) -> bool;
//! ```
use super::{critical_process_refusal, windows_impl};

const SYS32: &str = r"c:\windows\system32";

#[test]
fn refuses_ids_and_self() {
    for pid in [0u32, 4, 42] {
        let reason = critical_process_refusal(pid, "anything", Some(r"c:\tools\a.exe"), 42, SYS32)
            .unwrap_or_else(|| panic!("pid {pid} must be refused"));
        assert!(
            reason.contains(&format!("protected process {pid}")),
            "{reason}"
        );
    }
    assert!(critical_process_refusal(43, "node", Some(r"c:\tools\node.exe"), 42, SYS32).is_none());
}

#[test]
fn refuses_fixed_system32_set_by_full_path() {
    for name in [
        "smss",
        "csrss",
        "wininit",
        "winlogon",
        "services",
        "lsass",
        "lsaiso",
        "LSASS.EXE",
        "Csrss.exe",
    ] {
        let path = format!(
            r"c:\windows\system32\{}",
            if name.contains('.') {
                name.to_ascii_lowercase()
            } else {
                format!("{name}.exe")
            }
        );
        assert!(
            critical_process_refusal(500, name, Some(&path), 42, SYS32).is_some(),
            "{name}"
        );
    }
}

#[test]
fn unknown_path_for_fixed_name_fails_closed() {
    assert!(critical_process_refusal(500, "lsass", None, 42, SYS32).is_some());
    assert!(critical_process_refusal(500, "csrss.exe", None, 42, SYS32).is_some());
    assert!(critical_process_refusal(500, "node", None, 42, SYS32).is_none());
}

#[test]
fn same_name_outside_system32_is_not_protected_by_name() {
    for path in [
        r"c:\tmp\lsass.exe",
        r"c:\windows\lsass.exe",
        r"c:\windows\system32\sub\lsass.exe",
        r"c:\windows\system32x\lsass.exe",
    ] {
        assert!(
            critical_process_refusal(500, "lsass", Some(path), 42, SYS32).is_none(),
            "{path}"
        );
    }
}

#[test]
fn non_listed_system32_binaries_are_not_blanket_protected() {
    assert!(critical_process_refusal(
        500,
        "notepad",
        Some(r"c:\windows\system32\notepad.exe"),
        42,
        SYS32
    )
    .is_none());
}

#[test]
fn is_process_critical_is_false_for_this_process_and_unopenable_pids() {
    assert!(!windows_impl::is_process_critical(std::process::id()));
    assert!(!windows_impl::is_process_critical(u32::MAX - 3));
}
