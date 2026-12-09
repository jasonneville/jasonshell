use crate::settings::EverythingSortMode;
use libloading::Library;
use std::collections::HashMap;
use std::env;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::SystemTime;

const REQUEST_FULL_PATH_AND_FILE_NAME: u32 = 0x0000_0004;
const REQUEST_RUN_COUNT: u32 = 0x0000_0400;
const REQUEST_HIGHLIGHTED_FILE_NAME: u32 = 0x0000_2000;
const BUFFER_CHARS: usize = 4096;
static EVERYTHING_SDK_LOCK: Mutex<()> = Mutex::new(());
/// Marker in the error text for "an earlier SDK call still holds the lock"; the provider maps it to Timeout.
pub(crate) const SDK_BUSY_MARKER: &str = "SDK busy";
const SDK_LOCK_WAIT: std::time::Duration = std::time::Duration::from_millis(250);

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct EverythingSdkRequest {
    pub query: String,
    pub max_results: usize,
    pub full_path_search: bool,
    pub sort: EverythingSortMode,
    pub content_search_enabled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct EverythingSdkRawResult {
    pub full_path: PathBuf,
    pub kind: EverythingSdkResultKind,
    pub run_count: u32,
    pub highlighted_file_name: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EverythingSdkResultKind {
    File,
    Folder,
    Volume,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum EverythingSdkError {
    IpcUnavailable,
    QueryFailed(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct EverythingSdkDetection {
    pub dll_path: Option<PathBuf>,
}

const SIGNATURE_SKIP_REASON: &str =
    "Everything SDK DLL skipped: user-writable location without a valid signature";
const MISSING_REASON: &str = "Everything SDK DLL was not found in approved system SDK locations";
/// Exact allowlist of leaf signer names (trimmed, ASCII case-insensitive; no
/// substring, prefix, or whitespace collapsing) for a user-writable Everything DLL.
const PINNED_SIGNERS: &[&str] = &["voidtools PTY LTD", "voidtools"];
/// Set when the last detection found a DLL but refused it for its signature.
static SDK_REFUSED_FOR_SIGNATURE: AtomicBool = AtomicBool::new(false);

pub(crate) fn detect_system_sdk(installed_exe: Option<&Path>) -> EverythingSdkDetection {
    let known = known_program_files_folders();
    let mut refused = false;
    let dll_path = sdk_candidates_with(installed_exe, &known)
        .into_iter()
        .filter(|path| path.is_file())
        .find(|path| {
            let admitted = admit_for_load_with(
                cfg!(debug_assertions),
                path,
                &known,
                &cached_pinned_signature_valid,
            )
            .is_ok();
            refused |= !admitted;
            admitted
        });
    SDK_REFUSED_FOR_SIGNATURE.store(dll_path.is_none() && refused, Ordering::Relaxed);
    EverythingSdkDetection { dll_path }
}

#[cfg_attr(not(test), allow(dead_code))] // test seam; production uses `sdk_candidates_with`
pub(crate) fn sdk_candidates(installed_exe: Option<&Path>) -> Vec<PathBuf> {
    sdk_candidates_with(installed_exe, &known_program_files_folders())
}

fn sdk_candidates_with(installed_exe: Option<&Path>, known: &KnownFolders) -> Vec<PathBuf> {
    let known = known.clone();
    let mut candidates = everything_dll_candidates(
        env::var_os("JASONSHELL_EVERYTHING_SDK_DIR").map(PathBuf::from),
        env::current_dir().ok(),
        installed_exe.and_then(Path::parent).map(Path::to_path_buf),
        known.program_files.clone(),
        cfg!(debug_assertions),
    );
    if let Some(x86) = known.program_files_x86 {
        candidates.push(x86.join(r"Everything\Everything64.dll"));
        candidates.push(x86.join(r"Everything\Everything.dll"));
    }
    candidates
}

/// Program Files roots resolved from the shell known-folder API (never from
/// environment variables, which a parent process can forge).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct KnownFolders {
    pub program_files: Option<PathBuf>,
    pub program_files_x86: Option<PathBuf>,
}

/// Whether a DLL location can be written by a standard user.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DllLocationClass {
    AdminOnly,
    UserWritable,
}

#[cfg(windows)]
pub(crate) fn known_folder_path(id: &windows::core::GUID) -> Option<PathBuf> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{SHGetKnownFolderPath, KNOWN_FOLDER_FLAG};
    // SAFETY: the returned PWSTR is nul-terminated, copied, then freed with CoTaskMemFree.
    unsafe {
        let pwstr = SHGetKnownFolderPath(id, KNOWN_FOLDER_FLAG(0), None).ok()?;
        let path = pwstr.to_string().ok().map(PathBuf::from);
        CoTaskMemFree(Some(pwstr.0 as *const _));
        path
    }
}

#[cfg(windows)]
pub(crate) fn known_program_files_folders() -> KnownFolders {
    use windows::Win32::UI::Shell::{FOLDERID_ProgramFiles, FOLDERID_ProgramFilesX86};
    KnownFolders {
        program_files: known_folder_path(&FOLDERID_ProgramFiles),
        program_files_x86: known_folder_path(&FOLDERID_ProgramFilesX86),
    }
}

#[cfg(not(windows))]
pub(crate) fn known_program_files_folders() -> KnownFolders {
    KnownFolders::default()
}

/// Lexically normalises an absolute drive-letter path into lowercase
/// components with `.`/`..` collapsed. `None` for relative, UNC, device or
/// escaping paths.
fn normalized_components(path: &Path) -> Option<Vec<String>> {
    let text = path.to_string_lossy().replace('/', "\\").to_lowercase();
    if text.starts_with("\\\\") {
        return None;
    }
    let mut parts = text.split('\\');
    let drive = parts.next()?;
    let bytes = drive.as_bytes();
    if bytes.len() != 2 || !bytes[0].is_ascii_alphabetic() || bytes[1] != b':' {
        return None;
    }
    let mut out = vec![drive.to_string()];
    for part in parts {
        match part {
            "" | "." => {}
            ".." => {
                if out.len() <= 1 {
                    return None;
                }
                out.pop();
            }
            other => out.push(other.to_string()),
        }
    }
    Some(out)
}

pub(crate) fn classify_dll_location(path: &Path, known: &KnownFolders) -> DllLocationClass {
    let Some(candidate) = normalized_components(path) else {
        return DllLocationClass::UserWritable;
    };
    for root in [&known.program_files, &known.program_files_x86]
        .into_iter()
        .flatten()
    {
        if let Some(root) = normalized_components(root) {
            if root.len() > 1 && candidate.len() > root.len() && candidate.starts_with(&root) {
                return DllLocationClass::AdminOnly;
            }
        }
    }
    DllLocationClass::UserWritable
}

/// Admission policy: admin-only locations load as-is; user-writable ones must
/// carry a valid Authenticode signature.
pub(crate) fn admit_dll_candidate(
    path: &Path,
    known: &KnownFolders,
    signature_valid: &dyn Fn(&Path) -> bool,
) -> Result<(), String> {
    match classify_dll_location(path, known) {
        DllLocationClass::AdminOnly => Ok(()),
        DllLocationClass::UserWritable => {
            if signature_valid(path) {
                Ok(())
            } else {
                Err(SIGNATURE_SKIP_REASON.to_string())
            }
        }
    }
}

/// Admission with an explicit dev gate: `allow_dev` (debug builds) admits every
/// candidate; release builds (`false`) enforce `admit_dll_candidate`.
pub(crate) fn admit_for_load_with(
    allow_dev: bool,
    path: &Path,
    known: &KnownFolders,
    signature_valid: &dyn Fn(&Path) -> bool,
) -> Result<(), String> {
    if allow_dev {
        return Ok(());
    }
    admit_dll_candidate(path, known, signature_valid)
}

/// Trust plus signer pin, memoised per (path, size, mtime) for the process lifetime.
fn cached_pinned_signature_valid(path: &Path) -> bool {
    type Cache = HashMap<PathBuf, (u64, SystemTime, bool)>;
    static CACHE: Mutex<Option<Cache>> = Mutex::new(None);
    let stamp = std::fs::metadata(path)
        .ok()
        .and_then(|meta| Some((meta.len(), meta.modified().ok()?)));
    if let Some((len, modified)) = stamp {
        if let Ok(guard) = CACHE.lock() {
            if let Some((cached_len, cached_modified, valid)) =
                guard.as_ref().and_then(|cache| cache.get(path))
            {
                if *cached_len == len && *cached_modified == modified {
                    return *valid;
                }
            }
        }
    }
    let valid = pinned_signature_valid(path, None);
    if let Some((len, modified)) = stamp {
        if let Ok(mut guard) = CACHE.lock() {
            guard
                .get_or_insert_with(HashMap::new)
                .insert(path.to_path_buf(), (len, modified, valid));
        }
    }
    valid
}

fn signer_matches_pin(signer: &str) -> bool {
    let signer = signer.trim();
    PINNED_SIGNERS
        .iter()
        .any(|pin| signer.eq_ignore_ascii_case(pin))
}

/// Valid Authenticode signature AND leaf signer in the voidtools allowlist. `file`
/// verifies an already-open handle (so the checked file is the loaded file).
#[cfg(windows)]
fn pinned_signature_valid(path: &Path, file: Option<windows::Win32::Foundation::HANDLE>) -> bool {
    let (trusted, signer) = verify_trust(path, file, true);
    trusted && signer.is_some_and(|name| signer_matches_pin(&name))
}

#[cfg(not(windows))]
fn pinned_signature_valid(_path: &Path, _file: Option<()>) -> bool {
    false
}

#[cfg(windows)]
#[cfg_attr(not(test), allow(dead_code))] // unpinned check kept for tests; production uses `pinned_signature_valid`
pub(crate) fn authenticode_signature_valid(path: &Path) -> bool {
    verify_trust(path, None, false).0
}

/// WinVerifyTrust (no UI, no revocation network) returning (trusted, leaf signer name).
#[cfg(windows)]
fn verify_trust(
    path: &Path,
    file: Option<windows::Win32::Foundation::HANDLE>,
    want_signer: bool,
) -> (bool, Option<String>) {
    use std::ffi::c_void;
    use std::mem::size_of;
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{HANDLE, HWND, INVALID_HANDLE_VALUE};
    use windows::Win32::Security::Cryptography::{
        CertGetNameStringW, CERT_NAME_SIMPLE_DISPLAY_TYPE,
    };
    use windows::Win32::Security::WinTrust::{
        WTHelperGetProvCertFromChain, WTHelperGetProvSignerFromChain,
        WTHelperProvDataFromStateData, WinVerifyTrust, WINTRUST_ACTION_GENERIC_VERIFY_V2,
        WINTRUST_DATA, WINTRUST_DATA_0, WINTRUST_FILE_INFO, WTD_CACHE_ONLY_URL_RETRIEVAL,
        WTD_CHOICE_FILE, WTD_REVOKE_NONE, WTD_STATEACTION_CLOSE, WTD_STATEACTION_VERIFY,
        WTD_UI_NONE,
    };

    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut file_info = WINTRUST_FILE_INFO {
        cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: PCWSTR(wide.as_ptr()),
        hFile: file.unwrap_or(HANDLE::default()),
        ..Default::default()
    };
    let mut data = WINTRUST_DATA {
        cbStruct: size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        fdwRevocationChecks: WTD_REVOKE_NONE,
        dwUnionChoice: WTD_CHOICE_FILE,
        Anonymous: WINTRUST_DATA_0 {
            pFile: &mut file_info,
        },
        dwStateAction: WTD_STATEACTION_VERIFY,
        dwProvFlags: WTD_CACHE_ONLY_URL_RETRIEVAL,
        ..Default::default()
    };
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    // INVALID_HANDLE_VALUE as hwnd means "no UI".
    let hwnd = HWND(INVALID_HANDLE_VALUE.0);
    // SAFETY: data/file_info/wide outlive both calls; the second call releases provider state.
    let status = unsafe {
        WinVerifyTrust(
            hwnd,
            &mut action,
            &mut data as *mut WINTRUST_DATA as *mut c_void,
        )
    };
    let mut signer = None;
    if status == 0 && want_signer {
        // SAFETY: the provider state from the VERIFY call is still open; the helpers
        // return pointers into it that are only read before the CLOSE call below.
        unsafe {
            let provider = WTHelperProvDataFromStateData(data.hWVTStateData);
            if !provider.is_null() {
                let signer_entry = WTHelperGetProvSignerFromChain(provider, 0, false, 0);
                if !signer_entry.is_null() {
                    let cert = WTHelperGetProvCertFromChain(signer_entry, 0);
                    if !cert.is_null() && !(*cert).pCert.is_null() {
                        let mut name = vec![0_u16; 256];
                        let len = CertGetNameStringW(
                            (*cert).pCert,
                            CERT_NAME_SIMPLE_DISPLAY_TYPE,
                            0,
                            None,
                            Some(&mut name),
                        ) as usize;
                        if len > 1 && len <= name.len() {
                            signer = Some(String::from_utf16_lossy(&name[..len - 1]));
                        }
                    }
                }
            }
        }
    }
    data.dwStateAction = WTD_STATEACTION_CLOSE;
    unsafe {
        let _ = WinVerifyTrust(
            hwnd,
            &mut action,
            &mut data as *mut WINTRUST_DATA as *mut c_void,
        );
    }
    (status == 0, signer)
}

/// Read-only handle that denies write/delete sharing so the verified file cannot
/// be swapped before it is loaded. Closed on drop.
#[cfg(windows)]
struct HeldFile(windows::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl Drop for HeldFile {
    fn drop(&mut self) {
        // SAFETY: handle was opened by `open_held_file` and is closed exactly once.
        unsafe {
            let _ = windows::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

#[cfg(windows)]
fn open_held_file(path: &Path) -> Result<HeldFile, String> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::GENERIC_READ;
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, OPEN_EXISTING,
    };
    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: `wide` is nul-terminated and outlives the call.
    unsafe {
        CreateFileW(
            PCWSTR(wide.as_ptr()),
            GENERIC_READ.0,
            FILE_SHARE_READ,
            None,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            None,
        )
    }
    .map(HeldFile)
    .map_err(|_| "Everything SDK DLL could not be opened for verification".to_string())
}

#[cfg(not(windows))]
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn authenticode_signature_valid(_path: &Path) -> bool {
    false
}

/// Pure DLL candidate policy. The env override and working-directory
/// candidates are developer conveniences (`allow_dev_candidates`, i.e. debug
/// builds only): in release a hijacked env var or cwd must never choose code we
/// load in-process. Release candidates are always absolute.
pub(crate) fn everything_dll_candidates(
    env_dir: Option<PathBuf>,
    cwd: Option<PathBuf>,
    installed_dir: Option<PathBuf>,
    program_files: Option<PathBuf>,
    allow_dev_candidates: bool,
) -> Vec<PathBuf> {
    let mut candidates = Vec::new();

    if allow_dev_candidates {
        if let Some(dir) = env_dir {
            candidates.push(dir.join("Everything64.dll"));
            candidates.push(dir.join("Everything.dll"));
        }
        if let Some(current_dir) = cwd {
            push_repo_local_sdk_candidates(&mut candidates, &current_dir);
        }
    }

    if let Some(dir) = installed_dir {
        candidates.push(dir.join("Everything64.dll"));
        candidates.push(dir.join("Everything.dll"));
    }

    if let Some(program_files) = program_files {
        candidates.push(program_files.join(r"Everything SDK\dll\Everything64.dll"));
        candidates.push(program_files.join(r"Everything\Everything64.dll"));
        candidates.push(program_files.join(r"Everything\Everything.dll"));
    }

    if !allow_dev_candidates {
        candidates.retain(|path| path.is_absolute());
    }
    candidates
}

fn push_repo_local_sdk_candidates(candidates: &mut Vec<PathBuf>, current_dir: &Path) {
    for root in current_dir.ancestors().take(4) {
        let dll_dir = root.join(r".local\Everything-SDK\dll");
        candidates.push(dll_dir.join("Everything64.dll"));
        candidates.push(dll_dir.join("Everything.dll"));
    }
}

/// Health/detail text for "no usable SDK". Names the signature refusal when a DLL
/// was found but skipped; never includes a path.
pub(crate) fn sdk_missing_message() -> &'static str {
    if SDK_REFUSED_FOR_SIGNATURE.load(Ordering::Relaxed) {
        SIGNATURE_SKIP_REASON
    } else {
        MISSING_REASON
    }
}

pub(crate) fn query_everything_sdk(
    dll_path: &Path,
    request: &EverythingSdkRequest,
) -> Result<Vec<EverythingSdkRawResult>, EverythingSdkError> {
    with_serialized_sdk_access(|| {
        let library = cached_everything_library(dll_path)?;
        // SAFETY: fixed Everything SDK symbols are called with documented signatures;
        // all string buffers are nul-terminated UTF-16 and reset is called before releasing the global SDK lock.
        unsafe { run_query_with_library(library, request) }
    })
}

/// Process-wide loaded SDK. Loaded once with a restricted DLL search (the DLL's
/// own directory plus System32, never the application/cwd/PATH order) and kept
/// loaded for the process lifetime. Only reached with the SDK lock held.
static EVERYTHING_LIBRARY: Mutex<Option<(PathBuf, &'static Library)>> = Mutex::new(None);

fn cached_everything_library(dll_path: &Path) -> Result<&'static Library, EverythingSdkError> {
    let mut cached = EVERYTHING_LIBRARY
        .lock()
        .map_err(|_| EverythingSdkError::QueryFailed("Everything SDK cache failed".to_string()))?;
    if let Some((path, library)) = cached.as_ref() {
        if path == dll_path {
            return Ok(library);
        }
    }
    if !dll_path.is_absolute() {
        return Err(EverythingSdkError::QueryFailed(
            "Everything SDK DLL path must be absolute".to_string(),
        ));
    }
    let library: &'static Library = Box::leak(Box::new(load_admitted_library(
        dll_path,
        &known_program_files_folders(),
        cfg!(debug_assertions),
    )?));
    *cached = Some((dll_path.to_path_buf(), library));
    Ok(library)
}

/// Opens the DLL with write/delete sharing denied, admits that exact handle, and
/// keeps it open across the load so the verified file is the loaded file.
#[cfg(windows)]
fn load_admitted_library(
    dll_path: &Path,
    known: &KnownFolders,
    allow_dev: bool,
) -> Result<Library, EverythingSdkError> {
    let held = open_held_file(dll_path).map_err(EverythingSdkError::QueryFailed)?;
    admit_for_load_with(allow_dev, dll_path, known, &|path| {
        pinned_signature_valid(path, Some(held.0))
    })
    .map_err(EverythingSdkError::QueryFailed)?;
    // Dev candidates (debug builds) keep the full search; release classifies the path.
    let class = if allow_dev {
        DllLocationClass::AdminOnly
    } else {
        classify_dll_location(dll_path, known)
    };
    let library = load_everything_library(dll_path, load_flags_for(class));
    drop(held);
    library
}

/// `LoadLibraryExW` search flags. Admin-only (Program Files) DLLs may resolve
/// siblings from their own directory; user-writable ones load with System32 only
/// so planted sibling DLLs are never resolved.
#[cfg(windows)]
pub(crate) fn load_flags_for(class: DllLocationClass) -> u32 {
    use libloading::os::windows::{LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32};
    match class {
        DllLocationClass::AdminOnly => {
            LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32
        }
        DllLocationClass::UserWritable => LOAD_LIBRARY_SEARCH_SYSTEM32,
    }
}

#[cfg(not(windows))]
pub(crate) fn load_flags_for(_class: DllLocationClass) -> u32 {
    0
}

#[cfg(not(windows))]
fn load_admitted_library(
    dll_path: &Path,
    _known: &KnownFolders,
    _allow_dev: bool,
) -> Result<Library, EverythingSdkError> {
    load_everything_library(dll_path, 0)
}

#[cfg(windows)]
fn load_everything_library(dll_path: &Path, flags: u32) -> Result<Library, EverythingSdkError> {
    use libloading::os::windows::Library as WindowsLibrary;
    // SAFETY: loading the Everything SDK (LoadLibraryExW under the hood) runs its
    // DllMain; callers admit the path via `admit_dll_candidate` first and the
    // search order is restricted by `load_flags_for`.
    unsafe { WindowsLibrary::load_with_flags(dll_path, flags) }
        .map(Library::from)
        .map_err(|error| EverythingSdkError::QueryFailed(error.to_string()))
}

#[cfg(not(windows))]
fn load_everything_library(_dll_path: &Path, _flags: u32) -> Result<Library, EverythingSdkError> {
    Err(EverythingSdkError::QueryFailed(
        "Everything SDK is only available on Windows".to_string(),
    ))
}

fn with_serialized_sdk_access<T>(
    operation: impl FnOnce() -> Result<T, EverythingSdkError>,
) -> Result<T, EverythingSdkError> {
    // Bounded wait: a previous query abandoned by the deadline may still be inside the SDK holding this lock.
    // Replacement workers must fail fast instead of piling up behind it.
    let started = std::time::Instant::now();
    let _guard = loop {
        match EVERYTHING_SDK_LOCK.try_lock() {
            Ok(guard) => break guard,
            Err(std::sync::TryLockError::Poisoned(poisoned)) => {
                // A panic inside an earlier query poisoned the lock; the SDK resets per query, so recover.
                tracing::warn!("Everything SDK lock was poisoned by an earlier panic; recovering");
                let guard = poisoned.into_inner();
                EVERYTHING_SDK_LOCK.clear_poison();
                break guard;
            }
            Err(std::sync::TryLockError::WouldBlock) => {
                if started.elapsed() >= SDK_LOCK_WAIT {
                    return Err(EverythingSdkError::QueryFailed(format!(
                        "Everything {SDK_BUSY_MARKER}: a previous query is still running"
                    )));
                }
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
        }
    };
    operation()
}

unsafe fn run_query_with_library(
    library: &Library,
    request: &EverythingSdkRequest,
) -> Result<Vec<EverythingSdkRawResult>, EverythingSdkError> {
    type SetSearch = unsafe extern "system" fn(*const u16) -> u32;
    type SetBool = unsafe extern "system" fn(i32);
    type SetU32 = unsafe extern "system" fn(u32);
    type Query = unsafe extern "system" fn(i32) -> i32;
    type GetU32 = unsafe extern "system" fn() -> u32;
    type ResultBool = unsafe extern "system" fn(u32) -> i32;
    type GetPath = unsafe extern "system" fn(u32, *mut u16, u32);
    type GetResultRunCount = unsafe extern "system" fn(u32) -> u32;
    type GetHighlighted = unsafe extern "system" fn(u32) -> *const u16;
    type Reset = unsafe extern "system" fn();

    let set_search =
        unsafe { library.get::<SetSearch>(b"Everything_SetSearchW\0") }.map_err(symbol_error)?;
    let set_match_path =
        unsafe { library.get::<SetBool>(b"Everything_SetMatchPath\0") }.map_err(symbol_error)?;
    let set_max = unsafe { library.get::<SetU32>(b"Everything_SetMax\0") }.map_err(symbol_error)?;
    let set_offset =
        unsafe { library.get::<SetU32>(b"Everything_SetOffset\0") }.map_err(symbol_error)?;
    let set_sort =
        unsafe { library.get::<SetU32>(b"Everything_SetSort\0") }.map_err(symbol_error)?;
    let set_request_flags =
        unsafe { library.get::<SetU32>(b"Everything_SetRequestFlags\0") }.map_err(symbol_error)?;
    let query = unsafe { library.get::<Query>(b"Everything_QueryW\0") }.map_err(symbol_error)?;
    let get_last_error =
        unsafe { library.get::<GetU32>(b"Everything_GetLastError\0") }.map_err(symbol_error)?;
    let get_num_results =
        unsafe { library.get::<GetU32>(b"Everything_GetNumResults\0") }.map_err(symbol_error)?;
    let is_folder = unsafe { library.get::<ResultBool>(b"Everything_IsFolderResult\0") }
        .map_err(symbol_error)?;
    let is_file =
        unsafe { library.get::<ResultBool>(b"Everything_IsFileResult\0") }.map_err(symbol_error)?;
    let get_path = unsafe { library.get::<GetPath>(b"Everything_GetResultFullPathNameW\0") }
        .map_err(symbol_error)?;
    let get_run_count =
        unsafe { library.get::<GetResultRunCount>(b"Everything_GetResultRunCount\0") }
            .map_err(symbol_error)?;
    let get_highlighted =
        unsafe { library.get::<GetHighlighted>(b"Everything_GetResultHighlightedFileNameW\0") }
            .map_err(symbol_error)?;
    let reset = unsafe { library.get::<Reset>(b"Everything_Reset\0") }.map_err(symbol_error)?;

    let result = (|| {
        let query_text = wide(&request.query);
        unsafe {
            set_search(query_text.as_ptr());
            set_offset(0);
            set_max(request.max_results as u32);
            set_sort(sort_mode(request.sort));
            set_match_path(i32::from(request.full_path_search));
            set_request_flags(request_flags(request.sort));

            if query(1) == 0 {
                return Err(map_last_error(get_last_error()));
            }

            let count = get_num_results().min(request.max_results as u32);
            let mut results = Vec::with_capacity(count as usize);
            for index in 0..count {
                let mut buffer = vec![0u16; BUFFER_CHARS];
                get_path(index, buffer.as_mut_ptr(), BUFFER_CHARS as u32);
                let full_path = PathBuf::from(utf16_nul_terminated(&buffer));
                let kind = if is_folder(index) != 0 {
                    EverythingSdkResultKind::Folder
                } else if is_file(index) != 0 {
                    EverythingSdkResultKind::File
                } else {
                    EverythingSdkResultKind::Volume
                };
                let highlighted = string_from_wide_ptr(get_highlighted(index));
                results.push(EverythingSdkRawResult {
                    full_path,
                    kind,
                    run_count: get_run_count(index),
                    highlighted_file_name: highlighted,
                });
            }
            Ok(results)
        }
    })();

    unsafe {
        reset();
    }
    result
}

fn symbol_error(error: libloading::Error) -> EverythingSdkError {
    EverythingSdkError::QueryFailed(format!("Everything SDK symbol missing: {error}"))
}

fn map_last_error(code: u32) -> EverythingSdkError {
    match code {
        0 => EverythingSdkError::QueryFailed("Everything query returned false".to_string()),
        1 => EverythingSdkError::QueryFailed("Everything SDK memory error".to_string()),
        2 => EverythingSdkError::IpcUnavailable,
        6 => EverythingSdkError::QueryFailed("Everything SDK invalid call".to_string()),
        _ => EverythingSdkError::QueryFailed(format!("Everything SDK error {code}")),
    }
}

fn request_flags(sort: EverythingSortMode) -> u32 {
    let base = REQUEST_FULL_PATH_AND_FILE_NAME | REQUEST_HIGHLIGHTED_FILE_NAME;
    if sort == EverythingSortMode::RunCountDesc {
        base | REQUEST_RUN_COUNT
    } else {
        base
    }
}

fn sort_mode(sort: EverythingSortMode) -> u32 {
    match sort {
        EverythingSortMode::NameAsc => 1,
        EverythingSortMode::PathAsc => 3,
        EverythingSortMode::DateModifiedDesc => 14,
        EverythingSortMode::RunCountDesc => 20,
    }
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

fn utf16_nul_terminated(buffer: &[u16]) -> String {
    let len = buffer
        .iter()
        .position(|value| *value == 0)
        .unwrap_or(buffer.len());
    String::from_utf16_lossy(&buffer[..len])
}

unsafe fn string_from_wide_ptr(ptr: *const u16) -> Option<String> {
    if ptr.is_null() {
        return None;
    }
    let mut len = 0usize;
    while unsafe { *ptr.add(len) } != 0 {
        len += 1;
    }
    Some(String::from_utf16_lossy(unsafe {
        std::slice::from_raw_parts(ptr, len)
    }))
}

/// Test-only guard: every test that touches the process-global `EVERYTHING_SDK_LOCK` (hold, poison, or
/// contend on it) must hold this for its whole body so the filters pass deterministically in parallel.
#[cfg(test)]
pub(crate) static SDK_TEST_GUARD: Mutex<()> = Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Barrier};
    use std::thread;
    use std::time::Duration;

    #[test]
    fn sdk_candidates_include_installed_everything_directory_without_recursive_scan() {
        let candidates = sdk_candidates(Some(Path::new(
            r"C:\Program Files\Everything\Everything.exe",
        )));

        assert!(candidates
            .iter()
            .any(|path| path.ends_with(r"Everything\Everything64.dll")));
        assert!(candidates
            .iter()
            .any(|path| path.ends_with(r"Everything\Everything.dll")));
    }

    #[test]
    fn sdk_candidates_include_repo_local_everything_sdk_without_env_dependency() {
        let candidates = sdk_candidates(None);

        assert!(candidates
            .iter()
            .any(|path| path.ends_with(r".local\Everything-SDK\dll\Everything64.dll")));
    }

    #[test]
    fn maps_everything_sort_modes_to_sdk_constants() {
        assert_eq!(sort_mode(EverythingSortMode::NameAsc), 1);
        assert_eq!(sort_mode(EverythingSortMode::PathAsc), 3);
        assert_eq!(sort_mode(EverythingSortMode::DateModifiedDesc), 14);
        assert_eq!(sort_mode(EverythingSortMode::RunCountDesc), 20);
    }

    #[test]
    fn sdk_access_lock_serializes_overlapping_queries() {
        let _serial = SDK_TEST_GUARD.lock().unwrap_or_else(|e| e.into_inner());
        let active = Arc::new(AtomicUsize::new(0));
        let max_active = Arc::new(AtomicUsize::new(0));
        let completed = Arc::new(AtomicUsize::new(0));
        let barrier = Arc::new(Barrier::new(4));
        let mut handles = Vec::new();

        for _ in 0..4 {
            let active = Arc::clone(&active);
            let max_active = Arc::clone(&max_active);
            let completed = Arc::clone(&completed);
            let barrier = Arc::clone(&barrier);
            handles.push(thread::spawn(move || {
                barrier.wait();
                // The lock is process-global and other (non-guarded) tests drive the real Everything runtime, which can
                // hold it past the 250 ms busy wait. Busy is a legitimate outcome: retry (bounded) until this thread runs.
                let deadline = std::time::Instant::now() + Duration::from_secs(30);
                loop {
                    let result = with_serialized_sdk_access(|| {
                        let current = active.fetch_add(1, Ordering::SeqCst) + 1;
                        max_active.fetch_max(current, Ordering::SeqCst);
                        thread::sleep(Duration::from_millis(5));
                        active.fetch_sub(1, Ordering::SeqCst);
                        Ok(())
                    });
                    match result {
                        Ok(()) => {
                            completed.fetch_add(1, Ordering::SeqCst);
                            break;
                        }
                        Err(EverythingSdkError::QueryFailed(message))
                            if message.contains(SDK_BUSY_MARKER)
                                && std::time::Instant::now() < deadline => {}
                        Err(other) => panic!("unexpected SDK access error: {other:?}"),
                    }
                }
            }));
        }

        for handle in handles {
            handle.join().unwrap();
        }

        assert_eq!(
            completed.load(Ordering::SeqCst),
            4,
            "every thread must eventually run"
        );
        assert_eq!(active.load(Ordering::SeqCst), 0);
        assert_eq!(max_active.load(Ordering::SeqCst), 1);
    }
}

#[cfg(test)]
#[path = "everything_tier0_tests.rs"]
mod tier0_tests;

#[cfg(test)]
#[path = "everything_sec_tests.rs"]
mod everything_sec_tests;

#[cfg(test)]
#[path = "everything_review_tests.rs"]
mod everything_review_tests;

#[cfg(test)]
#[path = "everything_flags_tests.rs"]
mod everything_flags_tests;

#[cfg(test)]
#[path = "everything_lock_tests.rs"]
mod everything_lock_tests;
