//! Staging of a signature-verified update installer, and the "last install attempt" marker.
//!
//! The updater plugin verifies the package signature in memory. Instead of letting its `install` write the bytes to
//! `%TEMP%` at the moment the process exits (that write, up to 256 MiB, would eat the exit's restore budget and the plugin
//! then ends the process itself without reporting whether the installer started), the package is written HERE, right
//! after the download, into a private random directory under `%LOCALAPPDATA%\JasonShell\updates\`:
//!
//! * the directory is created with a protected DACL that grants the current user only;
//! * the file is written, closed, and reopened read-only with `FILE_SHARE_READ` only. The handle is held until the
//!   installer is started, so nobody can write to or delete the file in between (the installer image cannot be swapped);
//! * its SHA-256 is compared with the hash of the verified in-memory bytes after the write and again right before launch;
//! * launching is `ShellExecuteExW` with the result checked. The caller then leaves through the normal graceful exit.
//!
//! Invariant (owned by `updater.rs`): a staged installer exists only while the updater status is `ReadyToInstall` or
//! `Installing`. It is dropped (directory removed) on cancel, error, a new check, an idle timeout and at startup; only the
//! launched installer's directory is left behind, and the next start removes it.
//!
//! The marker stores the version only. At the next start a marker whose version differs from the running build means the
//! installer did not finish: the status then says so instead of silently showing "idle".

use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

const MARKER_FILE: &str = "last-attempt.json";
const MARKER_MAX_BYTES: u64 = 512;
/// Same arguments the plugin passes: passive progress UI, restart afterwards, update mode (keeps data), no app args.
#[cfg(windows)]
const INSTALLER_ARGS: &str = "/P /R /UPDATE /ARGS";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PreviousAttempt {
    NoAttempt,
    Completed,
    Incomplete,
}

fn decide(marker_version: Option<&str>, running_version: &str) -> PreviousAttempt {
    match marker_version {
        None => PreviousAttempt::NoAttempt,
        Some(version) if version == running_version => PreviousAttempt::Completed,
        Some(_) => PreviousAttempt::Incomplete,
    }
}

fn version_is_path_safe(version: &str) -> bool {
    !version.is_empty()
        && version.len() <= 64
        && version
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
}

pub(crate) fn updates_root() -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from)?;
    Some(base.join("JasonShell").join("updates"))
}

fn read_marker(root: &Path) -> Option<String> {
    let path = root.join(MARKER_FILE);
    if fs::metadata(&path).ok()?.len() > MARKER_MAX_BYTES {
        return None;
    }
    let value: serde_json::Value = serde_json::from_str(&fs::read_to_string(path).ok()?).ok()?;
    let version = value.get("version")?.as_str()?;
    version_is_path_safe(version).then(|| version.to_string())
}

/// Startup: reads and removes the marker, removes every leftover staging directory, and says how the last attempt went.
pub(crate) fn settle_previous_attempt(running_version: &str) -> PreviousAttempt {
    let Some(root) = updates_root() else {
        return PreviousAttempt::NoAttempt;
    };
    let marker = read_marker(&root);
    let _ = fs::remove_file(root.join(MARKER_FILE));
    if let Ok(entries) = fs::read_dir(&root) {
        for entry in entries.flatten() {
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                // Best effort: a still-running installer keeps its own directory until the next start.
                let _ = fs::remove_dir_all(entry.path());
            }
        }
    }
    decide(marker.as_deref(), running_version)
}

fn random_name() -> String {
    use std::hash::{BuildHasher, Hasher, RandomState};
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    let mut name = String::new();
    for round in 0_u8..2 {
        let mut hasher = RandomState::new().build_hasher();
        hasher.write_u128(nanos);
        hasher.write_u32(std::process::id());
        hasher.write_u8(round);
        name.push_str(&format!("{:016x}", hasher.finish()));
    }
    name
}

fn hash_from_start(file: &mut File) -> io::Result<[u8; 32]> {
    file.seek(SeekFrom::Start(0))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0_u8; 256 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            return Ok(hasher.finalize().into());
        }
        hasher.update(&buffer[..read]);
    }
}

/// A verified installer on disk. Dropping it closes the handle and removes its directory unless it was launched.
#[cfg(windows)]
pub(crate) struct StagedInstaller {
    dir: PathBuf,
    path: PathBuf,
    file: Option<File>,
    sha256: [u8; 32],
    version: String,
    launched: bool,
}

#[cfg(windows)]
impl StagedInstaller {
    pub(crate) fn stage(version: &str, bytes: &[u8]) -> io::Result<Self> {
        let root = updates_root().ok_or_else(|| io::Error::other("no local app data folder"))?;
        Self::stage_in(&root, version, bytes)
    }

    fn stage_in(root: &Path, version: &str, bytes: &[u8]) -> io::Result<Self> {
        if !version_is_path_safe(version) {
            return Err(io::Error::other("version is not usable in a file name"));
        }
        fs::create_dir_all(root)?;
        let dir = root.join(random_name());
        create_private_dir(&dir)?;
        let mut staged = Self {
            path: dir.join(format!("JasonShell-{version}-setup.exe")),
            dir,
            file: None,
            sha256: Sha256::digest(bytes).into(),
            version: version.to_string(),
            launched: false,
        };
        {
            let mut out = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&staged.path)?;
            out.write_all(bytes)?;
            out.sync_all()?;
        }
        staged.file = Some(open_deny_write(&staged.path)?);
        staged.check_hash()?;
        Ok(staged)
    }

    fn check_hash(&mut self) -> io::Result<()> {
        let file = self
            .file
            .as_mut()
            .ok_or_else(|| io::Error::other("staged installer is not open"))?;
        if hash_from_start(file)? == self.sha256 {
            Ok(())
        } else {
            Err(io::Error::other(
                "staged installer does not match the verified package",
            ))
        }
    }

    /// Final lane: record the attempt (version only), re-hash through the held handle, start the installer and check the
    /// ShellExecute result. Returns an error when the installer was NOT started.
    pub(crate) fn launch(&mut self) -> io::Result<()> {
        let root = self
            .dir
            .parent()
            .ok_or_else(|| io::Error::other("staging directory has no parent"))?;
        fs::write(
            root.join(MARKER_FILE),
            serde_json::json!({ "version": self.version }).to_string(),
        )?;
        // The marker is written first, so a refused launch (hash mismatch) is also reported by the next start.
        self.check_hash()?;
        shell_execute(&self.path, INSTALLER_ARGS)?;
        self.launched = true;
        Ok(())
    }
}

#[cfg(windows)]
impl Drop for StagedInstaller {
    fn drop(&mut self) {
        self.file = None;
        if !self.launched {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }
}

#[cfg(windows)]
fn open_deny_write(path: &Path) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows::Win32::Storage::FileSystem::FILE_SHARE_READ;
    OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ.0)
        .open(path)
}

#[cfg(windows)]
fn create_private_dir(dir: &Path) -> io::Result<()> {
    use crate::shell_lifecycle::{single_instance::SecurityDescriptor, win};
    use windows::Win32::Storage::FileSystem::CreateDirectoryW;
    let sid = win::current_user_sid_string()
        .ok_or_else(|| io::Error::other("current user SID unavailable"))?;
    // Protected (no inherited entries), full control for the current user only.
    let descriptor = SecurityDescriptor::from_sddl(&format!("D:P(A;OICI;FA;;;{sid})"))?;
    let wide = win::wide(&dir.to_string_lossy());
    // SAFETY: `wide` and the descriptor outlive the call.
    unsafe { CreateDirectoryW(win::pcwstr(&wide), Some(descriptor.attributes())) }
        .map_err(|error| io::Error::from_raw_os_error(error.code().0 & 0xFFFF))
}

#[cfg(windows)]
fn shell_execute(path: &Path, parameters: &str) -> io::Result<()> {
    use crate::shell_lifecycle::win;
    use windows::Win32::System::Com::{
        CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
    };
    use windows::Win32::UI::Shell::{
        ShellExecuteExW, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW,
    };
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let verb = win::wide("open");
    let file = win::wide(&path.to_string_lossy());
    let params = win::wide(parameters);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        lpVerb: win::pcwstr(&verb),
        lpFile: win::pcwstr(&file),
        lpParameters: win::pcwstr(&params),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // ShellExecute may need COM (shell verbs, handlers): a single-threaded apartment for exactly this call.
    // SAFETY: balanced below; if an apartment already exists (RPC_E_CHANGED_MODE) nothing is uninitialised by us.
    let initialised =
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) }.is_ok();
    // SAFETY: every string buffer outlives the call and `info` is fully initialised.
    let result = unsafe { ShellExecuteExW(&mut info) }
        .map_err(|error| io::Error::from_raw_os_error(error.code().0 & 0xFFFF));
    if initialised {
        // SAFETY: pairs the successful CoInitializeEx above on this thread.
        unsafe { CoUninitialize() };
    }
    result
}

/// Non-Windows builds never stage anything (the updater is Windows-only); the type only keeps the shared code compiling.
#[cfg(not(windows))]
pub(crate) struct StagedInstaller;

#[cfg(not(windows))]
impl StagedInstaller {
    pub(crate) fn stage(_version: &str, _bytes: &[u8]) -> io::Result<Self> {
        Err(io::Error::other("updates are only supported on Windows"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_marker_for_another_version_means_the_install_did_not_finish() {
        assert_eq!(decide(None, "0.1.0"), PreviousAttempt::NoAttempt);
        assert_eq!(decide(Some("0.2.0"), "0.2.0"), PreviousAttempt::Completed);
        assert_eq!(decide(Some("0.2.0"), "0.1.0"), PreviousAttempt::Incomplete);
    }

    #[test]
    fn only_file_name_safe_versions_are_staged() {
        for good in ["0.2.0", "1.0.0-rc.1"] {
            assert!(version_is_path_safe(good), "{good}");
        }
        for bad in ["", "..\\x", "1/2", "1.0.0+b", "a b"] {
            assert!(!version_is_path_safe(bad), "{bad:?}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn staging_holds_the_file_against_writes_and_removes_it_on_drop() {
        let root = std::env::temp_dir().join(format!("jasonshell-stage-test-{}", random_name()));
        let bytes = vec![7_u8; 100_000];
        let mut staged = StagedInstaller::stage_in(&root, "0.2.0", &bytes).expect("stage");
        let path = staged.path.clone();
        assert_eq!(fs::read(&path).expect("read"), bytes);
        assert!(
            OpenOptions::new().write(true).open(&path).is_err(),
            "a held installer cannot be opened for writing"
        );
        assert!(fs::remove_file(&path).is_err(), "nor deleted");
        staged.check_hash().expect("hash still matches");
        let dir = staged.dir.clone();
        drop(staged);
        assert!(!dir.exists(), "the staging directory is removed on drop");
        let _ = fs::remove_dir_all(root);
    }
}

#[cfg(test)]
#[path = "updater_stage_tests.rs"]
pub(crate) mod stage_tests;
