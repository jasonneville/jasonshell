use crate::ipc::IpcError;
use std::path::Path;

#[tauri::command]
#[specta::specta]
pub async fn open_shell_path(window: tauri::WebviewWindow, path: String) -> Result<(), IpcError> {
    crate::ipc::policy::authorize(&window, "open_shell_path")?;
    (crate::ipc::blocking::run_blocking("open_shell_path", move || open_shell_path_blocking(path))
        .await)
        .map_err(IpcError::from)
}

pub(crate) fn open_shell_path_blocking(path: String) -> Result<(), String> {
    let path = path.trim();
    if path.is_empty() {
        return Err("Shell path is empty".to_string());
    }

    let target = classify_shell_open_target(path)?;
    open_path(target.as_shell_value())
}

#[tauri::command]
#[specta::specta]
pub async fn launch_app_path(window: tauri::WebviewWindow, path: String) -> Result<(), IpcError> {
    crate::ipc::policy::authorize(&window, "launch_app_path")?;
    (crate::ipc::blocking::run_blocking("launch_app_path", move || launch_app_path_blocking(path))
        .await)
        .map_err(IpcError::from)
}

pub(crate) fn launch_app_path_blocking(path: String) -> Result<(), String> {
    let path = path.trim();
    if path.is_empty() {
        return Err("Application path is empty".to_string());
    }

    let target = classify_app_launch_target(path)?;
    open_path(target)
}

#[derive(Debug)]
enum ShellOpenTarget<'a> {
    LocalPath(&'a str),
    WindowsSettings(&'a str),
}

impl<'a> ShellOpenTarget<'a> {
    fn as_shell_value(&self) -> &'a str {
        match self {
            ShellOpenTarget::LocalPath(path) | ShellOpenTarget::WindowsSettings(path) => path,
        }
    }
}

fn classify_open_with_picker_target(path: &str) -> Result<ShellOpenTarget<'_>, String> {
    let lower = path.to_ascii_lowercase();
    if lower.starts_with("ms-settings:")
        || lower.contains("://")
        || lower.starts_with("file:")
        || looks_like_protocol(path)
    {
        return Err("Shell path protocol is not allowed".to_string());
    }

    let target = classify_shell_open_target(path)?;
    if Path::new(path).is_dir() {
        return Err("Open with is only available for files".to_string());
    }
    Ok(target)
}

/// Environment probes behind the shell-open policy, injectable for tests.
trait ShellPathProbe {
    fn exists(&self, path: &Path) -> bool;
    fn is_dir(&self, path: &Path) -> bool;
    /// Windows reports the file's type (by extension) as dangerous.
    fn is_dangerous_file_type(&self, path: &Path) -> bool;
    /// The path's drive root is a mapped network drive (or the path is UNC).
    fn is_remote_drive(&self, path: &Path) -> bool;
}

struct RealShellPathProbe;

impl ShellPathProbe for RealShellPathProbe {
    fn exists(&self, path: &Path) -> bool {
        path.exists()
    }

    fn is_dir(&self, path: &Path) -> bool {
        path.is_dir()
    }

    fn is_dangerous_file_type(&self, path: &Path) -> bool {
        let Some(extension) = shell_file_extension(path) else {
            return false;
        };
        assoc_is_dangerous(&extension)
    }

    fn is_remote_drive(&self, path: &Path) -> bool {
        path_is_on_remote_drive(path)
    }
}

#[cfg(target_os = "windows")]
fn assoc_is_dangerous(extension: &str) -> bool {
    use windows::core::PCWSTR;
    use windows::Win32::UI::Shell::AssocIsDangerous;

    let wide: Vec<u16> = format!(".{extension}")
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: `wide` is a NUL-terminated UTF-16 buffer alive for the call.
    unsafe { AssocIsDangerous(PCWSTR(wide.as_ptr())).as_bool() }
}

#[cfg(not(target_os = "windows"))]
fn assoc_is_dangerous(_extension: &str) -> bool {
    false
}

#[cfg(target_os = "windows")]
fn path_is_on_remote_drive(path: &Path) -> bool {
    use std::path::{Component, Prefix};
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::GetDriveTypeW;

    // DRIVE_REMOTE (winbase.h); the constant lives behind a feature this crate
    // does not enable.
    const DRIVE_REMOTE: u32 = 4;

    let Ok(absolute) = std::path::absolute(path) else {
        // Cannot resolve the path: treat as remote so files fail closed.
        return true;
    };
    let Some(Component::Prefix(prefix)) = absolute.components().next() else {
        return false;
    };
    match prefix.kind() {
        Prefix::Disk(letter) => {
            let root: Vec<u16> = format!("{}:\\", char::from(letter.to_ascii_uppercase()))
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            // SAFETY: `root` is a NUL-terminated UTF-16 buffer alive for the call.
            unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) == DRIVE_REMOTE }
        }
        Prefix::UNC(..) => true,
        _ => true,
    }
}

#[cfg(not(target_os = "windows"))]
fn path_is_on_remote_drive(_path: &Path) -> bool {
    false
}

/// `\\?\`, `\\.\`, `//?/`, `//./`, `\??\` and GLOBALROOT reach device or
/// namespace objects that bypass normal path validation.
fn is_namespace_or_device_path(path: &str) -> bool {
    let normalized = path.replace('/', "\\").to_ascii_lowercase();
    normalized.starts_with("\\\\?\\")
        || normalized.starts_with("\\\\.\\")
        || normalized.starts_with("\\??\\")
        || normalized.contains("globalroot")
}

fn is_unc_path(path: &str) -> bool {
    path.starts_with("\\\\") || path.starts_with("//")
}

fn classify_shell_open_target(path: &str) -> Result<ShellOpenTarget<'_>, String> {
    classify_shell_open_target_with(path, &RealShellPathProbe)
}

fn classify_shell_open_target_with<'a>(
    path: &'a str,
    probe: &dyn ShellPathProbe,
) -> Result<ShellOpenTarget<'a>, String> {
    // Before any probe: probing a device or network path can itself block or act.
    if is_namespace_or_device_path(path) {
        return Err("Shell path namespace or device paths are not allowed".to_string());
    }
    let lower = path.to_ascii_lowercase();
    if lower.starts_with("ms-settings:") {
        return validate_ms_settings_uri(path).map(|_| ShellOpenTarget::WindowsSettings(path));
    }
    if lower.contains("://") || lower.starts_with("file:") || looks_like_protocol(path) {
        return Err("Shell path protocol is not allowed".to_string());
    }
    // Alternate data streams (`file.txt:payload.hta`) hide the real file type.
    if path
        .char_indices()
        .any(|(index, ch)| ch == ':' && index != 1)
    {
        return Err("Shell path stream syntax is not allowed".to_string());
    }

    let local_path = Path::new(path);
    if !probe.exists(local_path) {
        return Err(format!("Shell path does not exist: {path}"));
    }
    if is_executable_shell_path(local_path) {
        return Err("Shell path executable or script launch is not allowed".to_string());
    }
    if !probe.is_dir(local_path) {
        if probe.is_dangerous_file_type(local_path) {
            return Err("Shell path dangerous file type is not allowed".to_string());
        }
        if is_unc_path(path) || probe.is_remote_drive(local_path) {
            return Err("Shell path network file launch is not allowed".to_string());
        }
    }
    Ok(ShellOpenTarget::LocalPath(path))
}

/// Lowercase extension as Windows resolves it: trailing dots and spaces in the
/// file name are ignored (`payload.hta.` opens `payload.hta`).
fn shell_file_extension(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_str()?;
    let name = name.trim_end_matches(['.', ' ']);
    let (_, extension) = name.rsplit_once('.')?;
    (!extension.is_empty()).then(|| extension.to_ascii_lowercase())
}

pub(crate) fn classify_app_launch_target(path: &str) -> Result<&str, String> {
    // Store/MSIX apps: `shell:AppsFolder\<AUMID>` has no file to check; only a strictly valid AUMID passes.
    if crate::search::providers::apps_folder::is_apps_folder_path(path) {
        return crate::search::providers::apps_folder::apps_folder_aumid(path)
            .map(|_| path)
            .ok_or_else(|| "Application AUMID is invalid".to_string());
    }
    if path.contains("://")
        || path.to_ascii_lowercase().starts_with("file:")
        || looks_like_protocol(path)
    {
        return Err("Application path protocol is not allowed".to_string());
    }

    let local_path = Path::new(path);
    if !local_path.exists() {
        return Err(format!("Application path does not exist: {path}"));
    }
    if !is_audited_app_launch_path(local_path) {
        return Err("Application path extension is not allowed".to_string());
    }
    Ok(path)
}

fn validate_ms_settings_uri(path: &str) -> Result<(), String> {
    let Some((scheme, suffix)) = path.split_once(':') else {
        return Err("Windows Settings URI is invalid".to_string());
    };
    if !scheme.eq_ignore_ascii_case("ms-settings") {
        return Err("Windows Settings URI is invalid".to_string());
    }
    if suffix
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'))
    {
        return Ok(());
    }
    Err("Windows Settings URI is invalid".to_string())
}

fn looks_like_protocol(path: &str) -> bool {
    let Some((scheme, _)) = path.split_once(':') else {
        return false;
    };
    !scheme.is_empty()
        && scheme.chars().all(|ch| {
            ch.is_ascii_alphabetic() || ch.is_ascii_digit() || matches!(ch, '+' | '-' | '.')
        })
        && !is_windows_drive_path(path)
}

fn is_windows_drive_path(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.len() >= 3
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/')
        && bytes[0].is_ascii_alphabetic()
}

fn is_executable_shell_path(path: &Path) -> bool {
    shell_file_extension(path).is_some_and(|extension| {
        matches!(
            extension.as_str(),
            "exe"
                | "com"
                | "bat"
                | "cmd"
                | "ps1"
                | "psm1"
                | "vbs"
                | "js"
                | "jse"
                | "wsf"
                | "msi"
                | "msc"
                | "scr"
                | "lnk"
                | "url"
                | "cpl"
                | "reg"
                | "appref-ms"
                | "settingcontent-ms"
                | "library-ms"
                | "search-ms"
                | "searchconnector-ms"
                | "scf"
                | "hta"
                | "pif"
                | "wsh"
                | "wsc"
                | "sct"
                | "vbe"
                | "inf"
                | "application"
                | "gadget"
                | "jar"
                | "chm"
                | "msp"
                | "mst"
                | "ps1xml"
                | "psc1"
                | "ps2"
                | "ps2xml"
                | "psc2"
                | "psd1"
                | "diagcab"
                | "theme"
                | "themepack"
                | "xbap"
                | "vsto"
                | "website"
        )
    })
}

pub(crate) fn is_audited_app_launch_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            matches!(
                extension.to_ascii_lowercase().as_str(),
                "exe" | "lnk" | "appref-ms"
            )
        })
}

pub(crate) fn classify_stack_item_open_route(path: &Path) -> StackItemOpenRoute {
    if is_audited_app_launch_path(path) {
        StackItemOpenRoute::AuditedApp
    } else {
        StackItemOpenRoute::ShellOpen
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StackItemOpenRoute {
    AuditedApp,
    ShellOpen,
}

#[tauri::command]
#[specta::specta]
pub async fn run_control_panel(
    window: tauri::WebviewWindow,
    args: Option<Vec<String>>,
) -> Result<(), IpcError> {
    crate::ipc::policy::authorize(&window, "run_control_panel")?;
    (crate::ipc::blocking::run_blocking("run_control_panel", move || {
        run_control_panel_blocking(args)
    })
    .await)
        .map_err(IpcError::from)
}

pub(crate) fn run_control_panel_blocking(args: Option<Vec<String>>) -> Result<(), String> {
    let args = args.unwrap_or_default();
    if !args.iter().all(|arg| is_safe_control_panel_arg(arg)) {
        return Err("Control Panel argument is invalid".to_string());
    }

    run_control_panel_command(&args)
}

pub fn open_folder_in_vscode(path: String) -> Result<(), String> {
    let path = path.trim();
    if path.is_empty() {
        return Err("Folder path is empty".to_string());
    }
    let folder = Path::new(path);
    if !folder.is_dir() {
        return Err(format!("Folder does not exist: {path}"));
    }

    let Some(vscode_executable) = resolve_vscode_executable() else {
        return Err(
            "Visual Studio Code was not found in standard install paths or PATH".to_string(),
        );
    };

    std::process::Command::new(&vscode_executable)
        .arg(path)
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("Failed to open folder in VS Code: {error}"))
}

pub fn open_shell_path_with_picker(path: String) -> Result<(), String> {
    let path = path.trim();
    if path.is_empty() {
        return Err("Shell path is empty".to_string());
    }

    let target = classify_open_with_picker_target(path)?;
    open_with_picker(target.as_shell_value())
}

fn is_safe_control_panel_arg(arg: &str) -> bool {
    !arg.is_empty()
        && arg
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '{' | '}' | ',' | '-'))
}

const VSCODE_EXECUTABLE_CANDIDATES: &[&str] = &[
    r"%LocalAppData%\Programs\Microsoft VS Code\Code.exe",
    r"%ProgramFiles%\Microsoft VS Code\Code.exe",
    r"C:\Program Files\Microsoft VS Code\Code.exe",
    r"C:\Program Files (x86)\Microsoft VS Code\Code.exe",
];

pub(crate) fn resolve_vscode_executable() -> Option<std::path::PathBuf> {
    resolve_vscode_executable_with(resolve_executable_candidate)
}

fn resolve_vscode_executable_with<F>(resolver: F) -> Option<std::path::PathBuf>
where
    F: Fn(&str) -> Option<std::path::PathBuf>,
{
    VSCODE_EXECUTABLE_CANDIDATES
        .iter()
        .find_map(|candidate| resolver(candidate))
}

fn resolve_executable_candidate(candidate: &str) -> Option<std::path::PathBuf> {
    let expanded = expand_environment(candidate);
    let path = std::path::PathBuf::from(&expanded);
    if !path.is_absolute() {
        return None;
    }
    path.exists()
        .then(|| std::fs::canonicalize(&path).ok())
        .flatten()
}

fn expand_environment(candidate: &str) -> String {
    let mut expanded = candidate.to_string();
    for (name, value) in [
        ("ProgramFiles", std::env::var_os("ProgramFiles")),
        ("ProgramFiles(x86)", std::env::var_os("ProgramFiles(x86)")),
        ("LocalAppData", std::env::var_os("LocalAppData")),
    ] {
        if let Some(value) = value {
            expanded = expanded.replace(&format!("%{name}%"), value.to_string_lossy().as_ref());
        }
    }
    expanded
}

/// ShellExecute may load COM handlers or show a prompt: it runs on its own
/// bounded interactive STA thread.
#[cfg(target_os = "windows")]
fn open_path(path: &str) -> Result<(), String> {
    let path = path.to_owned();
    crate::ipc::workers::run_interactive_blocking("open_path", move || open_path_on_sta(&path))
}

#[cfg(target_os = "windows")]
fn open_path_on_sta(path: &str) -> Result<(), String> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let path_wide = to_wide(path);
    // SAFETY: `path_wide` is a NUL-terminated UTF-16 buffer that lives for the
    // duration of the call, all optional pointer parameters are either null or
    // valid constants, and ShellExecuteW does not retain those pointers.
    let result = unsafe {
        ShellExecuteW(
            Some(HWND::default()),
            None,
            PCWSTR(path_wide.as_ptr()),
            None,
            None,
            SW_SHOWNORMAL,
        )
    };
    let code = result.0 as isize;
    if code <= 32 {
        return Err(format!("ShellExecuteW failed for {path} with code {code}"));
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn run_control_panel_command(args: &[String]) -> Result<(), String> {
    let args = args.to_vec();
    crate::ipc::workers::run_interactive_blocking("run_control_panel_command", move || {
        run_control_panel_command_on_sta(&args)
    })
}

#[cfg(target_os = "windows")]
fn run_control_panel_command_on_sta(args: &[String]) -> Result<(), String> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let executable_wide = to_wide("control.exe");
    let parameters = args.join(" ");
    let parameters_wide = to_wide(&parameters);
    let parameter_ptr = if parameters.is_empty() {
        PCWSTR::null()
    } else {
        PCWSTR(parameters_wide.as_ptr())
    };
    // SAFETY: executable and parameter buffers are NUL-terminated UTF-16 and
    // live for the duration of the call. ShellExecuteW does not retain them.
    let result = unsafe {
        ShellExecuteW(
            Some(HWND::default()),
            None,
            PCWSTR(executable_wide.as_ptr()),
            parameter_ptr,
            None,
            SW_SHOWNORMAL,
        )
    };
    let code = result.0 as isize;
    if code <= 32 {
        return Err(format!(
            "ShellExecuteW failed for control.exe with code {code}"
        ));
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn open_with_picker(path: &str) -> Result<(), String> {
    let path = path.to_owned();
    crate::ipc::workers::run_interactive_blocking("open_with_picker", move || {
        open_with_picker_on_sta(&path)
    })
}

#[cfg(target_os = "windows")]
fn open_with_picker_on_sta(path: &str) -> Result<(), String> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let verb_wide = to_wide("openas");
    let path_wide = to_wide(path);
    // SAFETY: `verb_wide` and `path_wide` are NUL-terminated UTF-16 buffers
    // that remain alive for the duration of the call. The HWND is intentionally
    // null so Windows owns the Open With picker UI, and ShellExecuteW does not
    // retain the passed pointers after it returns.
    let result = unsafe {
        ShellExecuteW(
            Some(HWND::default()),
            PCWSTR(verb_wide.as_ptr()),
            PCWSTR(path_wide.as_ptr()),
            None,
            None,
            SW_SHOWNORMAL,
        )
    };
    let code = result.0 as isize;
    if code <= 32 {
        return Err(format!(
            "ShellExecuteW Open With failed for {path} with code {code}"
        ));
    }
    Ok(())
}

#[cfg(not(target_os = "windows"))]
fn open_path(path: &str) -> Result<(), String> {
    std::process::Command::new("explorer.exe")
        .arg(path)
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("Failed to open shell path: {error}"))
}

#[cfg(not(target_os = "windows"))]
fn run_control_panel_command(args: &[String]) -> Result<(), String> {
    let mut command = std::process::Command::new("control.exe");
    command.args(args);
    command
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("Failed to open Control Panel: {error}"))
}

#[cfg(not(target_os = "windows"))]
fn open_with_picker(_path: &str) -> Result<(), String> {
    Err("Open with is only available on Windows".to_string())
}

#[cfg(target_os = "windows")]
fn to_wide(value: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;

    value
        .as_ref()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{
        classify_app_launch_target, classify_open_with_picker_target, classify_shell_open_target,
        classify_stack_item_open_route, is_safe_control_panel_arg, resolve_vscode_executable_with,
        ShellOpenTarget, StackItemOpenRoute,
    };
    use std::path::PathBuf;

    fn unique_temp_root(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "jasonshell-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }

    #[test]
    fn control_panel_args_allow_applets_and_block_shell_metacharacters() {
        assert!(is_safe_control_panel_arg("Microsoft.Sound"));
        assert!(is_safe_control_panel_arg(
            "{26EE0668-A00A-44D7-9371-BEB064C98683}"
        ));
        assert!(!is_safe_control_panel_arg(""));
        assert!(!is_safe_control_panel_arg("&calc.exe"));
        assert!(!is_safe_control_panel_arg("Microsoft.Sound;calc.exe"));
    }

    #[test]
    fn vscode_resolver_uses_standard_candidate_order() {
        let candidate_index = std::cell::Cell::new(0);
        let expected_candidates = [
            r"%LocalAppData%\Programs\Microsoft VS Code\Code.exe",
            r"%ProgramFiles%\Microsoft VS Code\Code.exe",
        ];
        let resolved = resolve_vscode_executable_with(|candidate| {
            let index = candidate_index.get();
            assert_eq!(candidate, expected_candidates[index]);
            candidate_index.set(index + 1);
            match candidate {
                r"%ProgramFiles%\Microsoft VS Code\Code.exe" => Some(PathBuf::from(
                    r"C:\Program Files\Microsoft VS Code\Code.exe",
                )),
                _ => None,
            }
        });

        assert_eq!(candidate_index.get(), expected_candidates.len());
        assert_eq!(
            resolved,
            Some(PathBuf::from(
                r"C:\Program Files\Microsoft VS Code\Code.exe"
            ))
        );
    }

    #[test]
    fn vscode_resolver_returns_none_when_missing() {
        assert_eq!(resolve_vscode_executable_with(|_| None), None);
    }

    #[test]
    fn shell_open_boundary_allows_existing_local_files_and_folders() {
        let root =
            std::env::temp_dir().join(format!("jasonshell-shell-open-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let file = root.join("notes.txt");
        std::fs::write(&file, b"hello").unwrap();

        assert!(matches!(
            classify_shell_open_target(&root.to_string_lossy()).unwrap(),
            ShellOpenTarget::LocalPath(_)
        ));
        assert!(matches!(
            classify_shell_open_target(&file.to_string_lossy()).unwrap(),
            ShellOpenTarget::LocalPath(_)
        ));

        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn shell_open_boundary_rejects_execution_and_protocol_inputs() {
        let root = std::env::temp_dir().join(format!(
            "jasonshell-shell-open-reject-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&root).unwrap();
        for name in [
            "cmd.exe",
            "script.ps1",
            "batch.bat",
            "batch.cmd",
            "shortcut.lnk",
            "website.url",
        ] {
            let path = root.join(name);
            std::fs::write(&path, b"echo bad").unwrap();
            assert!(classify_shell_open_target(&path.to_string_lossy())
                .unwrap_err()
                .contains("not allowed"));
        }
        for path in [
            "http://example.com",
            "file:///C:/Temp/a.txt",
            "unknown-protocol:value",
        ] {
            assert!(classify_shell_open_target(path)
                .unwrap_err()
                .contains("protocol is not allowed"));
        }
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn shell_open_boundary_allows_ms_settings_only_as_vetted_protocol() {
        assert!(matches!(
            classify_shell_open_target("ms-settings:display").unwrap(),
            ShellOpenTarget::WindowsSettings(_)
        ));
        assert!(classify_shell_open_target("ms-settings:display&calc.exe").is_err());
        assert!(classify_shell_open_target("Ms-Settings:display&calc.exe").is_err());
    }

    #[test]
    fn open_with_picker_rejects_protocol_targets() {
        for path in [
            "http://example.com/file.txt",
            "https://example.com/file.txt",
            "file:///C:/Temp/file.txt",
            "ms-settings:display",
            "unknown-protocol:value",
        ] {
            assert!(
                classify_open_with_picker_target(path)
                    .unwrap_err()
                    .contains("protocol is not allowed"),
                "{path} should be rejected as protocol"
            );
        }
    }

    #[test]
    fn open_with_picker_rejects_missing_targets() {
        let missing = unique_temp_root("open-with-picker-missing").join("missing.txt");

        assert!(classify_open_with_picker_target(&missing.to_string_lossy())
            .unwrap_err()
            .contains("does not exist"));
    }

    #[test]
    fn open_with_picker_rejects_directories() {
        let root = unique_temp_root("open-with-picker-dir");
        std::fs::create_dir_all(&root).unwrap();

        assert_eq!(
            classify_open_with_picker_target(&root.to_string_lossy()).unwrap_err(),
            "Open with is only available for files"
        );

        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn open_with_picker_rejects_executable_or_script_targets() {
        let root = unique_temp_root("open-with-picker-executable");
        std::fs::create_dir_all(&root).unwrap();

        for name in [
            "tool.exe",
            "batch.cmd",
            "script.ps1",
            "shortcut.lnk",
            "website.url",
        ] {
            let path = root.join(name);
            std::fs::write(&path, b"blocked").unwrap();
            assert!(
                classify_open_with_picker_target(&path.to_string_lossy())
                    .unwrap_err()
                    .contains("executable or script launch is not allowed"),
                "{name} should be rejected"
            );
        }

        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn open_with_picker_accepts_existing_document_file() {
        let root = unique_temp_root("open-with-picker-document");
        std::fs::create_dir_all(&root).unwrap();
        let text = root.join("notes.txt");
        std::fs::write(&text, b"hello").unwrap();

        assert!(matches!(
            classify_open_with_picker_target(&text.to_string_lossy()).unwrap(),
            ShellOpenTarget::LocalPath(_)
        ));

        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn audited_app_launch_boundary_accepts_executables_for_stack_browser_activation() {
        let root = std::env::temp_dir().join(format!(
            "jasonshell-app-launch-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let app = root.join("tool.exe");
        std::fs::write(&app, b"app").unwrap();

        assert_eq!(
            classify_stack_item_open_route(&app),
            StackItemOpenRoute::AuditedApp
        );

        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn audited_app_launch_boundary_allows_apps_without_weakening_generic_shell_open() {
        let root = std::env::temp_dir().join(format!(
            "jasonshell-app-launch-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let app = root.join("code.exe");
        let shortcut = root.join("spotify.lnk");
        let text = root.join("notes.txt");
        std::fs::write(&app, b"app").unwrap();
        std::fs::write(&shortcut, b"shortcut").unwrap();
        std::fs::write(&text, b"text").unwrap();

        assert_eq!(
            classify_stack_item_open_route(&app),
            StackItemOpenRoute::AuditedApp
        );
        assert_eq!(
            classify_stack_item_open_route(&shortcut),
            StackItemOpenRoute::AuditedApp
        );
        assert_eq!(
            classify_stack_item_open_route(&root),
            StackItemOpenRoute::ShellOpen
        );
        assert_eq!(
            classify_stack_item_open_route(&text),
            StackItemOpenRoute::ShellOpen
        );
        assert!(classify_app_launch_target(&text.to_string_lossy()).is_err());
        assert!(classify_app_launch_target("http://example.com/app.exe").is_err());

        std::fs::remove_dir_all(root).ok();
    }
}

#[cfg(test)]
#[path = "shell_paths_sec_real_tests.rs"]
mod sec_real_tests;

#[cfg(test)]
#[path = "shell_paths_sec_tests.rs"]
mod sec_tests;
