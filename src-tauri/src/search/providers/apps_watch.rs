//! Start Menu change watcher (SB-09). One `ReadDirectoryChangesW` thread per root calls `on_change`;
//! the app index debounces those calls (`AppIndexDirtyTracker`) and refreshes in the background.

use std::path::PathBuf;
use std::time::Duration;

const WATCH_BACKOFF_BASE_SECS: u64 = 10;
const WATCH_BACKOFF_CAP_SECS: u64 = 300;

/// Retry delay after `consecutive_failures` failures: 10 s, doubling, capped at 300 s. Never gives up
/// and cannot overflow for any count.
pub(super) fn next_watch_backoff(consecutive_failures: u32) -> Duration {
    let doublings = consecutive_failures.saturating_sub(1).min(8);
    let secs = (WATCH_BACKOFF_BASE_SECS << doublings).min(WATCH_BACKOFF_CAP_SECS);
    Duration::from_secs(secs)
}

#[derive(Debug, Default)]
pub(super) struct WatchRetryState {
    consecutive_failures: u32,
}

impl WatchRetryState {
    /// Records a failure and returns how long to wait before retrying.
    pub(super) fn on_failure(&mut self) -> Duration {
        self.consecutive_failures = self.consecutive_failures.saturating_add(1);
        next_watch_backoff(self.consecutive_failures)
    }

    pub(super) fn on_success(&mut self) {
        self.consecutive_failures = 0;
    }

    pub(super) fn consecutive_failures(&self) -> u32 {
        self.consecutive_failures
    }
}

/// Spawns a watcher thread per existing root. Threads live for the process and retry forever with
/// capped backoff; the 20 minute safety TTL covers the gaps.
pub(super) fn start_app_index_watcher(roots: Vec<PathBuf>, on_change: fn()) {
    #[cfg(target_os = "windows")]
    for root in roots.into_iter().filter(|root| root.is_dir()) {
        crate::sync_ext::spawn_named("jasonshell-app-index-watch", move || {
            watch_root(&root, on_change);
        });
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (roots, on_change);
    }
}

#[cfg(target_os = "windows")]
fn watch_root(root: &std::path::Path, on_change: fn()) {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, ReadDirectoryChangesW, FILE_FLAG_BACKUP_SEMANTICS, FILE_LIST_DIRECTORY,
        FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE,
        FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };

    let wide = root
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect::<Vec<u16>>();
    let mut retry = WatchRetryState::default();
    loop {
        // SAFETY: `wide` is NUL-terminated and outlives the call.
        let handle = unsafe {
            CreateFileW(
                PCWSTR(wide.as_ptr()),
                FILE_LIST_DIRECTORY.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS,
                None,
            )
        };
        let Ok(handle) = handle else {
            let delay = retry.on_failure();
            warn_repeated(root, retry.consecutive_failures(), "open");
            std::thread::sleep(delay);
            continue;
        };
        // DWORD-aligned buffer; contents are ignored because any change just marks the index dirty.
        let mut buffer = vec![0_u32; 4_096];
        loop {
            let mut returned = 0_u32;
            // SAFETY: synchronous call; the buffer is valid for `len * 4` bytes for its duration.
            let watched = unsafe {
                ReadDirectoryChangesW(
                    handle,
                    buffer.as_mut_ptr().cast(),
                    (buffer.len() * 4) as u32,
                    true,
                    FILE_NOTIFY_CHANGE_FILE_NAME
                        | FILE_NOTIFY_CHANGE_DIR_NAME
                        | FILE_NOTIFY_CHANGE_LAST_WRITE,
                    Some(&mut returned),
                    None,
                    None,
                )
            };
            if watched.is_err() {
                break;
            }
            retry.on_success();
            // `returned == 0` is a buffer overflow: changes were lost, so it still counts as a change.
            on_change();
        }
        // SAFETY: handle came from the successful CreateFileW above.
        unsafe {
            let _ = CloseHandle(handle);
        }
        let delay = retry.on_failure();
        warn_repeated(root, retry.consecutive_failures(), "read");
        std::thread::sleep(delay);
    }
}

#[cfg(target_os = "windows")]
fn warn_repeated(root: &std::path::Path, failures: u32, stage: &str) {
    if failures >= 3 {
        tracing::warn!(
            "app index watcher {stage} failed {failures} times for {}; retrying with backoff",
            root.display()
        );
    }
}
