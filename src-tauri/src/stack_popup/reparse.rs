//! Reparse-point classification for Stack Browser file operations (WIN-34).
//!
//! Only NAME SURROGATE reparse points (junctions, symbolic links, mount points) are "links" that
//! Stack Browser refuses to copy or follow. Cloud placeholders (OneDrive and other sync-engine
//! tags `0x9000_X01A`) and other data reparse points (deduplication, AppExecLink, WOF, ...) are
//! ordinary items. Classification is by tag, read from a handle opened WITHOUT following links and
//! WITHOUT content access, so it never hydrates a placeholder.

use std::io;
use std::path::{Path, PathBuf};

const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;
const TAG_NAME_SURROGATE_BIT: u32 = 0x2000_0000;
/// Cloud files tag (`IO_REPARSE_TAG_CLOUD`) with the 16 per-provider variant values masked out.
const TAG_CLOUD_MASKED: u32 = 0x9000_001A;
const TAG_CLOUD_MASK: u32 = 0xFFFF_0FFF;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ReparseKind {
    /// Not a reparse point.
    None,
    /// Junction, symbolic link or mount point: a link to another name.
    NameSurrogate,
    /// Cloud sync placeholder (OneDrive and other sync engines).
    Cloud,
    /// Any other reparse point (deduplication, AppExecLink, WOF, ...).
    Data,
}

/// Pure. No REPARSE_POINT attribute -> `None` (tag ignored); name-surrogate bit ->
/// `NameSurrogate` (checked first); cloud tag family -> `Cloud`; anything else -> `Data`.
pub(super) fn classify_reparse(attributes: u32, tag: u32) -> ReparseKind {
    if attributes & FILE_ATTRIBUTE_REPARSE_POINT == 0 {
        ReparseKind::None
    } else if tag & TAG_NAME_SURROGATE_BIT != 0 {
        ReparseKind::NameSurrogate
    } else if tag & TAG_CLOUD_MASK == TAG_CLOUD_MASKED {
        ReparseKind::Cloud
    } else {
        ReparseKind::Data
    }
}

/// Reads attributes and reparse tag from an open handle (`FileAttributeTagInfo`). The handle must
/// have been opened without following links, or it describes the link target instead.
#[cfg(windows)]
pub(super) fn reparse_kind_of_handle(file: &std::fs::File) -> io::Result<ReparseKind> {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Storage::FileSystem::{
        FileAttributeTagInfo, GetFileInformationByHandleEx, FILE_ATTRIBUTE_TAG_INFO,
    };

    let mut info = FILE_ATTRIBUTE_TAG_INFO::default();
    // SAFETY: `file` owns a valid handle for the whole call and `info` is a writable record of
    // exactly the size passed, matching the `FileAttributeTagInfo` layout.
    let queried = unsafe {
        GetFileInformationByHandleEx(
            HANDLE(file.as_raw_handle()),
            FileAttributeTagInfo,
            (&mut info as *mut FILE_ATTRIBUTE_TAG_INFO).cast(),
            std::mem::size_of::<FILE_ATTRIBUTE_TAG_INFO>() as u32,
        )
    };
    match queried {
        Ok(()) => Ok(classify_reparse(info.FileAttributes, info.ReparseTag)),
        Err(error) => {
            let error = win32_io_error(&error);
            // Filesystems without reparse support reject the tag query. That is only "not a
            // reparse point" when the attributes read from the SAME handle carry no reparse bit;
            // a reparse bit with an unreadable tag (or unreadable attributes) fails closed.
            if tag_query_unsupported(&error) {
                use std::os::windows::fs::MetadataExt;
                if let Ok(metadata) = file.metadata() {
                    if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0 {
                        return Ok(ReparseKind::None);
                    }
                }
            }
            Err(error)
        }
    }
}

/// ERROR_INVALID_FUNCTION (1), ERROR_NOT_SUPPORTED (50), ERROR_INVALID_PARAMETER (87).
#[cfg(windows)]
fn tag_query_unsupported(error: &io::Error) -> bool {
    matches!(error.raw_os_error(), Some(1 | 50 | 87))
}

/// Opens `path` attribute-only with `FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS`
/// (never file content, so it never hydrates) and classifies it. A missing path is `NotFound`.
#[cfg(windows)]
pub(super) fn reparse_kind_of_path(path: &Path) -> io::Result<ReparseKind> {
    use std::os::windows::fs::OpenOptionsExt;

    const FILE_READ_ATTRIBUTES: u32 = 0x0000_0080;
    const FILE_SHARE_ALL: u32 = 0x0000_0007;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;

    let file = std::fs::OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .share_mode(FILE_SHARE_ALL)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    reparse_kind_of_handle(&file)
}

/// Reparse points are a Windows concept; elsewhere nothing is ever a reparse point.
#[cfg(not(windows))]
pub(super) fn reparse_kind_of_path(_path: &Path) -> io::Result<ReparseKind> {
    Ok(ReparseKind::None)
}

#[cfg(windows)]
fn win32_io_error(error: &windows::core::Error) -> io::Error {
    let code = error.code().0 as u32;
    if code >> 16 == 0x8007 {
        io::Error::from_raw_os_error((code & 0xffff) as i32)
    } else {
        io::Error::other(error.to_string())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MoveMethod {
    Rename,
    CopyDelete,
}

/// Refusal text for a move of the sync root folder itself.
pub(super) const SYNC_FOLDER_MOVE_REFUSED: &str = "Moving a OneDrive sync folder is not supported";

/// Move routing, decided BEFORE any rename. `destination_parent` is `target.parent()`.
/// A plain folder inside a sync root may already hold cloud children, so the enclosing root is the
/// TOPMOST cloud ancestor-or-self on the whole chain (plain gaps allowed).
///  * source is not enclosed by a sync root          -> `Rename` (nothing can be stranded)
///  * source IS that topmost root                    -> `Err` (a sync folder is never moved)
///  * same root as the destination parent            -> `Rename`
///  * different root (none or another): a plain non-directory source is fully local -> `Rename`;
///    any directory or cloud/data item -> `CopyDelete` (copy, verify, delete; a rename would
///    strand cloud placeholders outside their sync root, like a cross-volume move)
///  * any classifier error, source chain or destination -> `Err` (fail closed)
pub(super) fn plan_move_method(
    source: &Path,
    destination_parent: &Path,
    kind_of: impl Fn(&Path) -> io::Result<ReparseKind>,
) -> Result<MoveMethod, String> {
    let inspect_error =
        |error: io::Error| format!("Failed to inspect stack item before move: {error}");
    let Some(source_root) = enclosing_sync_root(source, &kind_of).map_err(inspect_error)? else {
        return Ok(MoveMethod::Rename);
    };
    if source_root == source {
        return Err(SYNC_FOLDER_MOVE_REFUSED.to_string());
    }
    let destination_root =
        enclosing_sync_root(destination_parent, &kind_of).map_err(inspect_error)?;
    if destination_root.as_deref() == Some(source_root.as_path()) {
        return Ok(MoveMethod::Rename);
    }
    // Different root. A plain regular file holds no placeholder and may leave; anything else
    // (cloud/data item, any directory, unreadable metadata) is copied, verified, then deleted.
    let plain_file = kind_of(source).map_err(inspect_error)? == ReparseKind::None
        && std::fs::symlink_metadata(source)
            .map(|metadata| !metadata.is_dir())
            .unwrap_or(false);
    Ok(if plain_file {
        MoveMethod::Rename
    } else {
        MoveMethod::CopyDelete
    })
}

/// Topmost cloud ancestor-or-self of `path` over the WHOLE chain: plain folders between cloud
/// ancestors do not end it. `None` when nothing on the chain is cloud. Any classifier error aborts
/// with that error (fail closed: unknown never counts as "not cloud").
pub(super) fn enclosing_sync_root(
    path: &Path,
    kind_of: impl Fn(&Path) -> io::Result<ReparseKind>,
) -> io::Result<Option<PathBuf>> {
    let mut root = None;
    for candidate in path.ancestors() {
        if kind_of(candidate)? == ReparseKind::Cloud {
            root = Some(candidate.to_path_buf());
        }
    }
    Ok(root)
}
