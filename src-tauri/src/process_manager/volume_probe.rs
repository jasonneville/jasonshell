//! All volume metadata runs in the same executable before Tauri startup.
use super::{
    native_runtime::{now, RuntimeInner},
    probe_executor::{execute_command, ProbeError},
    system_info::*,
};
use std::{
    process::Command,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use windows::{
    core::PCWSTR,
    Win32::Storage::FileSystem::{
        GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW,
    },
};

pub fn roots() -> Vec<String> {
    let mask = unsafe { GetLogicalDrives() };
    (0..26)
        .filter(|bit| mask & (1 << bit) != 0)
        .map(|bit| format!("{}:\\", (b'A' + bit) as char))
        .collect()
}
fn unavailable(root: String, reason: SampleReason) -> StorageRoot {
    StorageRoot {
        root,
        kind: "unknown".into(),
        filesystem: Sample::unavailable("GetVolumeInformationW", None, reason),
        total_bytes: Sample::unavailable("GetDiskFreeSpaceExW", Some("bytes"), reason),
        total_free_bytes: Sample::unavailable("GetDiskFreeSpaceExW", Some("bytes"), reason),
        caller_available_bytes: Sample::unavailable("GetDiskFreeSpaceExW", Some("bytes"), reason),
    }
}
const DRIVE_FIXED: u32 = 3;
const PROBE_DEADLINE: Duration = Duration::from_millis(1500);

fn drive_type(root: &str) -> u32 {
    let wide: Vec<_> = root.encode_utf16().chain(Some(0)).collect();
    unsafe { GetDriveTypeW(PCWSTR(wide.as_ptr())) }
}
/// RS-18: only `DRIVE_FIXED` volumes are probed on a bounded in-process worker.
/// Removable, mapped, CD-ROM, RAM and unknown types can block on media or the
/// network for longer than any deadline, so they keep the killable helper.
pub(super) fn probes_in_process(root: &str) -> bool {
    valid_probe_root(root) && drive_type(root) == DRIVE_FIXED
}
#[cfg(test)]
pub(super) fn unavailable_for_test(root: &str) -> StorageRoot {
    unavailable(root.into(), SampleReason::QueryFailed)
}
pub fn helper(args: &[String]) -> i32 {
    if args.len() != 2
        || args[0] != "--internal-system-info-volume"
        || !valid_probe_root(&args[1])
        || !roots().contains(&args[1])
    {
        return 2;
    }
    match serde_json::to_string(&probe_root(&args[1])) {
        Ok(json) if json.len() <= 8192 => {
            println!("{json}");
            0
        }
        _ => 1,
    }
}
/// Raw volume metadata for one validated root. Shared by the helper process
/// and the in-process fixed-drive path.
pub(super) fn probe_root(root: &str) -> StorageRoot {
    let wide: Vec<_> = root.encode_utf16().chain(Some(0)).collect();
    let kind = match unsafe { GetDriveTypeW(PCWSTR(wide.as_ptr())) } {
        2 => "removable",
        3 => "fixed",
        4 => "mapped",
        _ => "unknown",
    };
    let mut result = unavailable(root.to_string(), SampleReason::QueryFailed);
    result.kind = kind.into();
    if kind != "unknown" {
        let mut available = 0;
        let mut total = 0;
        let mut free = 0;
        if unsafe {
            GetDiskFreeSpaceExW(
                PCWSTR(wide.as_ptr()),
                Some(&mut available),
                Some(&mut total),
                Some(&mut free),
            )
        }
        .is_ok()
        {
            let sample = |value| {
                safe_number(value)
                    .map(|value| Sample::ready(value, "GetDiskFreeSpaceExW", Some("bytes"), now()))
                    .unwrap_or_else(|| {
                        Sample::unavailable(
                            "GetDiskFreeSpaceExW",
                            Some("bytes"),
                            SampleReason::LimitReached,
                        )
                    })
            };
            // Windows reports caller-visible total capacity here: quotas can
            // reduce it. This is not necessarily the physical volume capacity.
            result.total_bytes = sample(total);
            result.total_free_bytes = sample(free);
            result.caller_available_bytes = sample(available);
        }
        let mut filesystem = [0u16; 64];
        if unsafe {
            GetVolumeInformationW(
                PCWSTR(wide.as_ptr()),
                None,
                None,
                None,
                None,
                Some(&mut filesystem),
            )
        }
        .is_ok()
        {
            let end = filesystem
                .iter()
                .position(|c| *c == 0)
                .unwrap_or(filesystem.len());
            result.filesystem = Sample::ready(
                String::from_utf16_lossy(&filesystem[..end]),
                "GetVolumeInformationW",
                None,
                now(),
            );
        }
    }
    result
}

pub(super) enum InProcessOutcome {
    Published(StorageRoot),
    /// Context retired or superseded; nothing may be published.
    Discarded,
    /// Deadline passed while the probe thread is still inside a syscall.
    TimedOut,
    Failed,
}
/// Runs `probe` on its own thread and waits at most `deadline`.
///
/// Slot accounting: the probe thread, not the waiter, releases the
/// `ProbeBudget` slot, and only when it has really finished (publish decision
/// and release happen under one lock). A probe that overruns therefore keeps
/// its slot claimed (bounded to the 2-slot budget, one per root) instead of
/// reporting capacity it is still consuming. Unlike the helper process, an
/// in-process syscall cannot be killed; this is why only fixed drives use it.
pub(super) fn run_bounded_in_process(
    inner: &Arc<Mutex<RuntimeInner>>,
    work: WorkToken,
    token: ProbeToken,
    deadline: Duration,
    probe: impl FnOnce() -> StorageRoot + Send + 'static,
) -> InProcessOutcome {
    let (tx, rx) = std::sync::mpsc::channel();
    let worker_inner = inner.clone();
    let worker_token = token.clone();
    let spawned = std::thread::Builder::new()
        .name("jasonshell-system-info-volume".into())
        .spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(probe)).ok();
            let publish = worker_inner
                .lock()
                .map(|mut state| {
                    let publish = state.coordinator.owns_work(work)
                        && state
                            .probes
                            .may_publish(&worker_token, work.generation, work.revision);
                    state.probes.reaped(&worker_token);
                    publish
                })
                .unwrap_or(false);
            let _ = tx.send((publish, result));
        });
    if spawned.is_err() {
        if let Ok(mut state) = inner.lock() {
            state.probes.reaped(&token);
        }
        return InProcessOutcome::Failed;
    }
    let started = Instant::now();
    loop {
        let remaining = deadline.saturating_sub(started.elapsed());
        match rx.recv_timeout(remaining.min(Duration::from_millis(25))) {
            Ok((true, Some(root))) => return InProcessOutcome::Published(root),
            Ok((false, _)) => return InProcessOutcome::Discarded,
            Ok((true, None)) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                return InProcessOutcome::Failed
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                let owned = inner
                    .lock()
                    .map(|state| state.coordinator.owns_work(work))
                    .unwrap_or(false);
                if !owned {
                    return InProcessOutcome::Discarded;
                }
                if started.elapsed() >= deadline {
                    return InProcessOutcome::TimedOut;
                }
            }
        }
    }
}
pub fn collect(inner: &Arc<Mutex<RuntimeInner>>, origin: Instant, work: WorkToken) -> Storage {
    let mut output = Vec::new();
    for root in roots().into_iter().take(32) {
        let token = {
            let Ok(mut state) = inner.lock() else {
                break;
            };
            if !state.coordinator.owns_work(work) {
                break;
            }
            state.probes.reserve(
                &root,
                work.generation,
                work.revision,
                origin.elapsed().as_millis() as u64,
            )
        };
        let Some(token) = token else {
            output.push(unavailable(root, SampleReason::LimitReached));
            continue;
        };
        if probes_in_process(&root) {
            let probe_root_name = root.clone();
            match run_bounded_in_process(inner, work, token, PROBE_DEADLINE, move || {
                probe_root(&probe_root_name)
            }) {
                InProcessOutcome::Published(sample) if sample.root == root => output.push(sample),
                InProcessOutcome::Published(_) | InProcessOutcome::Failed => {
                    output.push(unavailable(root, SampleReason::QueryFailed))
                }
                InProcessOutcome::TimedOut => {
                    output.push(unavailable(root, SampleReason::TimedOut))
                }
                InProcessOutcome::Discarded => break,
            }
            continue;
        }
        let result = std::env::current_exe()
            .map_err(|_| ProbeError::Spawn)
            .and_then(|exe| {
                execute_command(
                    Command::new(exe)
                        .arg("--internal-system-info-volume")
                        .arg(&root),
                    || {
                        inner
                            .lock()
                            .map(|state| {
                                !state.coordinator.owns_work(work)
                                    || !state.probes.may_publish(
                                        &token,
                                        work.generation,
                                        work.revision,
                                    )
                            })
                            .unwrap_or(true)
                    },
                    PROBE_DEADLINE,
                    8192,
                )
            });
        // execute_command never returns with a live/unreaped child.
        let publish = inner
            .lock()
            .map(|mut state| {
                let publish = state.coordinator.owns_work(work)
                    && state
                        .probes
                        .may_publish(&token, work.generation, work.revision);
                state.probes.reaped(&token);
                publish
            })
            .unwrap_or(false);
        if !publish {
            break;
        }
        let sample = match result {
            Ok(bytes) => serde_json::from_slice::<StorageRoot>(&bytes)
                .ok()
                .filter(|value| value.root == root)
                .unwrap_or_else(|| unavailable(root.clone(), SampleReason::QueryFailed)),
            Err(ProbeError::TimedOut) => unavailable(root.clone(), SampleReason::TimedOut),
            Err(ProbeError::Cancelled) => break,
            Err(_) => unavailable(root.clone(), SampleReason::QueryFailed),
        };
        output.push(sample);
    }
    Storage {
        state: if output
            .iter()
            .all(|root| matches!(root.total_bytes.state, SampleState::Ready))
        {
            SampleState::Ready
        } else {
            SampleState::Partial
        },
        sampled_at_ms: Some(now()),
        roots: output,
    }
}
