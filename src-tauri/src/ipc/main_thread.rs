//! Hop to the UI thread from an async command and wait for the result.
//!
//! Window-geometry helpers that hold a runtime-state lock while calling window
//! APIs must run on the main thread (see the lock audit in `ipc`): a worker
//! holding that lock while it waits for the main thread would deadlock against a
//! main-thread command that wants the same lock.
//!
//! The reverse rule matters just as much: a closure running on the main thread
//! must never take a lock that a worker may hold across a window call or another
//! main-thread hop (for example the task gallery native lane).
use super::blocking::run_blocking;
use super::IpcError;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::sync_channel;
use std::sync::Arc;
use std::time::Duration;
use tauri::{AppHandle, Runtime};

/// Upper bound for the UI thread to pick up and finish one hop.
pub const MAIN_HOP_TIMEOUT: Duration = Duration::from_secs(10);

/// A job handed to the UI-thread dispatcher.
pub type MainJob = Box<dyn FnOnce() + Send + 'static>;

pub async fn run_on_main<R, T, F>(
    app: &AppHandle<R>,
    name: &'static str,
    work: F,
) -> Result<T, IpcError>
where
    R: Runtime,
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + 'static,
{
    run_on_main_timeout(app, name, MAIN_HOP_TIMEOUT, work).await
}

/// Like [`run_on_main`] with a caller-chosen wait bound. Used for modal native
/// UI (popup menus) whose closure legitimately runs for as long as the user keeps
/// the menu open.
pub async fn run_on_main_timeout<R, T, F>(
    app: &AppHandle<R>,
    name: &'static str,
    timeout: Duration,
    work: F,
) -> Result<T, IpcError>
where
    R: Runtime,
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + 'static,
{
    let app = app.clone();
    hop_to_main(
        name,
        timeout,
        move |job| {
            app.run_on_main_thread(job)
                .map_err(|error| error.to_string())
        },
        work,
    )
    .await
}

/// Dispatcher-agnostic core of [`run_on_main`]; the dispatcher is the only part
/// that knows about the UI thread, which keeps the hop testable.
///
/// The job and the caller race through one atomic: the job *claims* it
/// (`PENDING -> CLAIMED`) before running, the caller *cancels* it
/// (`PENDING -> CANCELLED`) on timeout. Exactly one side wins. If the caller wins,
/// the job is a no-op when the UI thread finally reaches it, so a caller that was
/// told "timed out" never sees the work happen afterwards. If the job already
/// claimed it, the caller keeps waiting for the result instead of reporting a
/// timeout for work that is in progress.
pub(crate) async fn hop_to_main<T, F, D>(
    name: &'static str,
    timeout: Duration,
    dispatch: D,
    work: F,
) -> Result<T, IpcError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + 'static,
    D: FnOnce(MainJob) -> Result<(), String>,
{
    let (sender, receiver) = sync_channel::<Result<T, String>>(1);
    let claim = Arc::new(AtomicU8::new(CLAIM_PENDING));
    let job_claim = claim.clone();
    dispatch(Box::new(move || {
        if job_claim
            .compare_exchange(
                CLAIM_PENDING,
                CLAIM_CLAIMED,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_err()
        {
            // The caller gave up first. Dropping `work` releases anything it owned.
            drop(work);
            return;
        }
        let outcome = catch_unwind(AssertUnwindSafe(work))
            .unwrap_or_else(|_| Err(format!("{name} panicked on the UI thread")));
        let _ = sender.send(outcome);
    }))
    .map_err(|error| {
        IpcError::unavailable(format!("{name} could not reach the UI thread: {error}"))
    })?;
    // `Hop::TimedOut` carries a bounded-wait expiry so it keeps the `timeout` code.
    enum Hop<T> {
        Done(Result<T, String>),
        TimedOut(String),
    }
    let hop = run_blocking(name, move || match receiver.recv_timeout(timeout) {
        Ok(outcome) => Ok(Hop::Done(outcome)),
        Err(_) => {
            if claim
                .compare_exchange(
                    CLAIM_PENDING,
                    CLAIM_CANCELLED,
                    Ordering::AcqRel,
                    Ordering::Acquire,
                )
                .is_ok()
            {
                return Ok(Hop::TimedOut(format!(
                    "{name} timed out waiting for the UI thread"
                )));
            }
            // The UI thread already started the job: wait for what it is doing.
            Ok(match receiver.recv_timeout(timeout) {
                Ok(outcome) => Hop::Done(outcome),
                Err(_) => Hop::TimedOut(format!("{name} timed out on the UI thread")),
            })
        }
    })
    .await;
    match hop {
        Ok(Hop::Done(outcome)) => outcome.map_err(IpcError::from),
        Ok(Hop::TimedOut(message)) => Err(IpcError::timeout(message)),
        Err(error) => Err(IpcError::from(error)),
    }
}

const CLAIM_PENDING: u8 = 0;
const CLAIM_CLAIMED: u8 = 1;
const CLAIM_CANCELLED: u8 = 2;

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;
    use std::sync::Mutex;

    type Queue = Arc<Mutex<Vec<MainJob>>>;

    fn queue_dispatcher(queue: &Queue) -> impl FnOnce(MainJob) -> Result<(), String> {
        let queue = queue.clone();
        move |job| {
            queue.lock().expect("queue").push(job);
            Ok(())
        }
    }

    fn drain(queue: &Queue) {
        let jobs: Vec<MainJob> = queue.lock().expect("queue").drain(..).collect();
        for job in jobs {
            job();
        }
    }

    #[test]
    fn work_runs_on_the_dispatcher_thread_and_result_flows_back() {
        tauri::async_runtime::block_on(async {
            let queue: Queue = Arc::default();
            let pump = {
                let queue = queue.clone();
                std::thread::spawn(move || {
                    for _ in 0..200 {
                        drain(&queue);
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    std::thread::current().id()
                })
            };
            let ran_on = hop_to_main(
                "t",
                Duration::from_secs(5),
                queue_dispatcher(&queue),
                || Ok(std::thread::current().id()),
            )
            .await
            .expect("hop");
            assert_eq!(ran_on, pump.join().expect("pump"));
            assert_ne!(ran_on, std::thread::current().id());
        });
    }

    #[test]
    fn dispatch_failure_is_reported_without_waiting() {
        tauri::async_runtime::block_on(async {
            let error = hop_to_main::<(), _, _>(
                "t",
                Duration::from_secs(30),
                |_job| Err("event loop closed".to_string()),
                || Ok(()),
            )
            .await
            .expect_err("dispatch failure");
            assert!(error.message.contains("could not reach the UI thread"));
        });
    }

    #[test]
    fn a_panic_on_the_ui_thread_becomes_an_error() {
        tauri::async_runtime::block_on(async {
            let queue: Queue = Arc::default();
            let pump = {
                let queue = queue.clone();
                std::thread::spawn(move || {
                    for _ in 0..200 {
                        drain(&queue);
                        std::thread::sleep(Duration::from_millis(5));
                    }
                })
            };
            let error = hop_to_main::<(), _, _>(
                "boom",
                Duration::from_secs(5),
                queue_dispatcher(&queue),
                || panic!("expected test panic"),
            )
            .await
            .expect_err("panic");
            assert!(error.message.contains("panicked on the UI thread"));
            pump.join().expect("pump");
        });
    }

    #[test]
    fn timed_out_job_is_cancelled_and_does_not_run_late() {
        tauri::async_runtime::block_on(async {
            let queue: Queue = Arc::default();
            let ran = Arc::new(AtomicBool::new(false));
            let dropped = Arc::new(AtomicBool::new(false));
            struct Marker(Arc<AtomicBool>);
            impl Drop for Marker {
                fn drop(&mut self) {
                    self.0.store(true, Ordering::Release);
                }
            }
            let marker = Marker(dropped.clone());
            let ran_in_job = ran.clone();
            let error = hop_to_main::<(), _, _>(
                "slow",
                Duration::from_millis(40),
                queue_dispatcher(&queue),
                move || {
                    let _owned = &marker;
                    ran_in_job.store(true, Ordering::Release);
                    Ok(())
                },
            )
            .await
            .expect_err("timeout");
            assert!(error.message.contains("timed out"));
            // The UI thread finally gets to the job: it must be a no-op.
            drain(&queue);
            assert!(!ran.load(Ordering::Acquire), "late job must not run");
            assert!(dropped.load(Ordering::Acquire), "owned state is released");
        });
    }

    #[test]
    fn a_job_that_already_started_is_awaited_not_reported_as_timed_out() {
        tauri::async_runtime::block_on(async {
            let queue: Queue = Arc::default();
            let pump = {
                let queue = queue.clone();
                std::thread::spawn(move || {
                    // The UI thread picks the job up just before the caller's
                    // timeout and then works for longer than that timeout.
                    std::thread::sleep(Duration::from_millis(30));
                    drain(&queue);
                })
            };
            let value = hop_to_main(
                "slow-but-started",
                Duration::from_millis(100),
                queue_dispatcher(&queue),
                || {
                    std::thread::sleep(Duration::from_millis(130));
                    Ok(5)
                },
            )
            .await;
            pump.join().expect("pump");
            assert_eq!(value, Ok(5), "claimed work is awaited, never half-reported");
        });
    }

    #[test]
    fn reentrant_hop_from_a_ui_job_does_not_deadlock_the_dispatcher() {
        // A UI job that itself spawns another hop must not wait on the UI
        // thread: the outer job only enqueues, the inner one runs on the next
        // pump turn.
        tauri::async_runtime::block_on(async {
            let queue: Queue = Arc::default();
            let pump = {
                let queue = queue.clone();
                std::thread::spawn(move || {
                    for _ in 0..300 {
                        drain(&queue);
                        std::thread::sleep(Duration::from_millis(5));
                    }
                })
            };
            let inner_queue = queue.clone();
            let value = hop_to_main(
                "outer",
                Duration::from_secs(5),
                queue_dispatcher(&queue),
                move || {
                    let handle = tauri::async_runtime::spawn(hop_to_main(
                        "inner",
                        Duration::from_secs(5),
                        queue_dispatcher(&inner_queue),
                        || Ok(7),
                    ));
                    Ok(handle)
                },
            )
            .await
            .expect("outer");
            assert_eq!(value.await.expect("join"), Ok(7));
            pump.join().expect("pump");
        });
    }
}
