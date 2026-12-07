use serde::Serialize;

#[derive(Clone, Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct PinnedTaskbarLauncher {
    pub id: String,
    pub name: String,
    pub shortcut_path: String,
    pub target_path: Option<String>,
    pub icon_url: String,
}

/// The `taskbar-launchers` feed source: the pinned shortcut list, read on the topic's dispatcher thread
/// (disk and a COM shortcut resolve on the STA worker).
pub(crate) fn pinned_taskbar_launchers_snapshot() -> Result<Vec<PinnedTaskbarLauncher>, String> {
    imp::list_pinned_taskbar_apps()
}

pub fn launch_pinned_taskbar_app_internal(shortcut_path: String) -> Result<(), String> {
    imp::launch_pinned_taskbar_app(shortcut_path)
}

pub fn run_pinned_taskbar_app_as_admin(shortcut_path: String) -> Result<(), String> {
    imp::run_pinned_taskbar_app_as_admin(shortcut_path)
}

/// Runs an app search result elevated through the same `runas` path pinned launchers use. The path must
/// pass the plain app-launch checks (exists, `.exe`, `.lnk` or `.appref-ms`, no protocol); Windows still
/// asks the user at the UAC prompt.
pub(crate) fn run_app_as_admin(path: String) -> Result<(), String> {
    let path = path.trim();
    validate_admin_launch_target(path)?;
    imp::run_audited_app_as_admin(path.to_string())
}

/// Every check before an elevated launch. `shell:AppsFolder\...` (Store/MSIX) targets are refused:
/// elevating an AUMID launch is unsupported.
pub(crate) fn validate_admin_launch_target(path: &str) -> Result<(), String> {
    let path = path.trim();
    if crate::search::providers::apps_folder::is_apps_folder_path(path) {
        return Err("Store apps cannot be run as administrator".to_string());
    }
    crate::shell_paths::classify_app_launch_target(path)?;
    if !crate::shell_paths::is_audited_app_launch_path(std::path::Path::new(path)) {
        return Err("Application path extension is not allowed".to_string());
    }
    Ok(())
}

pub fn handle_launch_pinned_taskbar_helper_args() -> Result<bool, String> {
    imp::handle_launch_pinned_taskbar_helper_args()
}

pub fn pin_task_window_to_taskbar(hwnd: String) -> Result<(), String> {
    imp::pin_task_window_to_taskbar(hwnd)
}

pub(crate) fn canonicalize_pinned_taskbar_shortcut_path(
    shortcut_path: &str,
) -> Result<std::path::PathBuf, String> {
    imp::canonicalize_pinned_taskbar_shortcut_path(shortcut_path)
}

#[cfg(target_os = "windows")]
mod imp {
    use super::PinnedTaskbarLauncher;
    use std::ffi::OsStr;
    use std::fs;
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Path, PathBuf};
    use windows::core::{Interface, PCWSTR};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Gdi::{DeleteObject, HBITMAP};
    use windows::Win32::Storage::FileSystem::WIN32_FIND_DATAW;
    use windows::Win32::System::Com::{
        CoCreateInstance, IPersistFile, CLSCTX_INPROC_SERVER, STGM_READ,
    };
    use windows::Win32::UI::Shell::{
        ExtractIconExW, IShellItem, IShellItemImageFactory, IShellLinkW,
        SHCreateItemFromParsingName, ShellExecuteW,
    };
    use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, HICON, SW_SHOWNORMAL};

    const SE_ERR_FNF_NOASSOC: isize = 31;
    const SE_ERR_ACCESSDENIED: isize = 5;

    pub fn list_pinned_taskbar_apps() -> Result<Vec<PinnedTaskbarLauncher>, String> {
        run_in_sta(|| {
            let taskbar_dir = pinned_taskbar_dir()?;
            let mut entries = fs::read_dir(&taskbar_dir)
                .map_err(|error| format!("Failed to read pinned taskbar shortcuts: {error}"))?
                .filter_map(Result::ok)
                .map(|entry| entry.path())
                .filter(|path| has_lnk_extension(path))
                .collect::<Vec<_>>();

            entries.sort_by_cached_key(|path| {
                path.file_name()
                    .map(|name| name.to_string_lossy().to_lowercase())
                    .unwrap_or_default()
            });

            let mut launchers = Vec::new();

            for shortcut_path in entries {
                let icon_url = launcher_icon_url(&shortcut_path);

                launchers.push(PinnedTaskbarLauncher {
                    id: shortcut_path.to_string_lossy().into_owned(),
                    name: launcher_name(&shortcut_path),
                    shortcut_path: shortcut_path.to_string_lossy().into_owned(),
                    target_path: resolved_shortcut_target_path(&shortcut_path),
                    icon_url,
                });
            }

            Ok(launchers)
        })
    }

    pub fn launch_pinned_taskbar_app(shortcut_path: String) -> Result<(), String> {
        let shortcut_path = validate_shortcut_path(&shortcut_path)?;
        match shell_execute_shortcut(
            shortcut_path.clone(),
            None,
            &[SE_ERR_ACCESSDENIED],
            "launch pinned shortcut",
        ) {
            Ok(SE_ERR_ACCESSDENIED) => launch_pinned_taskbar_app_as_admin(shortcut_path),
            Ok(_) => Ok(()),
            Err(error) => Err(error),
        }
    }

    pub fn run_pinned_taskbar_app_as_admin(shortcut_path: String) -> Result<(), String> {
        let shortcut_path = validate_shortcut_path(&shortcut_path)?;
        launch_pinned_taskbar_app_as_admin(shortcut_path)
    }

    /// The caller has already validated the path as an audited app launch target.
    pub fn run_audited_app_as_admin(app_path: String) -> Result<(), String> {
        launch_pinned_taskbar_app_as_admin(PathBuf::from(app_path))
    }

    fn launch_pinned_taskbar_app_as_admin(shortcut_path: PathBuf) -> Result<(), String> {
        match shell_execute_shortcut(
            shortcut_path.clone(),
            Some("runas"),
            &[3, SE_ERR_ACCESSDENIED, SE_ERR_FNF_NOASSOC],
            "launch pinned shortcut as administrator",
        ) {
            Ok(code) if code == 3 || code == SE_ERR_ACCESSDENIED || code == SE_ERR_FNF_NOASSOC => {
                if let Some(target_path) = resolved_shortcut_target_path(&shortcut_path) {
                    launch_windowsapps_target_as_admin_or_explorer_fallback(
                        &shortcut_path,
                        PathBuf::from(target_path),
                    )
                } else {
                    Err(format!(
                        "ShellExecuteW failed to launch pinned shortcut as administrator {} with code {SE_ERR_ACCESSDENIED}",
                        shortcut_path.display()
                    ))
                }
            }
            Ok(_) => Ok(()),
            Err(error) => Err(error),
        }
    }

    fn launch_windowsapps_target_as_admin_or_explorer_fallback(
        shortcut_path: &Path,
        target_path: PathBuf,
    ) -> Result<(), String> {
        match shell_execute_target(
            target_path.clone(),
            Some("runas"),
            "launch pinned shortcut as administrator",
        ) {
            Ok(_) => Ok(()),
            Err(error)
                if is_windowsapps_path(&target_path)
                    && shell_execute_error_code(&error).is_some_and(|code| {
                        code == 3 || code == SE_ERR_ACCESSDENIED || code == SE_ERR_FNF_NOASSOC
                    }) =>
            {
                // WindowsApps/AppX targets cannot be elevated directly.
                // Delegate validated pinned .lnk back through Explorer so the app opens unelevated
                // via the shell broker path instead of failing with a quick-launch error.
                let explorer_path = windows_explorer_path()?;
                std::process::Command::new(&explorer_path)
                    .arg(shortcut_path)
                    .spawn()
                    .map_err(|spawn_error| {
                        format!(
                            "Failed to launch pinned shortcut through {}: {spawn_error}",
                            explorer_path.display()
                        )
                    })?;
                Ok(())
            }
            Err(error) => Err(error),
        }
    }

    pub fn pin_task_window_to_taskbar(hwnd: String) -> Result<(), String> {
        let target_path = crate::task_windows::task_window_process_path(&hwnd)?;
        if taskbar_target_already_pinned(&target_path)? {
            return Ok(());
        }
        create_taskbar_shortcut(&target_path)
    }

    fn taskbar_target_already_pinned(target_path: &Path) -> Result<bool, String> {
        // One hop for the whole scan; the per-shortcut calls below then run inline.
        let target_path = target_path.to_path_buf();
        run_in_sta(move || taskbar_target_already_pinned_on_sta(&target_path))
    }

    fn taskbar_target_already_pinned_on_sta(target_path: &Path) -> Result<bool, String> {
        let target_identity = normalized_path_identity(target_path);
        for entry in fs::read_dir(pinned_taskbar_dir()?)
            .map_err(|error| format!("Failed to read pinned taskbar shortcuts: {error}"))?
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| has_lnk_extension(path))
        {
            let Some(pinned_target) = resolved_shortcut_target_path(&entry) else {
                continue;
            };
            if normalized_path_identity(Path::new(&pinned_target)) == target_identity {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn create_taskbar_shortcut(target_path: &Path) -> Result<(), String> {
        let taskbar_dir = pinned_taskbar_dir()?;
        fs::create_dir_all(&taskbar_dir)
            .map_err(|error| format!("Failed to create pinned taskbar directory: {error}"))?;
        let shortcut_path = next_available_shortcut_path(&taskbar_dir, target_path);
        run_in_sta({
            let target_path = target_path.to_path_buf();
            let shortcut_path = shortcut_path.clone();
            move || {
                let shell_link: IShellLinkW = unsafe {
                    CoCreateInstance(
                        &windows::Win32::UI::Shell::ShellLink,
                        None,
                        CLSCTX_INPROC_SERVER,
                    )
                }
                .map_err(|error| format!("Failed to create ShellLink COM object: {error}"))?;
                let target_wide = to_wide(&target_path);
                unsafe {
                    shell_link
                        .SetPath(PCWSTR(target_wide.as_ptr()))
                        .map_err(|error| {
                            format!(
                                "Failed to set taskbar shortcut target {}: {error}",
                                target_path.display()
                            )
                        })?;
                }
                let persist_file: IPersistFile = shell_link
                    .cast()
                    .map_err(|error| format!("Failed to bind ShellLink persistence: {error}"))?;
                let shortcut_wide = to_wide(&shortcut_path);
                unsafe {
                    persist_file
                        .Save(PCWSTR(shortcut_wide.as_ptr()), true)
                        .map_err(|error| {
                            format!(
                                "Failed to save taskbar shortcut {}: {error}",
                                shortcut_path.display()
                            )
                        })?;
                }
                Ok(())
            }
        })
    }

    fn next_available_shortcut_path(taskbar_dir: &Path, target_path: &Path) -> PathBuf {
        let base_name = target_path
            .file_stem()
            .and_then(OsStr::to_str)
            .map(sanitize_shortcut_name)
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "Pinned App".to_string());
        let first = taskbar_dir.join(format!("{base_name}.lnk"));
        if !first.exists() {
            return first;
        }
        for index in 2..=99 {
            let candidate = taskbar_dir.join(format!("{base_name} ({index}).lnk"));
            if !candidate.exists() {
                return candidate;
            }
        }
        taskbar_dir.join(format!("{base_name} ({}).lnk", std::process::id()))
    }

    fn sanitize_shortcut_name(name: &str) -> String {
        name.chars()
            .map(|ch| match ch {
                '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
                _ => ch,
            })
            .collect::<String>()
            .trim()
            .to_string()
    }

    fn normalized_path_identity(path: &Path) -> String {
        fs::canonicalize(path)
            .unwrap_or_else(|_| path.to_path_buf())
            .to_string_lossy()
            .replace('/', "\\")
            .to_ascii_lowercase()
    }

    fn shell_execute_shortcut(
        shortcut_path: PathBuf,
        verb: Option<&str>,
        preserved_codes: &[isize],
        context: &str,
    ) -> Result<isize, String> {
        let preserved_codes = preserved_codes.to_vec();
        // UAC / SmartScreen can wait on the user: never on the shared STA worker.
        let elevated = verb == Some("runas");
        run_interactive(elevated, {
            let shortcut_path = shortcut_path.clone();
            let verb = verb.map(str::to_string);
            let context = context.to_string();
            let preserved_codes = preserved_codes.clone();
            move || {
                let shortcut_wide = to_wide(&shortcut_path);
                let verb_wide = verb.as_deref().map(|value| to_wide(OsStr::new(value)));
                let result = unsafe {
                    ShellExecuteW(
                        Some(HWND::default()),
                        verb_wide
                            .as_ref()
                            .map(|value| PCWSTR(value.as_ptr()))
                            .unwrap_or(PCWSTR::null()),
                        PCWSTR(shortcut_wide.as_ptr()),
                        None,
                        None,
                        SW_SHOWNORMAL,
                    )
                };
                let code = result.0 as isize;

                // Launch callers need access denied intact to apply their own safe fallback.
                if code <= 32 && !preserved_codes.contains(&code) {
                    return Err(format!(
                        "ShellExecuteW failed to {context} {} with code {code}",
                        shortcut_path.display()
                    ));
                }

                Ok(code)
            }
        })
    }

    fn shell_execute_target(
        target_path: PathBuf,
        verb: Option<&str>,
        context: &str,
    ) -> Result<isize, String> {
        let elevated = verb == Some("runas");
        run_interactive(elevated, {
            let target_path = target_path.clone();
            let verb = verb.map(str::to_string);
            let context = context.to_string();
            move || {
                let target_wide = to_wide(&target_path);
                let verb_wide = verb.as_deref().map(|value| to_wide(OsStr::new(value)));
                let result = unsafe {
                    ShellExecuteW(
                        Some(HWND::default()),
                        verb_wide
                            .as_ref()
                            .map(|value| PCWSTR(value.as_ptr()))
                            .unwrap_or(PCWSTR::null()),
                        PCWSTR(target_wide.as_ptr()),
                        None,
                        None,
                        SW_SHOWNORMAL,
                    )
                };
                let code = result.0 as isize;
                if code <= 32 {
                    return Err(format!(
                        "ShellExecuteW failed to {context} {} with code {code}",
                        target_path.display()
                    ));
                }
                Ok(code)
            }
        })
    }

    pub fn handle_launch_pinned_taskbar_helper_args() -> Result<bool, String> {
        Ok(false)
    }

    fn windows_explorer_path() -> Result<PathBuf, String> {
        let windir =
            std::env::var_os("WINDIR").ok_or_else(|| "WINDIR is unavailable".to_string())?;
        Ok(PathBuf::from(windir).join("explorer.exe"))
    }

    /// Short, non-interactive COM work (links, icons) on the persistent STA worker.
    fn run_in_sta<T, F>(operation: F) -> Result<T, String>
    where
        T: Send + 'static,
        F: FnOnce() -> Result<T, String> + Send + 'static,
    {
        crate::ipc::workers::sta().run(operation)
    }

    /// `ShellExecute` that may block on a prompt: its own bounded STA thread.
    fn run_interactive<T, F>(elevated: bool, operation: F) -> Result<T, String>
    where
        T: Send + 'static,
        F: FnOnce() -> Result<T, String> + Send + 'static,
    {
        if elevated {
            crate::ipc::workers::run_elevated_blocking("launcher_shell_execute", operation)
        } else {
            crate::ipc::workers::run_interactive_blocking("launcher_shell_execute", operation)
        }
    }

    fn pinned_taskbar_dir() -> Result<PathBuf, String> {
        let Some(appdata) = std::env::var_os("APPDATA") else {
            return Err("APPDATA is unavailable".to_string());
        };

        Ok(PathBuf::from(appdata).join(
            Path::new("Microsoft")
                .join("Internet Explorer")
                .join("Quick Launch")
                .join("User Pinned")
                .join("TaskBar"),
        ))
    }

    pub(crate) fn canonicalize_pinned_taskbar_shortcut_path(
        shortcut_path: &str,
    ) -> Result<PathBuf, String> {
        let requested_path = PathBuf::from(shortcut_path);

        if !has_lnk_extension(&requested_path) {
            return Err("Only pinned .lnk shortcuts may be launched".to_string());
        }

        let canonical_dir = fs::canonicalize(pinned_taskbar_dir()?)
            .map_err(|error| format!("Failed to resolve pinned taskbar directory: {error}"))?;
        let canonical_shortcut = fs::canonicalize(&requested_path)
            .map_err(|error| format!("Failed to resolve pinned shortcut path: {error}"))?;
        let Some(parent) = canonical_shortcut.parent() else {
            return Err("Pinned shortcut parent directory is unavailable".to_string());
        };

        if parent != canonical_dir {
            return Err("Pinned shortcut path is outside the taskbar pin directory".to_string());
        }

        Ok(canonical_shortcut)
    }

    fn validate_shortcut_path(shortcut_path: &str) -> Result<PathBuf, String> {
        canonicalize_pinned_taskbar_shortcut_path(shortcut_path)
    }

    fn is_windowsapps_path(path: &Path) -> bool {
        path.components().any(|component| {
            component
                .as_os_str()
                .to_string_lossy()
                .eq_ignore_ascii_case("WindowsApps")
        })
    }

    fn shell_execute_error_code(error: &str) -> Option<isize> {
        error.rsplit(" with code ").next()?.parse().ok()
    }

    fn launcher_name(shortcut_path: &Path) -> String {
        shortcut_path
            .file_stem()
            .and_then(OsStr::to_str)
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .unwrap_or("Pinned App")
            .to_string()
    }

    fn has_lnk_extension(path: &Path) -> bool {
        path.extension()
            .and_then(OsStr::to_str)
            .map(|extension| extension.eq_ignore_ascii_case("lnk"))
            .unwrap_or(false)
    }

    fn load_shell_link(shortcut_path: &Path) -> Result<IShellLinkW, String> {
        let shell_link: IShellLinkW = unsafe {
            CoCreateInstance(
                &windows::Win32::UI::Shell::ShellLink,
                None,
                CLSCTX_INPROC_SERVER,
            )
        }
        .map_err(|error| format!("Failed to create ShellLink COM object: {error}"))?;
        let persist_file: IPersistFile = shell_link
            .cast()
            .map_err(|error| format!("Failed to bind ShellLink persistence: {error}"))?;
        let shortcut_wide = to_wide(shortcut_path);

        unsafe {
            persist_file
                .Load(PCWSTR(shortcut_wide.as_ptr()), STGM_READ)
                .map_err(|error| {
                    format!(
                        "Failed to load shortcut {}: {error}",
                        shortcut_path.display()
                    )
                })?;
        }

        Ok(shell_link)
    }

    /// Launcher icon URL: the shortcut's icon stored in the shared icon store, or the stored
    /// fallback glyph when extraction fails. Identical icons share one stored PNG.
    fn launcher_icon_url(shortcut_path: &Path) -> String {
        let store = crate::icon_store::global();
        let icon = extract_icon_png(shortcut_path)
            .ok()
            .and_then(|png| store.intern_png(png))
            .or_else(|| store.intern_png(fallback_launcher_icon_png()));
        crate::icon_store::url_or_empty(icon.as_ref())
    }

    fn extract_icon_png(shortcut_path: &Path) -> Result<Vec<u8>, String> {
        let shell_link = load_shell_link(shortcut_path)?;

        if let Some((icon_path, icon_index)) = explicit_icon_location(&shell_link)? {
            if let Ok(icon_png) = extract_icon_at_location(&icon_path, icon_index) {
                return Ok(icon_png);
            }
        }

        if let Some(icon_png) =
            continue_after_apps_folder_stage(apps_folder_shell_item_icon_png(&shell_link))
        {
            return Ok(icon_png);
        }

        let target_path = resolved_shortcut_target(&shell_link)?;
        if let Some(target_path) = target_path {
            if should_extract_target_icon(arguments(&shell_link), target_path.as_path()) {
                if let Ok(icon_png) = extract_file_icon_png(&target_path) {
                    return Ok(icon_png);
                }
            }
        }

        Err(format!(
            "Failed to resolve launcher icon for {}",
            shortcut_path.display()
        ))
    }

    /// Self-apartmented: callable from any thread, including an uninitialised
    /// blocking-pool thread. Inside the STA worker it runs inline.
    fn resolved_shortcut_target_path(shortcut_path: &Path) -> Option<String> {
        let shortcut_path = shortcut_path.to_path_buf();
        run_in_sta(move || {
            Ok(load_shell_link(&shortcut_path)
                .ok()
                .and_then(|shell_link| resolved_shortcut_target(&shell_link).ok().flatten())
                .map(|target| target.to_string_lossy().into_owned()))
        })
        .ok()
        .flatten()
    }

    fn should_extract_target_icon(
        arguments_result: Result<String, String>,
        target_path: &Path,
    ) -> bool {
        match arguments_result {
            Ok(arguments) => !is_apps_folder_proxy(&arguments, target_path),
            Err(_) => true,
        }
    }

    fn continue_after_apps_folder_stage<T>(stage: Result<Option<T>, String>) -> Option<T> {
        stage.ok().flatten()
    }

    fn is_apps_folder_proxy(arguments: &str, target_path: &Path) -> bool {
        let Some(exact) = arguments.strip_prefix("shell:AppsFolder\\") else {
            return false;
        };
        if !crate::icon_store::hicon::is_safe_aumid(exact) || exact.contains([' ', '\t', ';', '&'])
        {
            return false;
        }
        matches!(target_path.file_name().and_then(|name| name.to_str()), Some(name) if name.eq_ignore_ascii_case("explorer.exe"))
    }

    fn apps_folder_shell_item_icon_png(
        shell_link: &IShellLinkW,
    ) -> Result<Option<Vec<u8>>, String> {
        let arguments = arguments(shell_link)?;
        let Some(apps_folder_path) = safe_apps_folder_parsing_name(&arguments) else {
            return Ok(None);
        };

        let shell_item: IShellItem =
            unsafe { SHCreateItemFromParsingName(PCWSTR(apps_folder_path.as_ptr()), None) }
                .map_err(|error| {
                    format!("Failed to create shell item from shortcut arguments: {error}")
                })?;
        let factory: IShellItemImageFactory = shell_item
            .cast()
            .map_err(|error| format!("Failed to bind shell item image factory: {error}"))?;
        let size = windows::Win32::Foundation::SIZE { cx: 256, cy: 256 };
        let bitmap = unsafe { factory.GetImage(size, windows::Win32::UI::Shell::SIIGBF(0)) }
            .map_err(|error| format!("Failed to get shortcut shell item image: {error}"))?;
        if bitmap.0.is_null() {
            return Ok(None);
        }
        let png_result = crate::icon_store::hicon::hbitmap_to_png(bitmap);
        unsafe {
            delete_bitmap(bitmap);
        }
        Ok(Some(png_result?))
    }

    fn arguments(shell_link: &IShellLinkW) -> Result<String, String> {
        let mut arguments = vec![0_u16; 32768];
        unsafe { shell_link.GetArguments(&mut arguments) }
            .map_err(|error| format!("Failed to read shortcut arguments: {error}"))?;
        Ok(trim_wide_buffer(&arguments))
    }

    fn safe_apps_folder_parsing_name(arguments: &str) -> Option<Vec<u16>> {
        let prefix = "shell:AppsFolder\\";
        let exact = arguments.strip_prefix(prefix)?;
        if !crate::icon_store::hicon::is_safe_aumid(exact) || exact.contains([' ', '\t', ';', '&'])
        {
            return None;
        }
        Some(to_wide(arguments))
    }

    fn explicit_icon_location(shell_link: &IShellLinkW) -> Result<Option<(PathBuf, i32)>, String> {
        let mut icon_path = vec![0_u16; 260];
        let mut icon_index = 0;
        unsafe {
            shell_link
                .GetIconLocation(&mut icon_path, &mut icon_index)
                .map_err(|error| format!("Failed to read shortcut icon location: {error}"))?;
        }

        let path = trim_wide_buffer(&icon_path);
        if path.is_empty() {
            return Ok(None);
        }

        Ok(Some((PathBuf::from(path), icon_index)))
    }

    fn resolved_shortcut_target(shell_link: &IShellLinkW) -> Result<Option<PathBuf>, String> {
        let mut target_path = vec![0_u16; 260];
        let mut find_data = WIN32_FIND_DATAW::default();
        unsafe {
            shell_link
                .GetPath(&mut target_path, &mut find_data, 0)
                .map_err(|error| format!("Failed to read shortcut target path: {error}"))?;
        }

        let path = trim_wide_buffer(&target_path);
        if path.is_empty() {
            return Ok(None);
        }

        Ok(Some(PathBuf::from(path)))
    }

    fn extract_file_icon_png(path: &Path) -> Result<Vec<u8>, String> {
        crate::icon_store::hicon::file_icon_png(path)
    }

    /// 1x1 PNG used when a shortcut's icon cannot be resolved.
    fn fallback_launcher_icon_png() -> Vec<u8> {
        crate::icon_store::TRANSPARENT_PIXEL_PNG.to_vec()
    }

    fn extract_icon_at_location(path: &Path, icon_index: i32) -> Result<Vec<u8>, String> {
        let path_wide = to_wide(path);
        let mut small_icon = HICON::default();
        let count = unsafe {
            ExtractIconExW(
                PCWSTR(path_wide.as_ptr()),
                icon_index,
                None,
                Some(&mut small_icon),
                1,
            )
        };

        if count == 0 || small_icon.0.is_null() {
            return Err(format!(
                "Failed to extract icon index {icon_index} from {}",
                path.display()
            ));
        }

        let png_result = crate::icon_store::hicon::hicon_to_png(small_icon);

        unsafe {
            let _ = DestroyIcon(small_icon);
        }

        png_result
    }

    unsafe fn delete_bitmap(bitmap: HBITMAP) {
        if !bitmap.0.is_null() {
            let _ = DeleteObject(bitmap.into());
        }
    }

    fn trim_wide_buffer(buffer: &[u16]) -> String {
        let end = buffer
            .iter()
            .position(|value| *value == 0)
            .unwrap_or(buffer.len());
        String::from_utf16_lossy(&buffer[..end]).trim().to_string()
    }

    fn to_wide(value: impl AsRef<OsStr>) -> Vec<u16> {
        value
            .as_ref()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    #[cfg(test)]
    mod tests {
        use super::{
            continue_after_apps_folder_stage, fallback_launcher_icon_png, has_lnk_extension,
            is_apps_folder_proxy, launcher_name, safe_apps_folder_parsing_name,
            sanitize_shortcut_name, should_extract_target_icon, trim_wide_buffer,
        };
        use std::path::Path;

        #[test]
        fn resolved_shortcut_target_path_works_from_a_raw_uninitialised_thread() {
            use super::{run_in_sta, to_wide, CoCreateInstance, IPersistFile, IShellLinkW};
            use windows::core::{Interface, PCWSTR};
            use windows::Win32::System::Com::CLSCTX_INPROC_SERVER;

            let target = std::env::current_exe().expect("current exe");
            let dir = std::env::temp_dir().join(format!(
                "jasonshell-lnk-test-{}-{:?}",
                std::process::id(),
                std::thread::current().id()
            ));
            std::fs::create_dir_all(&dir).expect("temp dir");
            let shortcut = dir.join("fixture.lnk");
            run_in_sta({
                let target = target.clone();
                let shortcut = shortcut.clone();
                move || {
                    let link: IShellLinkW = unsafe {
                        CoCreateInstance(
                            &windows::Win32::UI::Shell::ShellLink,
                            None,
                            CLSCTX_INPROC_SERVER,
                        )
                    }
                    .map_err(|error| error.to_string())?;
                    let target_wide = to_wide(&target);
                    unsafe { link.SetPath(PCWSTR(target_wide.as_ptr())) }
                        .map_err(|error| error.to_string())?;
                    let persist: IPersistFile = link.cast().map_err(|error| error.to_string())?;
                    let shortcut_wide = to_wide(&shortcut);
                    unsafe { persist.Save(PCWSTR(shortcut_wide.as_ptr()), true) }
                        .map_err(|error| error.to_string())
                }
            })
            .expect("fixture shortcut");

            // A brand-new OS thread has no COM apartment at all.
            let resolved = {
                let shortcut = shortcut.clone();
                std::thread::spawn(move || {
                    (
                        super::resolved_shortcut_target_path(&shortcut),
                        super::resolved_shortcut_target_path(&shortcut.with_file_name("none.lnk")),
                    )
                })
                .join()
                .expect("raw thread")
            };
            let _ = std::fs::remove_dir_all(&dir);
            let resolved_target = resolved.0.expect("target resolved without caller COM");
            assert_eq!(
                std::path::PathBuf::from(resolved_target)
                    .to_string_lossy()
                    .to_lowercase(),
                target.to_string_lossy().to_lowercase()
            );
            assert!(resolved.1.is_none(), "missing shortcut resolves to None");
        }

        #[test]
        fn detects_only_lnk_shortcuts() {
            assert!(has_lnk_extension(Path::new("Visual Studio Code.lnk")));
            assert!(has_lnk_extension(Path::new("VISUAL STUDIO CODE.LNK")));
            assert!(!has_lnk_extension(Path::new("Visual Studio Code.url")));
        }

        #[test]
        fn uses_file_stem_for_launcher_name() {
            assert_eq!(
                launcher_name(Path::new("C:\\Pins\\Visual Studio Code.lnk")),
                "Visual Studio Code"
            );
        }

        #[test]
        fn trims_wide_icon_buffers() {
            let buffer = [
                b'C' as u16,
                b':' as u16,
                b'\\' as u16,
                b'I' as u16,
                b'c' as u16,
                b'o' as u16,
                b'n' as u16,
                0,
                b'X' as u16,
            ];

            assert_eq!(trim_wide_buffer(&buffer), "C:\\Icon");
        }

        #[test]
        fn fallback_launcher_icon_is_a_decodable_png_served_from_the_icon_store() {
            let png = fallback_launcher_icon_png();
            let decoder = png::Decoder::new(std::io::Cursor::new(png.clone()));
            let mut reader = decoder.read_info().expect("fallback must be a valid PNG");
            let mut out = vec![0; reader.output_buffer_size()];
            reader.next_frame(&mut out).expect("fallback frame");
            let store = crate::icon_store::IconStore::new(1024 * 1024);
            let icon = store.intern_png(png).expect("fallback interns");
            assert!(icon.url().starts_with(crate::icon_store::ICON_ORIGIN));
        }

        #[test]
        fn launcher_icons_for_a_real_executable_shortcut_dedupe_in_the_store() {
            let _shell = crate::icon_store::real_shell_icon_test_guard();
            // The same HICON bytes always intern to the same URL (no per-launcher copies).
            let png =
                crate::icon_store::hicon::file_icon_png(Path::new(r"C:\Windows\explorer.exe"))
                    .expect("explorer icon");
            let store = crate::icon_store::IconStore::new(1024 * 1024);
            let a = store.intern_png(png.clone()).expect("a");
            let b = store.intern_png(png).expect("b");
            assert_eq!(a.url(), b.url());
        }

        #[test]
        fn sanitizes_shortcut_names() {
            assert_eq!(sanitize_shortcut_name("Bad:Name*"), "Bad_Name_");
        }

        #[test]
        fn shell_item_icon_stage_replaces_relaunch_property_path() {
            let icon_body = std::fs::read_to_string(file!()).unwrap();
            assert!(icon_body.contains("apps_folder_shell_item_icon_png"));
            assert!(icon_body.contains("GetArguments"));
            assert!(icon_body.contains("SHCreateItemFromParsingName"));
        }

        #[test]
        fn apps_folder_arguments_stay_stricter_than_the_shared_aumid_rule() {
            // The shared rule allows spaces (unpackaged AUMIDs); a shortcut argument line must not, nor `;` or `&`.
            for tail in ["a b", "a\tb", "a;b", "a&b", "a|b", "a\"b", ""] {
                assert!(
                    safe_apps_folder_parsing_name(&format!("shell:AppsFolder\\{tail}")).is_none(),
                    "{tail:?}"
                );
            }
        }

        #[test]
        fn apps_folder_arguments_require_exact_safe_parsing_name() {
            assert!(safe_apps_folder_parsing_name(
                "shell:AppsFolder\\SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"
            )
            .is_some());
            assert!(safe_apps_folder_parsing_name(
                "shell:AppsFolder\\SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify /prefetch:1"
            )
            .is_none());
            assert!(safe_apps_folder_parsing_name(
                "\"shell:AppsFolder\\SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify\""
            )
            .is_none());
        }

        #[test]
        fn apps_folder_proxy_avoids_explorer_target_icon() {
            assert!(is_apps_folder_proxy(
                "shell:AppsFolder\\SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify",
                Path::new("C:\\Windows\\explorer.exe")
            ));
            assert!(!is_apps_folder_proxy(
                "shell:AppsFolder\\SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify /prefetch:1",
                Path::new("C:\\Windows\\explorer.exe")
            ));
            assert!(!is_apps_folder_proxy(
                "shell:AppsFolder\\SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify",
                Path::new("C:\\Windows\\System32\\notepad.exe")
            ));
        }

        #[test]
        fn target_icon_stage_only_blocks_exact_apps_folder_explorer_proxies() {
            assert!(should_extract_target_icon(
                Ok(
                    "C:\\Program Files\\BraveSoftware\\Brave-Browser\\Application\\brave.exe"
                        .to_string()
                ),
                Path::new(
                    "C:\\Program Files\\BraveSoftware\\Brave-Browser\\Application\\brave.exe"
                )
            ));
            assert!(should_extract_target_icon(
                Ok(
                    "C:\\Users\\jane\\AppData\\Local\\Programs\\Ableton\\Ableton Live 12 Suite.exe"
                        .to_string()
                ),
                Path::new(
                    "C:\\Users\\jane\\AppData\\Local\\Programs\\Ableton\\Ableton Live 12 Suite.exe"
                )
            ));
            assert!(!should_extract_target_icon(
                Ok("shell:AppsFolder\\SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify".to_string()),
                Path::new("C:\\Windows\\explorer.exe")
            ));
            assert!(!should_extract_target_icon(
                Ok("shell:AppsFolder\\WindowsTerminal_8wekyb3d8bbwe!App".to_string()),
                Path::new("C:\\Windows\\explorer.exe")
            ));
            assert!(should_extract_target_icon(
                Ok(
                    "shell:AppsFolder\\SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify /prefetch:1"
                        .to_string()
                ),
                Path::new("C:\\Windows\\explorer.exe")
            ));
            assert!(should_extract_target_icon(
                Err("arguments unavailable".to_string()),
                Path::new("C:\\Windows\\explorer.exe")
            ));
        }

        #[test]
        fn apps_folder_stage_errors_do_not_produce_icons() {
            assert_eq!(
                continue_after_apps_folder_stage::<Vec<u8>>(Err("stage failed".to_string())),
                None
            );
            assert_eq!(continue_after_apps_folder_stage::<Vec<u8>>(Ok(None)), None);
            assert_eq!(
                continue_after_apps_folder_stage(Ok(Some(vec![1u8, 2]))),
                Some(vec![1u8, 2])
            );
        }
    }
}

#[cfg(not(target_os = "windows"))]
mod imp {
    use super::PinnedTaskbarLauncher;

    pub fn list_pinned_taskbar_apps() -> Result<Vec<PinnedTaskbarLauncher>, String> {
        Ok(Vec::new())
    }

    pub fn launch_pinned_taskbar_app(_shortcut_path: String) -> Result<(), String> {
        Err("Pinned taskbar launchers are only supported on Windows".to_string())
    }

    pub fn run_pinned_taskbar_app_as_admin(_shortcut_path: String) -> Result<(), String> {
        Err("Pinned taskbar launchers are only supported on Windows".to_string())
    }

    pub fn run_audited_app_as_admin(_app_path: String) -> Result<(), String> {
        Err("Running as administrator is only supported on Windows".to_string())
    }

    pub fn pin_task_window_to_taskbar(_hwnd: String) -> Result<(), String> {
        Err("Taskbar pinning is only supported on Windows".to_string())
    }
}

#[cfg(test)]
#[path = "launchers_admin_tests.rs"]
mod launchers_admin_tests;
