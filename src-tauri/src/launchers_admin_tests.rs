//! Pure-policy tests for elevated app launches. Never calls ShellExecute (no UAC prompt).
//!
//! Seam: `launchers::validate_admin_launch_target(path: &str) -> Result<(), String>` holds every check
//! `run_app_as_admin` does before elevating (trim, `classify_app_launch_target`, audited extension) and
//! additionally refuses any `shell:AppsFolder\...` target (case-insensitive, after trim): elevation of
//! AppsFolder/AUMID rows is unsupported. `run_app_as_admin` must call it first.

use super::validate_admin_launch_target;

#[test]
fn admin_launch_refuses_any_apps_folder_target() {
    for bad in [
        r"shell:AppsFolder\Foo.exe",
        r"  shell:AppsFolder\Foo.exe ",
        r"SHELL:APPSFOLDER\Foo.exe",
        r"shell:AppsFolder\Microsoft.WindowsCalculator_8wekyb3d8bbwe!App",
    ] {
        assert!(
            validate_admin_launch_target(bad).is_err(),
            "{bad} must be refused"
        );
    }
}

#[test]
fn admin_launch_still_accepts_an_existing_exe() {
    let exe = std::env::current_exe().unwrap();
    assert!(validate_admin_launch_target(&exe.display().to_string()).is_ok());
}

#[test]
fn admin_launch_refuses_missing_and_non_app_paths() {
    assert!(validate_admin_launch_target(r"C:\definitely\missing\x.exe").is_err());
    assert!(validate_admin_launch_target("").is_err());
}
