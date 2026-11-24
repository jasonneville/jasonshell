//! Shared flags between the lifecycle worker and the existing polling threads
//! (fullscreen guard, taskbar guard, notification listener).
//!
//! The pollers stay the source of truth; this module only lets the lifecycle
//! layer (a) pause them while the session is locked/disconnected/suspended,
//! (b) wake the fullscreen guard when an `ABN_FULLSCREENAPP` hint arrives, and
//! (c) slow the fullscreen fallback poll down while hints are known to work.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::Duration;

/// Fullscreen fallback period while AppBar callbacks are registered and live.
pub const FULLSCREEN_POLL_WITH_HINTS: Duration = Duration::from_secs(1);
/// Fullscreen period when callback registration failed (the previous behavior).
pub const FULLSCREEN_POLL_WITHOUT_HINTS: Duration = Duration::from_millis(250);

static PAUSED: AtomicBool = AtomicBool::new(false);
static HINTS_LIVE: AtomicBool = AtomicBool::new(false);
static WAKE: (Mutex<u64>, Condvar) = (Mutex::new(0), Condvar::new());

pub fn paused() -> bool {
    PAUSED.load(Ordering::Acquire)
}

pub fn set_paused(paused: bool) {
    PAUSED.store(paused, Ordering::Release);
}

pub fn set_hints_live(live: bool) {
    HINTS_LIVE.store(live, Ordering::Release);
}

pub fn fullscreen_poll_delay() -> Duration {
    poll_delay(HINTS_LIVE.load(Ordering::Acquire))
}

pub fn poll_delay(hints_live: bool) -> Duration {
    if hints_live {
        FULLSCREEN_POLL_WITH_HINTS
    } else {
        FULLSCREEN_POLL_WITHOUT_HINTS
    }
}

/// Wakes the fullscreen guard immediately (hint, resume, or stop request).
pub fn wake_fullscreen() {
    if let Ok(mut generation) = WAKE.0.lock() {
        *generation = generation.wrapping_add(1);
        WAKE.1.notify_all();
    }
}

/// Sleeps up to `delay` or until `wake_fullscreen` is called after the
/// generation the caller last saw. Returns the generation to pass next time.
pub fn wait_fullscreen_wake(last_generation: u64, delay: Duration) -> u64 {
    let Ok(generation) = WAKE.0.lock() else {
        std::thread::sleep(delay);
        return last_generation;
    };
    match WAKE.1.wait_timeout_while(generation, delay, |generation| {
        *generation == last_generation
    }) {
        Ok((generation, _)) => *generation,
        Err(_) => last_generation,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn poll_delay_is_slow_with_hints_and_fast_without() {
        assert_eq!(poll_delay(true), Duration::from_secs(1));
        assert_eq!(poll_delay(false), Duration::from_millis(250));
    }

    #[test]
    fn wake_ends_a_wait_early() {
        let current = WAKE.0.lock().map(|g| *g).unwrap_or(0);
        let waker = std::thread::spawn(|| {
            std::thread::sleep(Duration::from_millis(40));
            wake_fullscreen();
        });
        let begin = Instant::now();
        let next = wait_fullscreen_wake(current, Duration::from_secs(5));
        waker.join().unwrap();
        assert_ne!(next, current);
        assert!(
            begin.elapsed() < Duration::from_secs(2),
            "woken, not timed out"
        );
    }
}
