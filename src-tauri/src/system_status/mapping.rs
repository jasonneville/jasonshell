//! Pure mapping layer of the `system-status` feed topic (top-bar battery / network / CPU / memory / disk
//! widgets). `std` and `serde` only: no Win32, no crate paths, so `tests/system_status_mapping.rs` includes this file
//! by path. `system_status.rs` reads the OS and feeds raw values into these functions.

use serde::Serialize;

/// `SYSTEM_POWER_STATUS` fields with the Win32 meaning and units.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PowerStatusRaw {
    pub ac_line_status: u8,
    pub battery_flag: u8,
    pub battery_life_percent: u8,
    pub system_status_flag: u8,
    pub battery_life_time: u32,
}

const UNKNOWN_U8: u8 = 255;
const FLAG_CHARGING: u8 = 8;
const FLAG_NO_SYSTEM_BATTERY: u8 = 128;
const SAVER_ON: u8 = 1;
const AC_ONLINE: u8 = 1;
const UNKNOWN_LIFETIME: u32 = 0xFFFF_FFFF;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct Battery {
    pub percent: u8,
    pub charging: bool,
    pub on_ac: bool,
    pub saver: bool,
    pub minutes_remaining: Option<u32>,
}

/// `None` when the machine has no system battery or the charge level is unknown or out of range.
pub fn battery_from_power_status(raw: PowerStatusRaw) -> Option<Battery> {
    // 255 means "unknown" and also has the no-battery bit set, so it is checked before any bit test.
    let flag_known = raw.battery_flag != UNKNOWN_U8;
    if flag_known && raw.battery_flag & FLAG_NO_SYSTEM_BATTERY != 0 {
        return None;
    }
    if raw.battery_life_percent > 100 {
        return None;
    }
    Some(Battery {
        percent: raw.battery_life_percent,
        charging: flag_known && raw.battery_flag & FLAG_CHARGING != 0,
        on_ac: raw.ac_line_status == AC_ONLINE,
        saver: raw.system_status_flag & SAVER_ON != 0,
        minutes_remaining: (raw.battery_life_time != UNKNOWN_LIFETIME)
            .then_some(raw.battery_life_time / 60),
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "lowercase")]
pub enum NetworkState {
    Connected,
    Offline,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "lowercase")]
pub enum NetworkKind {
    Ethernet,
    Wifi,
    Cellular,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, specta::Type)]
pub struct Network {
    pub state: NetworkState,
    pub kind: Option<NetworkKind>,
}

/// One network adapter reduced to what the status needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AdapterSample {
    pub if_type: u32,
    pub is_up: bool,
    pub has_gateway: bool,
}

const IF_TYPE_ETHERNET: u32 = 6;
const IF_TYPE_LOOPBACK: u32 = 24;
const IF_TYPE_WIFI: u32 = 71;
const IF_TYPE_TUNNEL: u32 = 131;
const IF_TYPE_WWAN_GSM: u32 = 243;
const IF_TYPE_WWAN_CDMA: u32 = 244;

pub fn kind_of(if_type: u32) -> NetworkKind {
    match if_type {
        IF_TYPE_ETHERNET => NetworkKind::Ethernet,
        IF_TYPE_WIFI => NetworkKind::Wifi,
        IF_TYPE_WWAN_GSM | IF_TYPE_WWAN_CDMA => NetworkKind::Cellular,
        _ => NetworkKind::Other,
    }
}

fn kind_rank(kind: NetworkKind) -> u8 {
    match kind {
        NetworkKind::Ethernet => 0,
        NetworkKind::Wifi => 1,
        NetworkKind::Cellular => 2,
        NetworkKind::Other => 3,
    }
}

/// Connected = an up adapter with a gateway (best transport wins: ethernet > wifi > cellular > other). Up adapters
/// without any gateway leave the state unknown; nothing up is offline. Loopback and tunnel adapters never count.
pub fn network_from_adapters(adapters: &[AdapterSample]) -> Network {
    let mut any_up = false;
    let mut best: Option<NetworkKind> = None;
    for adapter in adapters {
        if !adapter.is_up || matches!(adapter.if_type, IF_TYPE_LOOPBACK | IF_TYPE_TUNNEL) {
            continue;
        }
        any_up = true;
        if adapter.has_gateway {
            let kind = kind_of(adapter.if_type);
            if best.is_none_or(|current| kind_rank(kind) < kind_rank(current)) {
                best = Some(kind);
            }
        }
    }
    match (best, any_up) {
        (Some(kind), _) => Network {
            state: NetworkState::Connected,
            kind: Some(kind),
        },
        (None, true) => Network {
            state: NetworkState::Unknown,
            kind: None,
        },
        (None, false) => Network {
            state: NetworkState::Offline,
            kind: None,
        },
    }
}

/// `ratio` (0.0 to 1.0) as a whole percent, rounded half up and clamped to 0..=100. NaN is 0.
pub fn percent_from_ratio(ratio: f64) -> u8 {
    if ratio.is_nan() {
        return 0;
    }
    (ratio * 100.0).round().clamp(0.0, 100.0) as u8
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct Disk {
    pub root: String,
    pub free_percent: u8,
    #[specta(type = specta_typescript::Number)]
    pub free_bytes: u64,
}

/// `None` for an unreadable volume (zero total). Free above total clamps to 100 percent.
pub fn disk_from_space(root: &str, free_bytes: u64, total_bytes: u64) -> Option<Disk> {
    if total_bytes == 0 {
        return None;
    }
    Some(Disk {
        root: root.to_string(),
        free_percent: percent_from_ratio(free_bytes as f64 / total_bytes as f64),
        free_bytes,
    })
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SystemStatus {
    pub battery: Option<Battery>,
    pub network: Network,
    pub cpu_percent: Option<u8>,
    pub memory_percent: u8,
    pub disk: Option<Disk>,
}

/// `Some(next)` when it differs from the last emitted status (the first sample always differs), else `None`.
/// Values are already whole percents, so sub-percent jitter never reaches this comparison.
pub fn round_and_diff(previous: Option<&SystemStatus>, next: SystemStatus) -> Option<SystemStatus> {
    (previous != Some(&next)).then_some(next)
}
