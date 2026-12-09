//! Network hover card: the pure Win32-free mapping layer behind the top-bar-only `get_network_details` command.
//! RED until `src-tauri/src/system_status/network_details.rs` exists.
//!
//! # Seam the production code must provide (pinned by this file; implement EXACTLY these names/signatures)
//!
//! `src-tauri/src/system_status/network_details.rs` is `std` + `serde` + `specta` only (no `windows`, no
//! `crate::`). It may reach the feed types ONLY through `super::mapping::{AdapterSample, NetworkKind}` (this test
//! mounts both files under one inline `system_status` module so `super::mapping` resolves). `system_status.rs`
//! declares `mod network_details;`, owns the Win32 reads and feeds raw values to these functions.
//! `mapping.rs` stays unchanged except that `kind_of` may become `pub` if the Win32 layer needs it.
//!
//! Wire types (all `Clone + Debug + PartialEq + Serialize + specta::Type`, `#[serde(rename_all = "camelCase")]`
//! unless noted, explicit `null` for every `None`, never `skip_serializing_if`):
//! * `NetworkConnectivity` (lowercase): `Internet | Constrained | Local | None | Unknown`
//! * `AdapterPresence` (lowercase): `Connected | Disconnected | Absent`
//! * `WifiBand`: `Ghz2_4` -> "2.4 GHz", `Ghz5` -> "5 GHz", `Ghz6` -> "6 GHz" (explicit `#[serde(rename = "...")]`)
//! * `WifiDetails { ssid: Option<String>, signal_quality: Option<u8>, band: Option<WifiBand>, channel: Option<u32>,
//!   standard: Option<String>, security: Option<String> }`
//! * `AdapterDetails { kind: NetworkKind, name: String, description: String, link_speed_bps: Option<u64>,
//!   ipv4: Option<String>, ipv6: Option<String>, gateway: Option<String>, dns: Vec<String>,
//!   wifi: Option<WifiDetails> }`  (`link_speed_bps` serialises as a JSON number, like `Disk.free_bytes`)
//! * `NetworkDetails { connectivity: NetworkConnectivity, metered: Option<bool>, primary: Option<AdapterDetails>,
//!   wifi: AdapterPresence, ethernet: AdapterPresence }`
//!
//! Pure functions (all `pub`):
//! * `connectivity_from_hint(level: i32) -> NetworkConnectivity`   NL_NETWORK_CONNECTIVITY_LEVEL_HINT raw value
//! * `metered_from_cost_hint(cost: i32) -> Option<bool>`           NL_NETWORK_CONNECTIVITY_COST_HINT raw value
//! * `presence_for_kind(&[AdapterSample], NetworkKind) -> AdapterPresence`
//! * `pick_primary(&[AdapterSample]) -> Option<usize>`             index of the adapter the feed would call primary
//! * `link_speed_bps(transmit: u64, receive: u64) -> Option<u64>`
//! * `format_ipv4(std::net::Ipv4Addr, prefix_len: u8) -> String`   "a.b.c.d/prefix"
//! * `is_link_local_v6(&std::net::Ipv6Addr) -> bool`               fe80::/10
//! * `pick_ipv6(&[std::net::Ipv6Addr]) -> Option<String>`          first non-link-local, no prefix
//! * `pick_gateway(&[std::net::IpAddr]) -> Option<String>`         IPv4 preferred
//! * `pick_dns(&[std::net::IpAddr]) -> Vec<String>`                max 4, IPv4 first, order kept within a family
//! * `band_from_center_khz(khz: u32) -> Option<WifiBand>`
//! * `band_from_channel` is RETIRED: a channel number cannot tell 5 GHz from 6 GHz, so production labels the band only
//!   from the associated BSS centre frequency (`WlanGetNetworkBssList`, matched on the associated BSSID); no frequency -> `band` null
//!   (the channel is still shown). The fn must be deleted and `system_status.rs` must not call it (pinned below).
//! * `standard_from_phy(phy: i32) -> Option<&'static str>`         DOT11_PHY_TYPE raw value
//! * `security_from_auth(auth: i32) -> Option<&'static str>`       DOT11_AUTH_ALGORITHM raw value
//! * `signal_quality_from_raw(raw: u32) -> Option<u8>`             0..=100 else None
//! * `ssid_from_bytes(&[u8]) -> Option<String>`                    first 32 bytes, lossy UTF-8, empty -> None
//! * `bound_text(&str, max_chars: usize) -> String`, `pub const MAX_TEXT_CHARS: usize = 256`
#![allow(dead_code)]

// Inline wrapper: `#[path]` inside an inline module resolves under `tests/system_status/`, hence the `../../`.
mod system_status {
    #[path = "../../src/system_status/mapping.rs"]
    pub mod mapping;
    #[path = "../../src/system_status/network_details.rs"]
    pub mod network_details;
}

use serde_json::json;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use system_status::mapping::{network_from_adapters, AdapterSample, NetworkKind};
use system_status::network_details::*;

const ETHERNET: u32 = 6;
const LOOPBACK: u32 = 24;
const WIFI: u32 = 71;
const TUNNEL: u32 = 131;
const WWAN_GSM: u32 = 243;
const OTHER: u32 = 53;

fn sample(if_type: u32, is_up: bool, has_gateway: bool) -> AdapterSample {
    AdapterSample {
        if_type,
        is_up,
        has_gateway,
    }
}

fn v4(a: u8, b: u8, c: u8, d: u8) -> IpAddr {
    IpAddr::V4(Ipv4Addr::new(a, b, c, d))
}

fn v6(text: &str) -> IpAddr {
    IpAddr::V6(text.parse().unwrap())
}

#[test]
fn connectivity_hint_maps_every_documented_level_and_unknown_values() {
    // NL_NETWORK_CONNECTIVITY_LEVEL_HINT: Unknown 0, None 1, LocalAccess 2, InternetAccess 3, Constrained 4, Hidden 5.
    assert_eq!(connectivity_from_hint(0), NetworkConnectivity::Unknown);
    assert_eq!(connectivity_from_hint(1), NetworkConnectivity::None);
    assert_eq!(connectivity_from_hint(2), NetworkConnectivity::Local);
    assert_eq!(connectivity_from_hint(3), NetworkConnectivity::Internet);
    assert_eq!(connectivity_from_hint(4), NetworkConnectivity::Constrained);
    assert_eq!(
        connectivity_from_hint(5),
        NetworkConnectivity::Unknown,
        "Hidden"
    );
    assert_eq!(connectivity_from_hint(-1), NetworkConnectivity::Unknown);
    assert_eq!(connectivity_from_hint(99), NetworkConnectivity::Unknown);
}

#[test]
fn cost_hint_maps_fixed_and_variable_to_metered_unrestricted_to_not_and_unknown_to_none() {
    // NL_NETWORK_CONNECTIVITY_COST_HINT: Unknown 0, Unrestricted 1, Fixed 2, Variable 3.
    assert_eq!(metered_from_cost_hint(0), None);
    assert_eq!(metered_from_cost_hint(1), Some(false));
    assert_eq!(metered_from_cost_hint(2), Some(true));
    assert_eq!(metered_from_cost_hint(3), Some(true));
    assert_eq!(metered_from_cost_hint(-1), None);
    assert_eq!(metered_from_cost_hint(42), None);
}

#[test]
fn presence_connected_needs_an_up_adapter_with_gateway_of_that_kind() {
    let adapters = [sample(WIFI, true, true), sample(ETHERNET, true, false)];
    assert_eq!(
        presence_for_kind(&adapters, NetworkKind::Wifi),
        AdapterPresence::Connected
    );
    assert_eq!(
        presence_for_kind(&adapters, NetworkKind::Ethernet),
        AdapterPresence::Disconnected,
        "up without a gateway is present but not connected"
    );
}

#[test]
fn presence_down_adapter_is_disconnected_and_missing_kind_is_absent() {
    let adapters = [sample(WIFI, false, false)];
    assert_eq!(
        presence_for_kind(&adapters, NetworkKind::Wifi),
        AdapterPresence::Disconnected
    );
    assert_eq!(
        presence_for_kind(&adapters, NetworkKind::Ethernet),
        AdapterPresence::Absent
    );
    assert_eq!(
        presence_for_kind(&[], NetworkKind::Wifi),
        AdapterPresence::Absent
    );
}

#[test]
fn presence_any_connected_adapter_of_the_kind_wins_over_a_down_sibling() {
    let adapters = [sample(ETHERNET, false, false), sample(ETHERNET, true, true)];
    assert_eq!(
        presence_for_kind(&adapters, NetworkKind::Ethernet),
        AdapterPresence::Connected
    );
}

#[test]
fn presence_ignores_loopback_and_tunnel_adapters() {
    let adapters = [sample(LOOPBACK, true, true), sample(TUNNEL, true, true)];
    assert_eq!(
        presence_for_kind(&adapters, NetworkKind::Wifi),
        AdapterPresence::Absent
    );
    assert_eq!(
        presence_for_kind(&adapters, NetworkKind::Ethernet),
        AdapterPresence::Absent
    );
}

#[test]
fn primary_pick_follows_ethernet_then_wifi_then_cellular_then_other() {
    let adapters = [
        sample(OTHER, true, true),
        sample(WWAN_GSM, true, true),
        sample(WIFI, true, true),
        sample(ETHERNET, true, true),
    ];
    assert_eq!(pick_primary(&adapters), Some(3));
    assert_eq!(
        pick_primary(&adapters[..3]),
        Some(2),
        "wifi beats cellular and other"
    );
    assert_eq!(
        pick_primary(&adapters[..2]),
        Some(1),
        "cellular beats other"
    );
    assert_eq!(pick_primary(&adapters[..1]), Some(0));
}

#[test]
fn primary_pick_needs_up_and_gateway_and_skips_loopback_and_tunnel() {
    assert_eq!(pick_primary(&[]), None);
    assert_eq!(
        pick_primary(&[sample(ETHERNET, true, false)]),
        None,
        "no gateway"
    );
    assert_eq!(pick_primary(&[sample(ETHERNET, false, true)]), None, "down");
    assert_eq!(
        pick_primary(&[sample(LOOPBACK, true, true), sample(TUNNEL, true, true)]),
        None
    );
    assert_eq!(
        pick_primary(&[sample(ETHERNET, false, true), sample(WIFI, true, true)]),
        Some(1)
    );
}

#[test]
fn primary_pick_ties_keep_the_first_adapter() {
    let adapters = [sample(WIFI, true, true), sample(WIFI, true, true)];
    assert_eq!(pick_primary(&adapters), Some(0));
}

#[test]
fn primary_pick_always_agrees_with_the_feed_ranking() {
    let kinds = [ETHERNET, WIFI, WWAN_GSM, OTHER, LOOPBACK, TUNNEL];
    let mut cases: Vec<Vec<AdapterSample>> = Vec::new();
    for &first in &kinds {
        for &second in &kinds {
            for bits in 0u8..16 {
                cases.push(vec![
                    sample(first, bits & 1 != 0, bits & 2 != 0),
                    sample(second, bits & 4 != 0, bits & 8 != 0),
                ]);
            }
        }
    }
    for adapters in cases {
        let feed = network_from_adapters(&adapters);
        let picked = pick_primary(&adapters);
        match feed.kind {
            Some(kind) => {
                let index = picked.unwrap_or_else(|| {
                    panic!("feed says {kind:?} but no primary for {adapters:?}")
                });
                let chosen = adapters[index];
                assert!(chosen.is_up && chosen.has_gateway, "{adapters:?}");
                let chosen_kind = match chosen.if_type {
                    ETHERNET => NetworkKind::Ethernet,
                    WIFI => NetworkKind::Wifi,
                    WWAN_GSM => NetworkKind::Cellular,
                    _ => NetworkKind::Other,
                };
                assert_eq!(chosen_kind, kind, "{adapters:?}");
            }
            None => assert_eq!(picked, None, "{adapters:?}"),
        }
    }
}

#[test]
fn link_speed_takes_the_faster_direction() {
    assert_eq!(link_speed_bps(866_000_000, 780_000_000), Some(866_000_000));
    assert_eq!(
        link_speed_bps(100_000_000, 1_000_000_000),
        Some(1_000_000_000)
    );
}

#[test]
fn link_speed_treats_zero_and_the_unknown_sentinel_as_missing() {
    assert_eq!(link_speed_bps(0, 0), None);
    assert_eq!(link_speed_bps(u64::MAX, u64::MAX), None);
    assert_eq!(link_speed_bps(0, 54_000_000), Some(54_000_000));
    assert_eq!(
        link_speed_bps(u64::MAX, 1_000_000_000),
        Some(1_000_000_000),
        "a sentinel side never wins the max"
    );
    assert_eq!(link_speed_bps(1_000_000_000, u64::MAX), Some(1_000_000_000));
    assert_eq!(link_speed_bps(u64::MAX, 0), None);
}

#[test]
fn ipv4_is_formatted_with_its_prefix_length() {
    assert_eq!(
        format_ipv4(Ipv4Addr::new(192, 168, 1, 23), 24),
        "192.168.1.23/24"
    );
    assert_eq!(format_ipv4(Ipv4Addr::new(10, 0, 0, 2), 8), "10.0.0.2/8");
    assert_eq!(
        format_ipv4(Ipv4Addr::new(169, 254, 3, 4), 16),
        "169.254.3.4/16"
    );
}

#[test]
fn link_local_ipv6_covers_the_whole_fe80_slash_10_block_only() {
    let parse = |text: &str| text.parse::<Ipv6Addr>().unwrap();
    assert!(is_link_local_v6(&parse("fe80::1")));
    assert!(is_link_local_v6(&parse("fe80::aaaa:bbbb:cccc:dddd")));
    assert!(is_link_local_v6(&parse("febf:ffff::1")), "top of fe80::/10");
    assert!(
        !is_link_local_v6(&parse("fec0::1")),
        "just past fe80::/10 (site-local)"
    );
    assert!(!is_link_local_v6(&parse("fe7f::1")), "just below fe80::/10");
    assert!(!is_link_local_v6(&parse("2001:db8::1")));
    assert!(
        !is_link_local_v6(&parse("fd12:3456::1")),
        "unique local is not link-local"
    );
    assert!(!is_link_local_v6(&parse("::1")));
}

#[test]
fn ipv6_pick_skips_link_local_and_returns_the_first_global_without_prefix() {
    let addrs: Vec<Ipv6Addr> = ["fe80::1", "2001:db8::42", "2001:db8::43"]
        .iter()
        .map(|text| text.parse().unwrap())
        .collect();
    assert_eq!(pick_ipv6(&addrs).as_deref(), Some("2001:db8::42"));
}

#[test]
fn ipv6_pick_is_none_when_only_link_local_or_empty() {
    let only_link_local: Vec<Ipv6Addr> =
        vec!["fe80::1".parse().unwrap(), "fe80::2".parse().unwrap()];
    assert_eq!(pick_ipv6(&only_link_local), None);
    assert_eq!(pick_ipv6(&[]), None);
}

#[test]
fn gateway_prefers_ipv4_even_when_ipv6_comes_first() {
    assert_eq!(
        pick_gateway(&[v6("fe80::1"), v4(192, 168, 1, 1)]).as_deref(),
        Some("192.168.1.1")
    );
    assert_eq!(
        pick_gateway(&[v4(10, 0, 0, 1), v4(10, 0, 0, 2)]).as_deref(),
        Some("10.0.0.1")
    );
}

#[test]
fn gateway_falls_back_to_ipv6_then_none() {
    assert_eq!(pick_gateway(&[v6("fe80::1")]).as_deref(), Some("fe80::1"));
    assert_eq!(pick_gateway(&[]), None);
}

#[test]
fn dns_lists_ipv4_first_keeps_order_within_a_family_and_caps_at_four() {
    let servers = [
        v6("2001:4860:4860::8888"),
        v4(8, 8, 8, 8),
        v4(1, 1, 1, 1),
        v6("2001:4860:4860::8844"),
        v4(9, 9, 9, 9),
        v4(8, 8, 4, 4),
        v4(4, 4, 4, 4),
    ];
    assert_eq!(
        pick_dns(&servers),
        vec!["8.8.8.8", "1.1.1.1", "9.9.9.9", "8.8.4.4"]
    );
}

#[test]
fn dns_fills_the_remaining_slots_with_ipv6_and_handles_empty() {
    let servers = [
        v4(8, 8, 8, 8),
        v6("2001:4860:4860::8888"),
        v6("2001:4860:4860::8844"),
        v6("2606:4700::1111"),
    ];
    assert_eq!(
        pick_dns(&servers),
        vec![
            "8.8.8.8",
            "2001:4860:4860::8888",
            "2001:4860:4860::8844",
            "2606:4700::1111"
        ]
    );
    assert!(pick_dns(&[]).is_empty());
}

#[test]
fn band_from_centre_frequency_in_khz() {
    assert_eq!(band_from_center_khz(2_412_000), Some(WifiBand::Ghz2_4));
    assert_eq!(
        band_from_center_khz(2_484_000),
        Some(WifiBand::Ghz2_4),
        "channel 14"
    );
    assert_eq!(band_from_center_khz(5_180_000), Some(WifiBand::Ghz5));
    assert_eq!(band_from_center_khz(5_745_000), Some(WifiBand::Ghz5));
    assert_eq!(band_from_center_khz(5_955_000), Some(WifiBand::Ghz6));
    assert_eq!(band_from_center_khz(7_115_000), Some(WifiBand::Ghz6));
}

#[test]
fn band_from_frequency_rejects_zero_and_out_of_range_values() {
    assert_eq!(band_from_center_khz(0), None);
    assert_eq!(band_from_center_khz(900_000), None, "sub-GHz");
    assert_eq!(
        band_from_center_khz(60_480_000),
        None,
        "60 GHz is not a Wi-Fi 2.4/5/6 band"
    );
    assert_eq!(band_from_center_khz(u32::MAX), None);
}

#[test]
fn the_channel_to_band_guess_is_retired_everywhere_in_production() {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    for file in [
        "src/system_status/network_details.rs",
        "src/system_status.rs",
    ] {
        let source = std::fs::read_to_string(root.join(file)).expect(file);
        assert!(!source.contains("band_from_channel"), "{file} must not define or call band_from_channel (6 GHz is only knowable from the frequency)");
    }
}

#[test]
fn six_ghz_and_the_other_bands_come_from_the_centre_frequency_across_the_whole_range() {
    // 6 GHz channels 1..233 share their numbers with 5 GHz: only the frequency tells them apart.
    for khz in [
        5_955_000u32,
        5_935_000,
        6_135_000,
        6_415_000,
        6_995_000,
        7_115_000,
    ] {
        assert_eq!(band_from_center_khz(khz), Some(WifiBand::Ghz6), "{khz}");
    }
    for khz in [
        5_180_000u32,
        5_220_000,
        5_500_000,
        5_745_000,
        5_825_000,
        5_885_000,
    ] {
        assert_eq!(band_from_center_khz(khz), Some(WifiBand::Ghz5), "{khz}");
    }
    for khz in [2_412_000u32, 2_437_000, 2_462_000, 2_484_000] {
        assert_eq!(band_from_center_khz(khz), Some(WifiBand::Ghz2_4), "{khz}");
    }
}

#[test]
fn a_missing_frequency_leaves_the_band_null_while_the_channel_is_still_serialised() {
    let wifi = WifiDetails {
        ssid: Some("Home".to_string()),
        signal_quality: Some(60),
        band: band_from_center_khz(0),
        channel: Some(44),
        standard: None,
        security: None,
    };
    let value = serde_json::to_value(&wifi).unwrap();
    assert_eq!(value["band"], json!(null));
    assert_eq!(value["channel"], json!(44));
}

#[test]
fn wifi_band_serialises_with_the_unit_the_card_shows() {
    assert_eq!(
        serde_json::to_value(WifiBand::Ghz2_4).unwrap(),
        json!("2.4 GHz")
    );
    assert_eq!(
        serde_json::to_value(WifiBand::Ghz5).unwrap(),
        json!("5 GHz")
    );
    assert_eq!(
        serde_json::to_value(WifiBand::Ghz6).unwrap(),
        json!("6 GHz")
    );
}

#[test]
fn phy_type_maps_to_the_wifi_generation_name() {
    // DOT11_PHY_TYPE: ofdm 4 (11a), hrdsss 5 (11b), erp 6 (11g), ht 7, vht 8, dmg 9, he 10, eht 11.
    assert_eq!(standard_from_phy(7), Some("Wi-Fi 4"));
    assert_eq!(standard_from_phy(8), Some("Wi-Fi 5"));
    assert_eq!(standard_from_phy(10), Some("Wi-Fi 6"));
    assert_eq!(standard_from_phy(11), Some("Wi-Fi 7"));
    for legacy in [4, 5, 6] {
        assert_eq!(
            standard_from_phy(legacy),
            Some("802.11a/b/g"),
            "phy {legacy}"
        );
    }
}

#[test]
fn phy_type_unknown_or_unsupported_is_none() {
    for phy in [0, 9, 12, 99, -1, i32::MAX] {
        assert_eq!(standard_from_phy(phy), None, "phy {phy}");
    }
}

#[test]
fn auth_algorithm_maps_to_the_security_label() {
    // DOT11_AUTH_ALGORITHM: open 1, shared 2, wpa 3, wpa_psk 4, rsna 6, rsna_psk 7, wpa3(ent192) 8, wpa3_sae 9,
    // wpa3_ent 11.
    assert_eq!(security_from_auth(1), Some("Open"));
    assert_eq!(security_from_auth(2), Some("WEP"));
    assert_eq!(security_from_auth(4), Some("WPA"));
    assert_eq!(security_from_auth(6), Some("WPA2-Enterprise"));
    assert_eq!(security_from_auth(7), Some("WPA2"));
    assert_eq!(security_from_auth(8), Some("WPA3-Enterprise"));
    assert_eq!(security_from_auth(9), Some("WPA3"));
    assert_eq!(security_from_auth(11), Some("WPA3-Enterprise"));
}

#[test]
fn auth_algorithm_unknown_is_none() {
    for auth in [0, 99, -1, i32::MAX] {
        assert_eq!(security_from_auth(auth), None, "auth {auth}");
    }
}

#[test]
fn signal_quality_is_a_percent_or_none() {
    assert_eq!(signal_quality_from_raw(0), Some(0));
    assert_eq!(signal_quality_from_raw(87), Some(87));
    assert_eq!(signal_quality_from_raw(100), Some(100));
    assert_eq!(signal_quality_from_raw(101), None);
    assert_eq!(signal_quality_from_raw(u32::MAX), None);
}

#[test]
fn ssid_is_decoded_as_lossy_utf8() {
    assert_eq!(
        ssid_from_bytes("Home-5G".as_bytes()).as_deref(),
        Some("Home-5G")
    );
    assert_eq!(
        ssid_from_bytes("Café ☕".as_bytes()).as_deref(),
        Some("Café ☕")
    );
    let lossy = ssid_from_bytes(&[b'a', 0xFF, b'b']).unwrap();
    assert_eq!(lossy, "a\u{FFFD}b");
}

#[test]
fn ssid_empty_is_none_and_long_input_is_cut_to_32_bytes() {
    assert_eq!(ssid_from_bytes(&[]), None);
    let exactly_32 = vec![b'x'; 32];
    assert_eq!(ssid_from_bytes(&exactly_32).unwrap().len(), 32);
    let oversized = vec![b'y'; 200];
    assert_eq!(ssid_from_bytes(&oversized).unwrap().len(), 32);
}

#[test]
fn ssid_cut_inside_a_multibyte_character_never_panics_and_stays_bounded() {
    let mut bytes = vec![b'a'; 31];
    bytes.extend_from_slice("é".as_bytes()); // 33 bytes, the cut lands mid-character
    let out = ssid_from_bytes(&bytes).unwrap();
    assert!(out.chars().count() <= 32);
    assert!(out.starts_with(&"a".repeat(31)));
}

#[test]
fn bound_text_truncates_on_char_boundaries() {
    assert_eq!(MAX_TEXT_CHARS, 256);
    assert_eq!(
        bound_text("Intel(R) Wi-Fi 6 AX201 160MHz", MAX_TEXT_CHARS),
        "Intel(R) Wi-Fi 6 AX201 160MHz"
    );
    assert_eq!(bound_text("", MAX_TEXT_CHARS), "");
    let long = "é".repeat(300);
    let cut = bound_text(&long, MAX_TEXT_CHARS);
    assert_eq!(cut.chars().count(), 256);
    assert!(cut.chars().all(|c| c == 'é'));
    assert_eq!(bound_text("abcdef", 3), "abc");
    assert_eq!(bound_text("abc", 3), "abc");
}

#[test]
fn network_details_wire_shape_is_camel_case_with_explicit_nulls() {
    let details = NetworkDetails {
        connectivity: NetworkConnectivity::Internet,
        metered: None,
        primary: Some(AdapterDetails {
            kind: NetworkKind::Wifi,
            name: "Wi-Fi".to_string(),
            description: "Intel(R) Wi-Fi 6 AX201 160MHz".to_string(),
            link_speed_bps: Some(866_000_000),
            ipv4: Some("192.168.1.23/24".to_string()),
            ipv6: None,
            gateway: Some("192.168.1.1".to_string()),
            dns: vec!["1.1.1.1".to_string()],
            wifi: Some(WifiDetails {
                ssid: Some("Home-5G".to_string()),
                signal_quality: Some(87),
                band: Some(WifiBand::Ghz5),
                channel: Some(44),
                standard: Some("Wi-Fi 6".to_string()),
                security: None,
            }),
        }),
        wifi: AdapterPresence::Connected,
        ethernet: AdapterPresence::Absent,
    };
    assert_eq!(
        serde_json::to_value(&details).unwrap(),
        json!({
            "connectivity": "internet",
            "metered": null,
            "primary": {
                "kind": "wifi",
                "name": "Wi-Fi",
                "description": "Intel(R) Wi-Fi 6 AX201 160MHz",
                "linkSpeedBps": 866_000_000u64,
                "ipv4": "192.168.1.23/24",
                "ipv6": null,
                "gateway": "192.168.1.1",
                "dns": ["1.1.1.1"],
                "wifi": {
                    "ssid": "Home-5G",
                    "signalQuality": 87,
                    "band": "5 GHz",
                    "channel": 44,
                    "standard": "Wi-Fi 6",
                    "security": null
                }
            },
            "wifi": "connected",
            "ethernet": "absent"
        })
    );
}

#[test]
fn offline_details_serialise_primary_as_null() {
    let details = NetworkDetails {
        connectivity: NetworkConnectivity::None,
        metered: Some(true),
        primary: None,
        wifi: AdapterPresence::Disconnected,
        ethernet: AdapterPresence::Absent,
    };
    assert_eq!(
        serde_json::to_value(&details).unwrap(),
        json!({ "connectivity": "none", "metered": true, "primary": null, "wifi": "disconnected", "ethernet": "absent" })
    );
}
