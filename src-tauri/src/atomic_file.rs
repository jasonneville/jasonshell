//! Durable atomic replacement of a small JSON store (settings, UI state, pins, popup geometry).
//!
//! The data is written to a sibling temp file and flushed to disk (`File::sync_all`) and closed
//! BEFORE the temp file replaces the target, so a power loss or crash can never leave a target
//! that points at unflushed data. Any failure removes the temp file and reports the original
//! `io::Error` (kind and raw OS error preserved).

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::Path;

/// Steps of one atomic write, injectable so ORDER and each FAILURE can be asserted.
pub(crate) trait AtomicOps {
    /// Create `temp` (truncating a stale one) and write all `bytes`. The implementation keeps the
    /// open handle until `sync_temp`.
    fn write_temp(&mut self, temp: &Path, bytes: &[u8]) -> io::Result<()>;
    /// Flush data to disk (`File::sync_all`) and CLOSE the handle (replace needs it closed).
    fn sync_temp(&mut self) -> io::Result<()>;
    /// Replace `target` with `temp` (write-through on Windows).
    fn replace(&mut self, temp: &Path, target: &Path) -> io::Result<()>;
    /// Best-effort removal of the temp file after a failure. Never errors.
    fn discard_temp(&mut self, temp: &Path);
}

/// temp = `path.with_extension("json.tmp")`. Order write_temp -> sync_temp -> replace. Any step
/// failing calls `discard_temp(temp)` once, stops, and returns the ORIGINAL `io::Error`.
/// `discard_temp` is not called on success.
pub(crate) fn write_atomic_with(
    path: &Path,
    bytes: &[u8],
    ops: &mut impl AtomicOps,
) -> io::Result<()> {
    let temp = path.with_extension("json.tmp");
    let result = ops
        .write_temp(&temp, bytes)
        .and_then(|()| ops.sync_temp())
        .and_then(|()| ops.replace(&temp, path));
    if result.is_err() {
        ops.discard_temp(&temp);
    }
    result
}

/// `write_atomic_with` over the real filesystem.
pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    write_atomic_with(path, bytes, &mut FsOps::default())
}

/// The real filesystem steps. Holds the temp handle between `write_temp` and `sync_temp`.
#[derive(Default)]
struct FsOps {
    temp: Option<File>,
}

impl AtomicOps for FsOps {
    fn write_temp(&mut self, temp: &Path, bytes: &[u8]) -> io::Result<()> {
        let file = match File::create(temp) {
            Ok(file) => file,
            // A crashed earlier write may have left a read-only temp. Clear it once; if that
            // is not possible the original error stands and the live file is untouched.
            Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
                if fs::remove_file(temp).is_err() {
                    return Err(error);
                }
                File::create(temp).map_err(|_| error)?
            }
            Err(error) => return Err(error),
        };
        self.temp.insert(file).write_all(bytes)
    }

    fn sync_temp(&mut self) -> io::Result<()> {
        let file = self
            .temp
            .take()
            .ok_or_else(|| io::Error::other("atomic write temp file is not open"))?;
        // The handle is dropped (closed) when this function returns, success or not.
        file.sync_all()
    }

    fn replace(&mut self, temp: &Path, target: &Path) -> io::Result<()> {
        replace_file(temp, target)
    }

    fn discard_temp(&mut self, temp: &Path) {
        // Close first: an open handle would keep the file from being removed.
        self.temp = None;
        let _ = fs::remove_file(temp);
    }
}

#[cfg(windows)]
fn replace_file(temp: &Path, target: &Path) -> io::Result<()> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION};
    use windows::Win32::Storage::FileSystem::{
        MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
    };

    let source = wide_path(temp)?;
    let destination = wide_path(target)?;
    // SAFETY: `source` and `destination` are NUL-terminated UTF-16 buffers that stay alive for
    // the duration of the call; the flags request an overwrite that is flushed before returning.
    let moved = unsafe {
        MoveFileExW(
            PCWSTR(source.as_ptr()),
            PCWSTR(destination.as_ptr()),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    let Err(error) = moved else {
        return Ok(());
    };
    let error = win32_io_error(&error);
    // A target that another process holds open with delete sharing (an editor, a scanner) can
    // still be replaced with POSIX rename semantics, which is how saves worked before. Try that
    // exactly once; any other failure, or a second failure, reports the original error.
    let retryable = matches!(
        error.raw_os_error(),
        Some(code) if code == ERROR_ACCESS_DENIED.0 as i32 || code == ERROR_SHARING_VIOLATION.0 as i32
    );
    if retryable && fs::rename(temp, target).is_ok() {
        return Ok(());
    }
    Err(error)
}

#[cfg(not(windows))]
fn replace_file(temp: &Path, target: &Path) -> io::Result<()> {
    fs::rename(temp, target)
}

#[cfg(windows)]
fn wide_path(path: &Path) -> io::Result<Vec<u16>> {
    use std::os::windows::ffi::OsStrExt;

    let mut units: Vec<u16> = path.as_os_str().encode_wide().collect();
    if units.contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "path contains a NUL",
        ));
    }
    units.push(0);
    Ok(units)
}

/// A Win32 failure as an `io::Error` with the raw OS error preserved (HRESULT_FROM_WIN32 form).
#[cfg(windows)]
fn win32_io_error(error: &windows::core::Error) -> io::Error {
    let code = error.code().0 as u32;
    if code >> 16 == 0x8007 {
        io::Error::from_raw_os_error((code & 0xffff) as i32)
    } else {
        io::Error::other(error.to_string())
    }
}
