//! UI-thread stall monitor.
//!
//! One background thread posts a tiny `run_on_main_thread` probe about every
//! 500 ms (never more than one outstanding) and records how long the main
//! thread took to run it. Idle cost: one thread parked on a channel timeout and
//! one closure post per tick.

use super::stats::{perf, StallLevel, STALL_ERROR};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Runtime};

pub const PROBE_INTERVAL: Duration = Duration::from_millis(500);

struct Monitor {
    stop: Sender<()>,
    handle: Option<JoinHandle<()>>,
}

static MONITOR: Mutex<Option<Monitor>> = Mutex::new(None);

/// Logs one measured probe latency at the level its classification dictates.
pub fn report_latency(latency: Duration) -> StallLevel {
    let level = perf().stalls.record(latency);
    let latency_ms = latency.as_millis() as u64;
    match level {
        StallLevel::Ok => {}
        StallLevel::Warn => tracing::warn!(latency_ms, "ui thread responded slowly"),
        StallLevel::Error => tracing::error!(latency_ms, "ui thread stalled"),
    }
    level
}

pub fn start<R: Runtime>(app: AppHandle<R>) {
    let Ok(mut slot) = MONITOR.lock() else {
        return;
    };
    if slot.is_some() {
        return;
    }
    let (stop, stop_rx) = mpsc::channel::<()>();
    let handle = std::thread::Builder::new()
        .name("jasonshell-ui-probe".into())
        .spawn(move || run(app, stop_rx))
        .ok();
    if handle.is_some() {
        *slot = Some(Monitor { stop, handle });
    }
}

/// Stops the probe thread without joining: exit must not wait on a blocked UI thread.
pub fn stop() {
    let monitor = MONITOR.try_lock().ok().and_then(|mut slot| slot.take());
    if let Some(monitor) = monitor {
        let _ = monitor.stop.send(());
        drop(monitor.handle);
    }
}

fn run<R: Runtime>(app: AppHandle<R>, stop: mpsc::Receiver<()>) {
    let outstanding = Arc::new(AtomicBool::new(false));
    let mut posted_at = Instant::now();
    let mut error_logged = false;
    loop {
        match stop.recv_timeout(PROBE_INTERVAL) {
            Err(RecvTimeoutError::Timeout) => {}
            Ok(()) | Err(RecvTimeoutError::Disconnected) => return,
        }
        if outstanding.load(Ordering::Acquire) {
            // The previous probe has not run yet: the UI thread is blocked now.
            // Say so once, without waiting for it to recover.
            if !error_logged && posted_at.elapsed() > STALL_ERROR {
                error_logged = true;
                tracing::error!(
                    blocked_ms = posted_at.elapsed().as_millis() as u64,
                    "ui thread still blocked"
                );
            }
            continue;
        }
        error_logged = false;
        outstanding.store(true, Ordering::Release);
        posted_at = Instant::now();
        let started = posted_at;
        let flag = Arc::clone(&outstanding);
        let posted = app.run_on_main_thread(move || {
            report_latency(started.elapsed());
            flag.store(false, Ordering::Release);
        });
        if posted.is_err() {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn report_latency_classifies_and_records_into_global_stats() {
        let before = perf().stalls.snapshot();
        assert_eq!(report_latency(Duration::from_millis(1)), StallLevel::Ok);
        assert_eq!(report_latency(Duration::from_millis(150)), StallLevel::Warn);
        assert_eq!(
            report_latency(Duration::from_millis(2_000)),
            StallLevel::Error
        );
        let after = perf().stalls.snapshot();
        assert_eq!(after.latency.count - before.latency.count, 3);
        assert!(after.warn_count > before.warn_count);
        assert!(after.error_count > before.error_count);
    }

    #[test]
    fn stop_without_start_is_a_noop() {
        stop();
    }
}
