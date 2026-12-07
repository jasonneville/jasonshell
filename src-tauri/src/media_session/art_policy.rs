//! Pure policy of the media feed's visuals: the per-track art cache (key change, failure throttle, bounded retry
//! arming) and the exe-name rule for app ids. `std` only (no Win32, no `crate::`), so it is testable by path.
//!
//! The clock is injected (`now` parameters) and the thumbnail reader is a closure, so the decision logic runs
//! without WinRT. Nothing here polls: [`ArtCache::retry_in`] only reports a wait while a failed read is
//! outstanding and attempts remain, and the worker turns that into one `recv_timeout`.

use std::time::{Duration, Instant};

/// A track whose art read failed is not read again sooner than this, and the worker re-arms a refresh for then.
pub const ART_RETRY: Duration = Duration::from_secs(2);
/// Reads per track key (the first plus retries). After this many failures the track stays without art.
pub const MAX_ART_ATTEMPTS: u32 = 3;

/// Art of the current track only. `T` is whatever the caller caches (PNG, palette, icon reference).
#[derive(Debug)]
pub struct ArtCache<T> {
    key: Option<u64>,
    entry: Option<T>,
    attempts: u32,
    last_failed: Option<Instant>,
    armed_at: Option<Instant>,
}

impl<T> Default for ArtCache<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> ArtCache<T> {
    pub const fn new() -> Self {
        Self {
            key: None,
            entry: None,
            attempts: 0,
            last_failed: None,
            armed_at: None,
        }
    }

    /// Forgets everything (no session, or the worker ends).
    pub fn reset(&mut self) {
        *self = Self::new();
    }

    /// The art for track `key`. A different key resets the cache first. `read` runs only when the track has no
    /// art yet, attempts remain and the last failure is at least [`ART_RETRY`] old; a failure counts an attempt
    /// and arms a retry (until [`MAX_ART_ATTEMPTS`]). A throttled call keeps the retry armed for the end of the
    /// throttle, so a late thumbnail is never dropped.
    pub fn resolve(
        &mut self,
        key: u64,
        now: Instant,
        read: impl FnOnce() -> Option<T>,
    ) -> Option<&mut T> {
        if self.key != Some(key) {
            self.reset();
            self.key = Some(key);
        }
        if self.entry.is_none() && self.attempts < MAX_ART_ATTEMPTS {
            let due = self
                .last_failed
                .is_none_or(|failed| now.saturating_duration_since(failed) >= ART_RETRY);
            if due {
                match read() {
                    Some(entry) => {
                        self.entry = Some(entry);
                        self.armed_at = None;
                    }
                    None => {
                        self.attempts += 1;
                        self.last_failed = Some(now);
                        self.armed_at = (self.attempts < MAX_ART_ATTEMPTS).then(|| now + ART_RETRY);
                    }
                }
            } else if let Some(failed) = self.last_failed {
                self.armed_at = Some(failed + ART_RETRY);
            }
        }
        self.entry.as_mut()
    }

    /// How long until the armed retry is due (zero once due); `None` when nothing is outstanding.
    pub fn retry_in(&self, now: Instant) -> Option<Duration> {
        self.armed_at.map(|due| due.saturating_duration_since(now))
    }

    /// Clears the armed retry (the worker took it). A refresh that still has no art re-arms it through
    /// [`ArtCache::resolve`] while attempts remain, so a refresh that never reaches `resolve` cannot spin.
    pub fn disarm(&mut self) {
        self.armed_at = None;
    }

    #[allow(dead_code)] // observation accessor for tests
    pub fn has_entry(&self) -> bool {
        self.entry.is_some()
    }

    /// Failed (or skipped) reads counted for the current key.
    #[allow(dead_code)] // observation accessor for tests
    pub fn attempts(&self) -> u32 {
        self.attempts
    }
}

/// `name.exe`: an unpackaged app's own exe name. Rejects path separators, `!` (packaged ids), braces (GUID
/// prefixed ids) and `:`; the extension match is case-insensitive and never splits a code point.
pub fn is_bare_exe_name(app_id: &str) -> bool {
    let len = app_id.len();
    len > 4
        && app_id.is_char_boundary(len - 4)
        && app_id[len - 4..].eq_ignore_ascii_case(".exe")
        && !app_id.contains(['\\', '/', '!', '{', '}', ':'])
}
