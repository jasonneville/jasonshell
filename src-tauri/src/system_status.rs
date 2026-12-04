//! Source of the `system-status` feed topic: battery, network, CPU, memory and system-drive readings for the
//! top-bar status widgets.
//!
//! Everything here runs on the state-feed topic's dispatcher worker, which exists only while the top bar
//! subscribes (the hub polls every two seconds and nothing else). This module owns no thread and no timer; it
//! keeps the CPU sampler and the diff baseline, and the hub resets both when the last subscriber leaves.
//! Pure mapping from raw readings is in [`mapping`].

mod mapping;

use mapping::round_and_diff;
pub use mapping::SystemStatus;
#[cfg(target_os = "windows")]
use mapping::{
    battery_from_power_status, disk_from_space, network_from_adapters, percent_from_ratio,
    AdapterSample, Network, NetworkState, PowerStatusRaw,
};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// A reading newer than this is reused: a subscriber's snapshot right after a poll tick must not take a second CPU
/// sample over a near-zero interval.
const FRESH_FOR: Duration = Duration::from_millis(1000);

#[derive(Default)]
struct State {
    #[cfg(target_os = "windows")]
    cpu: crate::process_manager::windows_telemetry::LiveCollector,
    /// The last status handed to a subscriber (the diff baseline).
    baseline: Option<SystemStatus>,
    last: Option<(Instant, SystemStatus)>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn state() -> MutexGuard<'static, Option<State>> {
    use crate::sync_ext::LockExt;
    STATE.lock_or_recover()
}

/// The current status for a subscriber; it becomes the poll baseline.
pub fn snapshot() -> Result<SystemStatus, String> {
    let mut guard = state();
    let state = guard.get_or_insert_with(State::default);
    let status = match &state.last {
        Some((at, status)) if at.elapsed() < FRESH_FOR => status.clone(),
        _ => sample(state)?,
    };
    state.baseline = Some(status.clone());
    Ok(status)
}

/// One poll tick: true when the live status differs from the last one handed out (the hub then notifies and
/// the subscriber's snapshot reuses this reading).
pub fn poll_changed() -> bool {
    let mut guard = state();
    let state = guard.get_or_insert_with(State::default);
    match sample(state) {
        Ok(status) => round_and_diff(state.baseline.as_ref(), status).is_some(),
        Err(_) => false,
    }
}

/// The last subscriber left: forget the baseline and the CPU sampler so the next subscriber starts clean.
pub fn reset() {
    *state() = None;
}

fn sample(state: &mut State) -> Result<SystemStatus, String> {
    let status = collect(state)?;
    state.last = Some((Instant::now(), status.clone()));
    Ok(status)
}

#[cfg(not(target_os = "windows"))]
fn collect(_state: &mut State) -> Result<SystemStatus, String> {
    Err("system status is only available on Windows".to_string())
}

#[cfg(target_os = "windows")]
fn collect(state: &mut State) -> Result<SystemStatus, String> {
    // The CPU sampler returns no value for the first sample and on unsupported processor topologies.
    let cpu_percent = state
        .cpu
        .cpu_sample(0)
        .value
        .filter(|percent| percent.is_finite())
        .map(|percent| percent_from_ratio(percent / 100.0));
    Ok(SystemStatus {
        battery: windows_reads::power_status().and_then(battery_from_power_status),
        network: windows_reads::adapters()
            .map(|adapters| network_from_adapters(&adapters))
            .unwrap_or(Network {
                state: NetworkState::Unknown,
                kind: None,
            }),
        cpu_percent,
        memory_percent: windows_reads::memory_percent().ok_or("memory status unavailable")?,
        disk: windows_reads::system_drive_space()
            .and_then(|(root, free, total)| disk_from_space(&root, free, total)),
    })
}

#[cfg(target_os = "windows")]
mod windows_reads {
    use super::{AdapterSample, PowerStatusRaw};
    use windows::{
        core::PCWSTR,
        Win32::{
            NetworkManagement::IpHelper::{
                GetAdaptersAddresses, GAA_FLAG_INCLUDE_GATEWAYS, GAA_FLAG_SKIP_ANYCAST,
                GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST, IP_ADAPTER_ADDRESSES_LH,
            },
            Storage::FileSystem::GetDiskFreeSpaceExW,
            System::{
                Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS},
                SystemInformation::{GetWindowsDirectoryW, GlobalMemoryStatusEx, MEMORYSTATUSEX},
            },
        },
    };

    const ERROR_BUFFER_OVERFLOW: u32 = 111;
    const MAX_ADAPTER_BYTES: u32 = 1024 * 1024;
    const MAX_ADAPTERS: usize = 128;
    const OPER_STATUS_UP: i32 = 1;

    pub(super) fn power_status() -> Option<PowerStatusRaw> {
        let mut status = SYSTEM_POWER_STATUS::default();
        // SAFETY: `status` is a live SYSTEM_POWER_STATUS.
        unsafe { GetSystemPowerStatus(&mut status) }.ok()?;
        Some(PowerStatusRaw {
            ac_line_status: status.ACLineStatus,
            battery_flag: status.BatteryFlag,
            battery_life_percent: status.BatteryLifePercent,
            system_status_flag: status.SystemStatusFlag,
            battery_life_time: status.BatteryLifeTime,
        })
    }

    pub(super) fn memory_percent() -> Option<u8> {
        let mut status = MEMORYSTATUSEX {
            dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        // SAFETY: `status` is a live MEMORYSTATUSEX with dwLength set.
        unsafe { GlobalMemoryStatusEx(&mut status) }.ok()?;
        Some(status.dwMemoryLoad.min(100) as u8)
    }

    /// `(root, caller-available bytes, caller-visible total bytes)` of the drive Windows is installed on.
    pub(super) fn system_drive_space() -> Option<(String, u64, u64)> {
        let mut buffer = [0u16; 260];
        // SAFETY: the buffer is live for the call; the return value bounds what is read back.
        let length = unsafe { GetWindowsDirectoryW(Some(&mut buffer)) } as usize;
        if length < 3 || length > buffer.len() {
            return None;
        }
        let drive = buffer[0];
        let is_letter = u8::try_from(drive).is_ok_and(|c| c.is_ascii_alphabetic());
        if !is_letter || buffer[1] != u16::from(b':') {
            return None;
        }
        let root = [drive, u16::from(b':'), u16::from(b'\\'), 0];
        let (mut available, mut total) = (0u64, 0u64);
        // SAFETY: `root` is NUL terminated and both outputs are live u64s.
        unsafe {
            GetDiskFreeSpaceExW(
                PCWSTR(root.as_ptr()),
                Some(&mut available),
                Some(&mut total),
                None,
            )
        }
        .ok()?;
        let label = format!(
            "{}:\\",
            char::from(u8::try_from(drive).ok()?).to_ascii_uppercase()
        );
        Some((label, available, total))
    }

    /// Every adapter reduced to type, oper status and whether it has a gateway; `None` when the call failed.
    pub(super) fn adapters() -> Option<Vec<AdapterSample>> {
        let mut bytes = 15_000u32;
        let mut buffer = vec![0u64; (bytes as usize).div_ceil(8)];
        let flags = GAA_FLAG_INCLUDE_GATEWAYS
            | GAA_FLAG_SKIP_ANYCAST
            | GAA_FLAG_SKIP_MULTICAST
            | GAA_FLAG_SKIP_DNS_SERVER;
        // SAFETY: `buffer` is u64-aligned for IP_ADAPTER_ADDRESSES_LH and `bytes` is its size in bytes.
        let mut status = unsafe {
            GetAdaptersAddresses(0, flags, None, Some(buffer.as_mut_ptr().cast()), &mut bytes)
        };
        if status == ERROR_BUFFER_OVERFLOW && bytes <= MAX_ADAPTER_BYTES {
            buffer.resize((bytes as usize).div_ceil(8), 0);
            // SAFETY: as above, with the size the first call asked for.
            status = unsafe {
                GetAdaptersAddresses(0, flags, None, Some(buffer.as_mut_ptr().cast()), &mut bytes)
            };
        }
        if status != 0 {
            return None;
        }
        let base = buffer.as_ptr() as usize;
        let end = base + buffer.len() * 8;
        let mut next = buffer.as_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
        let mut adapters = Vec::new();
        for _ in 0..MAX_ADAPTERS {
            let at = next as usize;
            let in_buffer = at >= base
                && at
                    .checked_add(std::mem::size_of::<IP_ADAPTER_ADDRESSES_LH>())
                    .is_some_and(|stop| stop <= end);
            if next.is_null() || !in_buffer {
                break;
            }
            // SAFETY: the pointer is non-null and the whole struct lies inside `buffer`, which the OS filled.
            let adapter = unsafe { &*next };
            adapters.push(AdapterSample {
                if_type: adapter.IfType,
                is_up: adapter.OperStatus.0 == OPER_STATUS_UP,
                has_gateway: !adapter.FirstGatewayAddress.is_null(),
            });
            next = adapter.Next;
        }
        Some(adapters)
    }
}
