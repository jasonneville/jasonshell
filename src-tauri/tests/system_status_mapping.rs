//! PRD-34 top-bar status widgets: the pure Win32-free mapping layer of the `system-status` feed topic.
//! RED until `src-tauri/src/system_status/mapping.rs` exists.
//!
//! # Seam the production code must provide
//!
//! `src-tauri/src/system_status/mapping.rs` is `std` + `serde` only (no `crate::`, no `windows`), so this test
//! includes it by path like the other pure contracts. `system_status.rs` declares `mod mapping;`, owns the Win32
//! reads (GetSystemPowerStatus, GetAdaptersAddresses, telemetry, volume probe) and feeds raw values to these
//! functions. Required API (all `pub`):
//!
//! * `PowerStatusRaw { ac_line_status: u8, battery_flag: u8, battery_life_percent: u8, system_status_flag: u8,
//!   battery_life_time: u32 }` (the SYSTEM_POWER_STATUS fields, same meaning/units)
//! * `battery_from_power_status(PowerStatusRaw) -> Option<Battery>`
//! * `AdapterSample { if_type: u32, is_up: bool, has_gateway: bool }`
//! * `network_from_adapters(&[AdapterSample]) -> Network`
//! * `percent_from_ratio(f64) -> u8`, `disk_from_space(&str, u64, u64) -> Option<Disk>`
//! * `round_and_diff(Option<&SystemStatus>, SystemStatus) -> Option<SystemStatus>`
//! * `Battery`, `Network`, `NetworkState`, `NetworkKind`, `Disk`, `SystemStatus`: `Debug + Clone + PartialEq +
//!   Serialize`, wire names camelCase / lowercase as the renderer contract says.
#[path = "../src/system_status/mapping.rs"]
mod mapping;

use mapping::*;
use serde_json::json;

const AC_OFFLINE: u8 = 0;
const AC_ONLINE: u8 = 1;
const UNKNOWN: u8 = 255;
const FLAG_CHARGING: u8 = 8;
const FLAG_NO_BATTERY: u8 = 128;
const SAVER_ON: u8 = 1;
const UNKNOWN_LIFETIME: u32 = 0xFFFF_FFFF;

fn raw(ac: u8, flag: u8, percent: u8) -> PowerStatusRaw {
    PowerStatusRaw {
        ac_line_status: ac,
        battery_flag: flag,
        battery_life_percent: percent,
        system_status_flag: 0,
        battery_life_time: UNKNOWN_LIFETIME,
    }
}

// ---------------------------------------------------------------- battery

#[test]
fn a_discharging_battery_reports_percent_and_no_flags() {
    let battery = battery_from_power_status(raw(AC_OFFLINE, 1, 80)).expect("battery present");
    assert_eq!(battery.percent, 80);
    assert!(!battery.charging);
    assert!(!battery.on_ac);
    assert!(!battery.saver);
    assert_eq!(battery.minutes_remaining, None);
}

#[test]
fn desktops_with_no_system_battery_report_none() {
    assert_eq!(
        battery_from_power_status(raw(AC_ONLINE, FLAG_NO_BATTERY, 255)),
        None
    );
    // The flag wins even when a (bogus) percentage accompanies it.
    assert_eq!(
        battery_from_power_status(raw(AC_ONLINE, FLAG_NO_BATTERY, 100)),
        None
    );
}

#[test]
fn unknown_percent_255_is_none_never_a_percentage() {
    assert_eq!(battery_from_power_status(raw(AC_OFFLINE, 1, 255)), None);
}

#[test]
fn an_out_of_range_percent_is_none_not_clamped() {
    assert_eq!(battery_from_power_status(raw(AC_OFFLINE, 1, 101)), None);
    assert_eq!(battery_from_power_status(raw(AC_OFFLINE, 1, 200)), None);
}

#[test]
fn percent_boundaries_zero_and_one_hundred_are_valid() {
    assert_eq!(
        battery_from_power_status(raw(AC_OFFLINE, 4, 0))
            .unwrap()
            .percent,
        0
    );
    assert_eq!(
        battery_from_power_status(raw(AC_ONLINE, 1, 100))
            .unwrap()
            .percent,
        100
    );
}

#[test]
fn flag_unknown_255_is_not_mistaken_for_no_battery_or_charging() {
    // 255 has bit 128 set: it must be read as "unknown", not as "no system battery", and not as charging.
    let battery =
        battery_from_power_status(raw(AC_OFFLINE, UNKNOWN, 50)).expect("percent is known");
    assert_eq!(battery.percent, 50);
    assert!(!battery.charging);
}

#[test]
fn charging_is_bit_8_of_the_battery_flag() {
    let charging = battery_from_power_status(raw(AC_ONLINE, FLAG_CHARGING, 40)).unwrap();
    assert!(charging.charging);
    assert!(charging.on_ac);
    assert!(
        battery_from_power_status(raw(AC_ONLINE, FLAG_CHARGING | 1, 95))
            .unwrap()
            .charging
    );
    let full = battery_from_power_status(raw(AC_ONLINE, 1, 100)).unwrap();
    assert!(full.on_ac && !full.charging);
}

#[test]
fn ac_line_status_maps_0_1_and_unknown_255() {
    assert!(!battery_from_power_status(raw(0, 1, 50)).unwrap().on_ac);
    assert!(battery_from_power_status(raw(1, 1, 50)).unwrap().on_ac);
    assert!(
        !battery_from_power_status(raw(UNKNOWN, 1, 50))
            .unwrap()
            .on_ac,
        "unknown AC status must not claim AC power"
    );
}

#[test]
fn battery_saver_is_bit_1_of_the_system_status_flag() {
    let mut on = raw(AC_OFFLINE, 2, 30);
    on.system_status_flag = SAVER_ON;
    assert!(battery_from_power_status(on).unwrap().saver);
    let mut off = raw(AC_OFFLINE, 2, 30);
    off.system_status_flag = 0;
    assert!(!battery_from_power_status(off).unwrap().saver);
    let mut reserved = raw(AC_OFFLINE, 2, 30);
    reserved.system_status_flag = 0b1111_1110;
    assert!(!battery_from_power_status(reserved).unwrap().saver);
}

#[test]
fn lifetime_is_seconds_converted_to_minutes_and_unknown_is_none() {
    let mut known = raw(AC_OFFLINE, 1, 60);
    known.battery_life_time = 5400;
    assert_eq!(
        battery_from_power_status(known).unwrap().minutes_remaining,
        Some(90)
    );
    let mut unknown = raw(AC_OFFLINE, 1, 60);
    unknown.battery_life_time = UNKNOWN_LIFETIME;
    assert_eq!(
        battery_from_power_status(unknown)
            .unwrap()
            .minutes_remaining,
        None,
        "0xFFFFFFFF is the unknown sentinel, never 71 million minutes"
    );
}

// ---------------------------------------------------------------- network

const ETHERNET: u32 = 6;
const LOOPBACK: u32 = 24;
const WIFI: u32 = 71;
const TUNNEL: u32 = 131;
const WWAN_GSM: u32 = 243;
const WWAN_CDMA: u32 = 244;
const PROXY_VIRTUAL: u32 = 53;

fn adapter(if_type: u32, is_up: bool, has_gateway: bool) -> AdapterSample {
    AdapterSample {
        if_type,
        is_up,
        has_gateway,
    }
}

fn net(adapters: &[AdapterSample]) -> (NetworkState, Option<NetworkKind>) {
    let n = network_from_adapters(adapters);
    (n.state, n.kind)
}

#[test]
fn no_adapters_is_offline_with_no_kind() {
    assert_eq!(net(&[]), (NetworkState::Offline, None));
}

#[test]
fn an_up_adapter_with_a_gateway_is_connected_with_its_kind() {
    for (if_type, kind) in [
        (ETHERNET, NetworkKind::Ethernet),
        (WIFI, NetworkKind::Wifi),
        (WWAN_GSM, NetworkKind::Cellular),
        (WWAN_CDMA, NetworkKind::Cellular),
        (PROXY_VIRTUAL, NetworkKind::Other),
        (999, NetworkKind::Other),
    ] {
        assert_eq!(
            net(&[adapter(if_type, true, true)]),
            (NetworkState::Connected, Some(kind)),
            "if_type {if_type}"
        );
    }
}

#[test]
fn down_adapters_never_count_even_with_a_stale_gateway() {
    assert_eq!(
        net(&[adapter(ETHERNET, false, true), adapter(WIFI, false, true)]),
        (NetworkState::Offline, None)
    );
}

#[test]
fn loopback_and_tunnel_adapters_are_ignored() {
    assert_eq!(
        net(&[adapter(LOOPBACK, true, true), adapter(TUNNEL, true, true)]),
        (NetworkState::Offline, None)
    );
    assert_eq!(
        net(&[adapter(TUNNEL, true, true), adapter(WIFI, true, true)]),
        (NetworkState::Connected, Some(NetworkKind::Wifi)),
        "a VPN tunnel must not hide the real transport"
    );
}

#[test]
fn an_adapter_with_a_gateway_beats_an_up_adapter_without_one() {
    assert_eq!(
        net(&[adapter(WIFI, true, false), adapter(ETHERNET, true, true)]),
        (NetworkState::Connected, Some(NetworkKind::Ethernet))
    );
    assert_eq!(
        net(&[adapter(ETHERNET, true, false), adapter(WIFI, true, true)]),
        (NetworkState::Connected, Some(NetworkKind::Wifi))
    );
}

#[test]
fn up_adapters_without_any_gateway_are_unknown_not_connected() {
    assert_eq!(
        net(&[adapter(ETHERNET, true, false)]),
        (NetworkState::Unknown, None)
    );
}

#[test]
fn several_gateway_adapters_pick_by_kind_priority_not_input_order() {
    let all = [
        adapter(WWAN_GSM, true, true),
        adapter(WIFI, true, true),
        adapter(ETHERNET, true, true),
    ];
    for rotation in 0..all.len() {
        let mut rotated = all.to_vec();
        rotated.rotate_left(rotation);
        assert_eq!(
            net(&rotated),
            (NetworkState::Connected, Some(NetworkKind::Ethernet)),
            "ethernet > wifi > cellular > other, rotation {rotation}"
        );
    }
    assert_eq!(
        net(&[adapter(WWAN_GSM, true, true), adapter(WIFI, true, true)]),
        (NetworkState::Connected, Some(NetworkKind::Wifi))
    );
    assert_eq!(
        net(&[
            adapter(PROXY_VIRTUAL, true, true),
            adapter(WWAN_CDMA, true, true)
        ]),
        (NetworkState::Connected, Some(NetworkKind::Cellular))
    );
}

// ---------------------------------------------------------------- rounding and disk

#[test]
fn percent_from_ratio_rounds_half_up_and_clamps() {
    assert_eq!(percent_from_ratio(0.0), 0);
    assert_eq!(percent_from_ratio(0.124), 12);
    assert_eq!(percent_from_ratio(0.125), 13);
    assert_eq!(percent_from_ratio(0.999), 100);
    assert_eq!(percent_from_ratio(1.0), 100);
    assert_eq!(percent_from_ratio(1.7), 100);
    assert_eq!(percent_from_ratio(-0.5), 0);
    assert_eq!(percent_from_ratio(f64::NAN), 0);
    assert_eq!(percent_from_ratio(f64::INFINITY), 100);
}

#[test]
fn disk_reports_root_verbatim_free_bytes_and_rounded_free_percent() {
    let disk = disk_from_space("C:\\", 25, 100).expect("disk");
    assert_eq!(disk.root, "C:\\");
    assert_eq!(disk.free_percent, 25);
    assert_eq!(disk.free_bytes, 25);
    assert_eq!(disk_from_space("C:\\", 1, 3).unwrap().free_percent, 33);
    assert_eq!(disk_from_space("C:\\", 2, 3).unwrap().free_percent, 67);
    assert_eq!(
        disk_from_space("D:\\", 0, 500).unwrap().free_percent,
        0,
        "a full disk is 0 percent free, still a disk"
    );
}

#[test]
fn disk_with_zero_total_or_impossible_free_is_handled() {
    assert_eq!(disk_from_space("C:\\", 0, 0), None, "unreadable volume");
    assert_eq!(
        disk_from_space("C:\\", 500, 100).unwrap().free_percent,
        100,
        "free above total clamps instead of overflowing u8"
    );
}

#[test]
fn disk_handles_terabyte_sizes_without_overflow() {
    let tb = 1u64 << 40;
    let disk = disk_from_space("C:\\", 3 * tb, 4 * tb).unwrap();
    assert_eq!(disk.free_percent, 75);
    assert_eq!(disk.free_bytes, 3 * tb);
}

// ---------------------------------------------------------------- change detection

fn status() -> SystemStatus {
    SystemStatus {
        battery: battery_from_power_status(raw(AC_OFFLINE, 1, 80)),
        network: network_from_adapters(&[adapter(WIFI, true, true)]),
        cpu_percent: Some(12),
        memory_percent: 63,
        disk: disk_from_space("C:\\", 41, 100),
    }
}

#[test]
fn the_first_sample_always_emits() {
    assert_eq!(round_and_diff(None, status()), Some(status()));
}

#[test]
fn an_identical_sample_is_suppressed() {
    let prev = status();
    assert_eq!(round_and_diff(Some(&prev), status()), None);
}

#[test]
fn subpercent_jitter_that_rounds_to_the_same_values_is_suppressed() {
    let mut prev = status();
    prev.cpu_percent = Some(percent_from_ratio(0.121));
    let mut next = status();
    next.cpu_percent = Some(percent_from_ratio(0.124));
    assert_eq!(round_and_diff(Some(&prev), next), None);
}

#[test]
fn every_field_change_emits_the_new_snapshot() {
    let prev = status();
    let mut cases: Vec<(&str, SystemStatus)> = Vec::new();
    let mut s = status();
    s.battery = battery_from_power_status(raw(AC_OFFLINE, 1, 79));
    cases.push(("battery percent", s));
    let mut s = status();
    s.battery = battery_from_power_status(raw(AC_ONLINE, FLAG_CHARGING, 80));
    cases.push(("battery charging/ac", s));
    let mut s = status();
    s.battery = None;
    cases.push(("battery disappears", s));
    let mut s = status();
    s.network = network_from_adapters(&[]);
    cases.push(("network offline", s));
    let mut s = status();
    s.network = network_from_adapters(&[adapter(ETHERNET, true, true)]);
    cases.push(("network kind", s));
    let mut s = status();
    s.cpu_percent = Some(13);
    cases.push(("cpu", s));
    let mut s = status();
    s.cpu_percent = None;
    cases.push(("cpu unavailable", s));
    let mut s = status();
    s.memory_percent = 64;
    cases.push(("memory", s));
    let mut s = status();
    s.disk = disk_from_space("C:\\", 40, 100);
    cases.push(("disk free percent", s));
    let mut s = status();
    s.disk = None;
    cases.push(("disk unreadable", s));
    for (what, next) in cases {
        assert_eq!(
            round_and_diff(Some(&prev), next.clone()),
            Some(next),
            "{what} must emit"
        );
    }
}

// ---------------------------------------------------------------- wire shape

#[test]
fn serialises_to_the_renderer_contract_with_explicit_nulls() {
    let mut s = status();
    let mut power = raw(AC_ONLINE, FLAG_CHARGING, 55);
    power.system_status_flag = SAVER_ON;
    power.battery_life_time = 3600;
    s.battery = battery_from_power_status(power);
    assert_eq!(
        serde_json::to_value(&s).unwrap(),
        json!({
            "battery": {"percent": 55, "charging": true, "onAc": true, "saver": true, "minutesRemaining": 60},
            "network": {"state": "connected", "kind": "wifi"},
            "cpuPercent": 12,
            "memoryPercent": 63,
            "disk": {"root": "C:\\", "freePercent": 41, "freeBytes": 41}
        })
    );

    let bare = SystemStatus {
        battery: None,
        network: network_from_adapters(&[]),
        cpu_percent: None,
        memory_percent: 0,
        disk: None,
    };
    assert_eq!(
        serde_json::to_value(&bare).unwrap(),
        json!({
            "battery": null,
            "network": {"state": "offline", "kind": null},
            "cpuPercent": null,
            "memoryPercent": 0,
            "disk": null
        }),
        "absent values are explicit nulls, never omitted keys"
    );
    let kinds: Vec<_> = [
        NetworkKind::Ethernet,
        NetworkKind::Wifi,
        NetworkKind::Cellular,
        NetworkKind::Other,
    ]
    .iter()
    .map(|k| serde_json::to_value(k).unwrap())
    .collect();
    assert_eq!(
        kinds,
        vec![
            json!("ethernet"),
            json!("wifi"),
            json!("cellular"),
            json!("other")
        ]
    );
    assert_eq!(
        serde_json::to_value(NetworkState::Unknown).unwrap(),
        json!("unknown")
    );
}

#[test]
fn the_serialised_status_fits_the_8_kib_topic_cap_with_room_to_spare() {
    let bytes = serde_json::to_vec(&status()).unwrap().len();
    assert!(bytes < 1024, "status frame is {bytes} bytes");
}
