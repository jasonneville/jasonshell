//! Std-only scan-churn policy for the taskbar snapshot pipeline (S1).
//!
//! Shared verbatim with `tests/task_windows_scan_policy.rs` (via `#[path]`), so part of its API is
//! exercised only there.
#![allow(dead_code)]

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefreshKind {
    Native,
    Manual,
    PostActivation,
    FirstSubscriber,
    Heartbeat,
}

/// Whether the scan must emit even when the snapshot is unchanged. The heartbeat's own 1 s max-age
/// rule stays in `heartbeat_must_emit`.
pub fn force_emit(kind: RefreshKind) -> bool {
    match kind {
        RefreshKind::Native | RefreshKind::Heartbeat => false,
        RefreshKind::Manual | RefreshKind::PostActivation | RefreshKind::FirstSubscriber => true,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NativeEvent {
    Create,
    Destroy,
    Foreground,
    Minimize,
    NameChange,
}

pub const NATIVE_COALESCE_MS: u64 = 30;
pub const NAMECHANGE_DEBOUNCE_MS: u64 = 150;

/// Trailing debounce for a burst of native events. NAMECHANGE-only (non-empty) => 150 ms.
/// Any non-NAMECHANGE event in the burst, or an empty burst => 30 ms.
pub fn native_burst_delay(burst: &[NativeEvent]) -> Duration {
    let name_only = !burst.is_empty() && burst.iter().all(|e| *e == NativeEvent::NameChange);
    Duration::from_millis(if name_only {
        NAMECHANGE_DEBOUNCE_MS
    } else {
        NATIVE_COALESCE_MS
    })
}

pub const WM_GETICON_REFRESH: Duration = Duration::from_secs(10);

/// Caches the resolved WM_GETICON identity per (hwnd, pid).
pub struct WmGetIconCache<T: Clone> {
    entries: HashMap<isize, (u32, Instant, T)>,
    /// Per-hwnd invalidation counter (absent = 0), bumped by `invalidate_hwnd`.
    generations: HashMap<isize, u64>,
}

impl<T: Clone> Default for WmGetIconCache<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: Clone> WmGetIconCache<T> {
    pub fn new() -> Self {
        Self {
            entries: HashMap::new(),
            generations: HashMap::new(),
        }
    }

    /// Miss/expired/pid-changed => `resolve()` runs once and the value is stored with `now`.
    pub fn get_or_resolve(
        &mut self,
        hwnd: isize,
        pid: u32,
        now: Instant,
        resolve: impl FnOnce() -> T,
    ) -> T {
        if let Some((cached_pid, at, value)) = self.entries.get(&hwnd) {
            if *cached_pid == pid && now.saturating_duration_since(*at) < WM_GETICON_REFRESH {
                return value.clone();
            }
        }
        let value = resolve();
        self.entries.insert(hwnd, (pid, now, value.clone()));
        value
    }

    /// Non-resolving lookup: the cached value when present for this pid and younger than the refresh window.
    /// A miss carries the hwnd's current generation; pass it to `insert` so an invalidate that lands
    /// while the caller resolves outside the lock drops the stale result.
    pub fn get_fresh(&self, hwnd: isize, pid: u32, now: Instant) -> Result<T, u64> {
        match self.entries.get(&hwnd) {
            Some((cached_pid, at, value))
                if *cached_pid == pid
                    && now.saturating_duration_since(*at) < WM_GETICON_REFRESH =>
            {
                Ok(value.clone())
            }
            _ => Err(self.generations.get(&hwnd).copied().unwrap_or(0)),
        }
    }

    /// Stores a value resolved outside the lock; a no-op when the hwnd was invalidated since
    /// `observed_generation` was read (the caller never inserts unresponsive results).
    pub fn insert(
        &mut self,
        hwnd: isize,
        pid: u32,
        now: Instant,
        value: T,
        observed_generation: u64,
    ) {
        if self.generations.get(&hwnd).copied().unwrap_or(0) == observed_generation {
            self.entries.insert(hwnd, (pid, now, value));
        }
    }

    /// NAMECHANGE for this hwnd only.
    pub fn invalidate_hwnd(&mut self, hwnd: isize) {
        self.entries.remove(&hwnd);
        let generation = self.generations.entry(hwnd).or_insert(0);
        *generation = generation.wrapping_add(1);
    }

    /// Hwnds with a tracked invalidation generation (pruned by `retain_hwnds`).
    pub fn tracked_generations(&self) -> usize {
        self.generations.len()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Prune closed windows.
    pub fn retain_hwnds(&mut self, live: &HashSet<isize>) {
        self.entries.retain(|hwnd, _| live.contains(hwnd));
        self.generations.retain(|hwnd, _| live.contains(hwnd));
    }
}
