//! The `audio-peak` feed source: the default render endpoint's master peak level (0.0..=1.0, linear), read from
//! `IAudioMeterInformation` and quantised to 0.01 so silence and jitter never produce frames.
//!
//! Privacy: only one float is ever read. No device name or id is read or logged, nothing is persisted, and audio
//! samples are never captured.
//!
//! A read failure (no default device, device gone, meter unavailable) reports peak 0 and drops the cached meter so
//! the next poll re-resolves the endpoint. Non-Windows builds always report 0.
//!
//! Threading: `poll_changed` runs on the topic's dispatcher thread, which owns the cached COM meter in a
//! thread-local. `reset` runs on another thread, so it only clears the stored value and bumps a generation counter;
//! the dispatcher drops its meter when it sees the new generation.

mod policy;

pub(crate) use policy::POLL_INTERVAL_MS;
use serde::Serialize;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

/// Wire payload of the topic.
#[derive(Clone, Copy, Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct AudioPeakSnapshot {
    pub peak: f32,
}

/// Marker bit pattern (a NaN) for "no value stored yet".
const NONE_BITS: u32 = u32::MAX;

/// Latest quantised peak, as `f32` bits.
static LATEST: AtomicU32 = AtomicU32::new(NONE_BITS);

/// Equal polls since the last change (saturating at `SETTLE_POLLS`).
static REPEATS: AtomicU32 = AtomicU32::new(0);

/// Bumped by `reset`; the dispatcher thread drops its cached meter when its seen value is older.
static GENERATION: AtomicU64 = AtomicU64::new(0);

fn stored() -> Option<f32> {
    match LATEST.load(Ordering::Acquire) {
        NONE_BITS => None,
        bits => Some(f32::from_bits(bits)),
    }
}

/// The stored value (never a second meter read).
pub fn snapshot() -> AudioPeakSnapshot {
    AudioPeakSnapshot {
        peak: stored().unwrap_or(0.0),
    }
}

/// One meter read: quantises, stores and returns true only when the value changed.
///
/// After a change it keeps returning true for `SETTLE_POLLS` equal polls, so a steady level or silence scrolls
/// into the renderer's bar history before the topic goes quiet. A `reset` during the read discards the result.
pub fn poll_changed() -> bool {
    let generation = GENERATION.load(Ordering::Acquire);
    let next = policy::quantize(imp::read_peak(generation));
    if GENERATION.load(Ordering::Acquire) != generation {
        return false;
    }
    let prev = stored();
    let repeats = if policy::changed(prev, next) {
        REPEATS.store(0, Ordering::Release);
        0
    } else {
        REPEATS
            .fetch_add(1, Ordering::AcqRel)
            .min(policy::SETTLE_POLLS)
    };
    LATEST.store(next.to_bits(), Ordering::Release);
    policy::should_notify(prev, next, repeats)
}

/// Last subscriber left: forget the value and release the cached meter.
pub fn reset() {
    GENERATION.fetch_add(1, Ordering::AcqRel);
    LATEST.store(NONE_BITS, Ordering::Release);
    REPEATS.store(0, Ordering::Release);
}

#[cfg(windows)]
mod imp {
    use std::cell::RefCell;
    use std::time::{Duration, Instant};
    use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
    use windows::Win32::Media::Audio::{
        eConsole, eRender, IMMDeviceEnumerator, MMDeviceEnumerator,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
    };

    /// Balances this thread's `CoInitializeEx`; declared after the meter so the meter drops first.
    struct ComGuard(bool);

    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.0 {
                // SAFETY: matches the successful CoInitializeEx in `State::new` on this same thread.
                unsafe { CoUninitialize() };
            }
        }
    }

    struct State {
        meter: Option<IAudioMeterInformation>,
        resolved_at: Option<Instant>,
        generation: u64,
        _com: ComGuard,
    }

    impl State {
        fn new() -> State {
            // SAFETY: balanced by `ComGuard::drop` on this thread when it succeeded; a thread that is already in
            // another apartment mode reports an error and is left alone.
            let initialized = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() };
            State {
                meter: None,
                resolved_at: None,
                generation: 0,
                _com: ComGuard(initialized),
            }
        }

        fn drop_meter(&mut self) {
            self.meter = None;
            self.resolved_at = None;
        }
    }

    thread_local! {
        static STATE: RefCell<State> = RefCell::new(State::new());
    }

    fn resolve() -> Option<IAudioMeterInformation> {
        // SAFETY: plain COM activation on a thread whose apartment `State::new` initialised.
        unsafe {
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
            let device = enumerator.GetDefaultAudioEndpoint(eRender, eConsole).ok()?;
            device
                .Activate::<IAudioMeterInformation>(CLSCTX_ALL, None)
                .ok()
        }
    }

    pub(super) fn read_peak(generation: u64) -> f32 {
        STATE.with(|cell| {
            let mut state = cell.borrow_mut();
            if state.generation != generation {
                state.generation = generation;
                state.drop_meter();
            }
            let stale = state.resolved_at.is_none_or(|at| {
                at.elapsed() >= Duration::from_millis(super::policy::ENDPOINT_REFRESH_MS)
            });
            // Resolve only when stale (or never tried): with no endpoint this retries every ENDPOINT_REFRESH_MS,
            // not every poll. After a device switch the old meter may be read for up to that long (accepted lag).
            if stale {
                state.meter = resolve();
                state.resolved_at = Some(Instant::now());
            }
            let Some(meter) = state.meter.as_ref() else {
                return 0.0;
            };
            // SAFETY: `meter` is a live interface owned by this thread's apartment.
            match unsafe { meter.GetPeakValue() } {
                Ok(peak) => peak,
                Err(_) => {
                    state.drop_meter();
                    0.0
                }
            }
        })
    }
}

#[cfg(not(windows))]
mod imp {
    pub(super) fn read_peak(_generation: u64) -> f32 {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_is_zero_before_any_poll_and_after_reset() {
        reset();
        assert_eq!(snapshot().peak, 0.0);
        reset();
        assert_eq!(snapshot().peak, 0.0);
    }
}
