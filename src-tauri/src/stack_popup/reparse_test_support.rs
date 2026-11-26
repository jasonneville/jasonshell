//! Shared real-filesystem fixtures for the reparse-point tests (WIN-34 / WIN-35).
//!
//! Test-only. Wiring (in `stack_popup.rs`, next to the other test modules):
//! ```ignore
//! #[cfg(all(test, windows))]
//! #[path = "stack_popup/reparse_test_support.rs"]
//! mod reparse_test_support;
//! ```
//!
//! Everything lives in a unique directory under `%TEMP%` (never OneDrive,
//! `%LOCALAPPDATA%\JasonShell` or the Recycle Bin). No admin rights are needed:
//!
//! * junctions come from `mklink /J`;
//! * symlinks are attempted and the caller SKIPS TRUTHFULLY when the process lacks the privilege;
//! * "Data" and "Cloud" reparse points are real NTFS reparse points written with
//!   `FSCTL_SET_REPARSE_POINT` using MICROSOFT tags (0x8000_0013 dedup, 0x8000_001B AppExecLink,
//!   0x9000_001A OneDrive placeholder, ...). Third-party (non-Microsoft) tags are rejected by NTFS
//!   with ERROR_INVALID_REPARSE_DATA (4392) in every layout we tried, so they cannot be used.
//!   With no provider/filter registered, a normal content open of such a FILE fails with
//!   ERROR_CANT_ACCESS_FILE (1920): that is exactly how a dehydrated placeholder behaves when its
//!   provider is gone, and it lets the tests prove "content open errors surface, nothing is lost".
//!   Cloud-tagged DIRECTORIES can still be listed and renamed.
#![allow(dead_code)]

use std::fs::{self, OpenOptions};
use std::io;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub(super) const ATTR_REPARSE_POINT: u32 = 0x0000_0400;
pub(super) const ATTR_DIRECTORY: u32 = 0x0000_0010;

pub(super) const TAG_SYMLINK: u32 = 0xA000_000C;
pub(super) const TAG_MOUNT_POINT: u32 = 0xA000_0003;
pub(super) const TAG_DEDUP: u32 = 0x8000_0013;
pub(super) const TAG_WOF: u32 = 0x8000_0017;
pub(super) const TAG_WCI: u32 = 0x8000_0018;
pub(super) const TAG_APPEXECLINK: u32 = 0x8000_001B;
pub(super) const TAG_CLOUD: u32 = 0x9000_001A;
pub(super) const TAG_CLOUD_7: u32 = 0x9000_701A;

pub(super) const MSG_COPY_REFUSED: &str =
    "Copying symbolic links or reparse points is not supported by Stack Browser yet";
pub(super) const MSG_SYNC_FOLDER: &str = "Moving a OneDrive sync folder is not supported";
pub(super) const MSG_DELETE_REFUSED: &str =
    "Deleting OneDrive or other reparse items is not supported by Stack Browser yet";

/// Unique temp directory, fully removed (reparse points unlinked, never followed) on drop.
pub(super) struct Sandbox {
    pub(super) root: PathBuf,
}

impl Sandbox {
    pub(super) fn new(name: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "jasonshell-reparse-{name}-{}-{nanos}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        fs::create_dir_all(&root).unwrap();
        Self { root }
    }

    pub(super) fn path(&self, relative: &str) -> PathBuf {
        // Backslashes only: `mklink` rejects mixed separators.
        self.root.join(relative.replace('/', "\\"))
    }

    pub(super) fn dir(&self, relative: &str) -> PathBuf {
        let path = self.path(relative);
        fs::create_dir_all(&path).unwrap();
        path
    }

    pub(super) fn file(&self, relative: &str, content: &[u8]) -> PathBuf {
        let path = self.path(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&path, content).unwrap();
        path
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        remove_tree(&self.root);
    }
}

/// Removes `path` without following links or hydrating anything; best effort.
pub(super) fn remove_tree(path: &Path) {
    let Ok(metadata) = fs::symlink_metadata(path) else {
        return;
    };
    if metadata.permissions().readonly() {
        let mut permissions = metadata.permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        let _ = fs::set_permissions(path, permissions);
    }
    let is_dir = metadata.file_attributes() & ATTR_DIRECTORY != 0;
    if !is_dir {
        let _ = fs::remove_file(path);
        return;
    }
    // Junctions and directory symlinks (name surrogates) are unlinked, never traversed.
    if !metadata.file_type().is_symlink() {
        if let Ok(entries) = fs::read_dir(path) {
            for entry in entries.flatten() {
                remove_tree(&entry.path());
            }
        }
    }
    let _ = fs::remove_dir(path);
}

pub(super) fn attributes(path: &Path) -> u32 {
    fs::symlink_metadata(path)
        .unwrap_or_else(|error| panic!("symlink_metadata({path:?}): {error}"))
        .file_attributes()
}

pub(super) fn has_reparse_attribute(path: &Path) -> bool {
    attributes(path) & ATTR_REPARSE_POINT != 0
}

pub(super) fn exists_nofollow(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

/// `mklink /J` (no privilege needed).
pub(super) fn make_junction(link: &Path, target: &Path) -> io::Result<()> {
    let output = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .output()?;
    if output.status.success() && exists_nofollow(link) {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "mklink /J failed: {}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )))
    }
}

/// May fail without Developer Mode / SeCreateSymbolicLinkPrivilege: callers skip truthfully.
pub(super) fn make_dir_symlink(link: &Path, target: &Path) -> io::Result<()> {
    std::os::windows::fs::symlink_dir(target, link)
}

pub(super) fn make_file_symlink(link: &Path, target: &Path) -> io::Result<()> {
    std::os::windows::fs::symlink_file(target, link)
}

/// Writes a bare Microsoft-tag reparse point (empty payload) onto an EXISTING file or directory.
/// Must be called on an existing path; a directory may be non-empty.
pub(super) fn set_reparse_tag(path: &Path, tag: u32) -> io::Result<()> {
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::IO::DeviceIoControl;

    const GENERIC_READ_WRITE: u32 = 0xC000_0000;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const FSCTL_SET_REPARSE_POINT: u32 = 0x0009_00A4;

    let file = OpenOptions::new()
        .access_mode(GENERIC_READ_WRITE)
        .share_mode(0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    // REPARSE_DATA_BUFFER header only: ReparseTag, ReparseDataLength = 0, Reserved = 0.
    let mut buffer = [0u8; 8];
    buffer[..4].copy_from_slice(&tag.to_le_bytes());
    let mut returned = 0u32;
    // SAFETY: `file` owns a valid handle for the whole call; `buffer` is a live 8-byte header and
    // `returned` a live output word. No overlapped I/O.
    unsafe {
        DeviceIoControl(
            HANDLE(file.as_raw_handle()),
            FSCTL_SET_REPARSE_POINT,
            Some(buffer.as_ptr().cast()),
            buffer.len() as u32,
            None,
            0,
            Some(&mut returned as *mut u32),
            None,
        )
    }
    .map_err(|error| io::Error::other(format!("FSCTL_SET_REPARSE_POINT 0x{tag:08X}: {error}")))
}

/// File with `content`, then tagged. Normal content opens of the result fail (see module docs).
pub(super) fn make_tagged_file(path: &Path, content: &[u8], tag: u32) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, content)?;
    set_reparse_tag(path, tag)
}

/// Directory (created if missing, may already hold children), then tagged. Cloud-tagged
/// directories stay listable; other tags may not be.
pub(super) fn make_tagged_dir(path: &Path, tag: u32) -> io::Result<()> {
    fs::create_dir_all(path)?;
    set_reparse_tag(path, tag)
}

/// Unwraps a fixture result, or prints a SKIP line and returns `None` so the caller can return.
pub(super) fn fixture_or_skip(what: &str, result: io::Result<()>) -> Option<()> {
    match result {
        Ok(()) => Some(()),
        Err(error) => {
            eprintln!("SKIP: cannot create {what} fixture on this machine: {error}");
            None
        }
    }
}
