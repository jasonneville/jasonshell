use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct EverythingInstallationStatus {
    pub installed_exe_path: Option<PathBuf>,
    pub process_running: bool,
    pub service_running: bool,
}

pub(crate) fn detect_everything_installation() -> EverythingInstallationStatus {
    EverythingInstallationStatus {
        installed_exe_path: installed_everything_candidates()
            .into_iter()
            .find(|path| path.is_file()),
        process_running: everything_process_running(),
        service_running: everything_service_running(),
    }
}
fn installed_everything_candidates() -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    // Roots come from the shell known-folder API, never environment variables.
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::UI::Shell::FOLDERID_Profile;
        let known = super::everything_ffi::known_program_files_folders();
        for root in [known.program_files, known.program_files_x86]
            .into_iter()
            .flatten()
        {
            candidates.push(root.join(r"Everything\Everything.exe"));
        }
        if let Some(profile) = super::everything_ffi::known_folder_path(&FOLDERID_Profile) {
            candidates.push(profile.join(r"scoop\apps\everything\current\Everything.exe"));
            candidates.push(profile.join(r"AppData\Local\Programs\Everything\Everything.exe"));
        }
    }
    candidates.push(PathBuf::from(r"C:\Program Files\Everything\Everything.exe"));
    candidates
}

#[cfg(target_os = "windows")]
fn everything_process_running() -> bool {
    use std::mem::size_of;
    use windows::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };

    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    let Ok(snapshot) = snapshot else {
        return false;
    };
    if snapshot == INVALID_HANDLE_VALUE {
        return false;
    }

    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..PROCESSENTRY32W::default()
    };
    let mut found = false;
    let mut ok = unsafe { Process32FirstW(snapshot, &mut entry).is_ok() };
    while ok {
        let name = process_entry_name(&entry);
        if name.eq_ignore_ascii_case("Everything.exe") {
            found = true;
            break;
        }
        ok = unsafe { Process32NextW(snapshot, &mut entry).is_ok() };
    }
    unsafe {
        let _ = CloseHandle(snapshot);
    }
    found
}

#[cfg(not(target_os = "windows"))]
fn everything_process_running() -> bool {
    false
}

#[cfg(target_os = "windows")]
fn process_entry_name(
    entry: &windows::Win32::System::Diagnostics::ToolHelp::PROCESSENTRY32W,
) -> String {
    let end = entry
        .szExeFile
        .iter()
        .position(|value| *value == 0)
        .unwrap_or(entry.szExeFile.len());
    String::from_utf16_lossy(&entry.szExeFile[..end])
}

/// Queries the Service Control Manager directly (no `sc.exe` spawn).
#[cfg(target_os = "windows")]
fn everything_service_running() -> bool {
    use std::mem::size_of;
    use windows::core::w;
    use windows::Win32::System::Services::{
        CloseServiceHandle, OpenSCManagerW, OpenServiceW, QueryServiceStatusEx,
        SC_MANAGER_CONNECT, SC_STATUS_PROCESS_INFO, SERVICE_QUERY_STATUS, SERVICE_RUNNING,
        SERVICE_STATUS_PROCESS,
    };

    // SAFETY: handles are opened and closed in this scope; the buffer is large enough for
    // SERVICE_STATUS_PROCESS and is read with an unaligned copy.
    unsafe {
        let Ok(manager) = OpenSCManagerW(None, None, SC_MANAGER_CONNECT) else {
            return false;
        };
        let running = match OpenServiceW(manager, w!("Everything"), SERVICE_QUERY_STATUS) {
            Ok(service) => {
                let mut buffer = [0u8; size_of::<SERVICE_STATUS_PROCESS>()];
                let mut needed = 0u32;
                let running = QueryServiceStatusEx(
                    service,
                    SC_STATUS_PROCESS_INFO,
                    Some(&mut buffer),
                    &mut needed,
                )
                .is_ok()
                    && std::ptr::read_unaligned(buffer.as_ptr().cast::<SERVICE_STATUS_PROCESS>())
                        .dwCurrentState
                        == SERVICE_RUNNING;
                let _ = CloseServiceHandle(service);
                running
            }
            Err(_) => false,
        };
        let _ = CloseServiceHandle(manager);
        running
    }
}

#[cfg(not(target_os = "windows"))]
fn everything_service_running() -> bool {
    false
}
