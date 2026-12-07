//! Pure mapping layer of the top-bar-only `get_network_details` command (the network hover card). `std`, `serde`
//! and `specta` only: no Win32, no crate paths, so `tests/network_details_mapping.rs` includes this file by path.
//! `system_status.rs` reads the OS and feeds raw values into these functions. The feed types are reached through
//! `super::mapping`.

use super::mapping::{kind_of, AdapterSample, NetworkKind};
use serde::Serialize;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// Longest adapter name or description sent to the renderer, in characters.
pub const MAX_TEXT_CHARS: usize = 256;
/// Longest SSID in bytes (802.11).
const MAX_SSID_BYTES: usize = 32;
const MAX_DNS: usize = 4;
const LINK_SPEED_UNKNOWN: u64 = u64::MAX;

const IF_TYPE_LOOPBACK: u32 = 24;
const IF_TYPE_TUNNEL: u32 = 131;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "lowercase")]
pub enum NetworkConnectivity {
    Internet,
    Constrained,
    Local,
    None,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "lowercase")]
pub enum AdapterPresence {
    Connected,
    Disconnected,
    Absent,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, specta::Type)]
pub enum WifiBand {
    #[serde(rename = "2.4 GHz")]
    Ghz2_4,
    #[serde(rename = "5 GHz")]
    Ghz5,
    #[serde(rename = "6 GHz")]
    Ghz6,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct WifiDetails {
    pub ssid: Option<String>,
    pub signal_quality: Option<u8>,
    pub band: Option<WifiBand>,
    pub channel: Option<u32>,
    pub standard: Option<String>,
    pub security: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct AdapterDetails {
    pub kind: NetworkKind,
    pub name: String,
    pub description: String,
    #[specta(type = Option<specta_typescript::Number>)]
    pub link_speed_bps: Option<u64>,
    pub ipv4: Option<String>,
    pub ipv6: Option<String>,
    pub gateway: Option<String>,
    pub dns: Vec<String>,
    pub wifi: Option<WifiDetails>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct NetworkDetails {
    pub connectivity: NetworkConnectivity,
    pub metered: Option<bool>,
    pub primary: Option<AdapterDetails>,
    pub wifi: AdapterPresence,
    pub ethernet: AdapterPresence,
}

/// `NL_NETWORK_CONNECTIVITY_LEVEL_HINT`: Unknown 0, None 1, LocalAccess 2, InternetAccess 3, Constrained 4, Hidden 5.
pub fn connectivity_from_hint(level: i32) -> NetworkConnectivity {
    match level {
        1 => NetworkConnectivity::None,
        2 => NetworkConnectivity::Local,
        3 => NetworkConnectivity::Internet,
        4 => NetworkConnectivity::Constrained,
        _ => NetworkConnectivity::Unknown,
    }
}

/// `NL_NETWORK_CONNECTIVITY_COST_HINT`: Unknown 0, Unrestricted 1, Fixed 2, Variable 3.
pub fn metered_from_cost_hint(cost: i32) -> Option<bool> {
    match cost {
        1 => Some(false),
        2 | 3 => Some(true),
        _ => None,
    }
}

fn counts(adapter: &AdapterSample) -> bool {
    !matches!(adapter.if_type, IF_TYPE_LOOPBACK | IF_TYPE_TUNNEL)
}

/// Connected = an up adapter of the kind with a gateway; present otherwise = disconnected; none = absent.
pub fn presence_for_kind(adapters: &[AdapterSample], kind: NetworkKind) -> AdapterPresence {
    let mut presence = AdapterPresence::Absent;
    for adapter in adapters
        .iter()
        .filter(|a| counts(a) && kind_of(a.if_type) == kind)
    {
        if adapter.is_up && adapter.has_gateway {
            return AdapterPresence::Connected;
        }
        presence = AdapterPresence::Disconnected;
    }
    presence
}

fn kind_rank(kind: NetworkKind) -> u8 {
    match kind {
        NetworkKind::Ethernet => 0,
        NetworkKind::Wifi => 1,
        NetworkKind::Cellular => 2,
        NetworkKind::Other => 3,
    }
}

/// Index of the adapter the feed calls primary: up with a gateway, best transport first, first adapter on ties.
pub fn pick_primary(adapters: &[AdapterSample]) -> Option<usize> {
    let mut best: Option<(usize, u8)> = None;
    for (index, adapter) in adapters.iter().enumerate() {
        if !adapter.is_up || !adapter.has_gateway || !counts(adapter) {
            continue;
        }
        let rank = kind_rank(kind_of(adapter.if_type));
        if best.is_none_or(|(_, current)| rank < current) {
            best = Some((index, rank));
        }
    }
    best.map(|(index, _)| index)
}

/// The faster direction; zero and the all-ones "unknown" sentinel are missing.
pub fn link_speed_bps(transmit: u64, receive: u64) -> Option<u64> {
    let valid = |speed: u64| (speed != 0 && speed != LINK_SPEED_UNKNOWN).then_some(speed);
    match (valid(transmit), valid(receive)) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, b) => a.or(b),
    }
}

pub fn format_ipv4(address: Ipv4Addr, prefix_len: u8) -> String {
    format!("{address}/{prefix_len}")
}

/// fe80::/10.
pub fn is_link_local_v6(address: &Ipv6Addr) -> bool {
    address.segments()[0] & 0xffc0 == 0xfe80
}

/// The first non-link-local address, without prefix.
pub fn pick_ipv6(addresses: &[Ipv6Addr]) -> Option<String> {
    addresses
        .iter()
        .find(|address| !is_link_local_v6(address))
        .map(ToString::to_string)
}

/// The first gateway, IPv4 preferred.
pub fn pick_gateway(gateways: &[IpAddr]) -> Option<String> {
    gateways
        .iter()
        .find(|address| address.is_ipv4())
        .or_else(|| gateways.first())
        .map(ToString::to_string)
}

/// At most four servers, IPv4 first, order kept within a family.
pub fn pick_dns(servers: &[IpAddr]) -> Vec<String> {
    servers
        .iter()
        .filter(|address| address.is_ipv4())
        .chain(servers.iter().filter(|address| address.is_ipv6()))
        .take(MAX_DNS)
        .map(ToString::to_string)
        .collect()
}

pub fn band_from_center_khz(khz: u32) -> Option<WifiBand> {
    match khz {
        2_400_000..=2_500_000 => Some(WifiBand::Ghz2_4),
        5_000_000..=5_924_999 => Some(WifiBand::Ghz5),
        5_925_000..=7_125_000 => Some(WifiBand::Ghz6),
        _ => None,
    }
}

/// `DOT11_PHY_TYPE`: ofdm 4, hrdsss 5, erp 6 (legacy a/b/g), ht 7, vht 8, he 10, eht 11.
pub fn standard_from_phy(phy: i32) -> Option<&'static str> {
    match phy {
        4..=6 => Some("802.11a/b/g"),
        7 => Some("Wi-Fi 4"),
        8 => Some("Wi-Fi 5"),
        10 => Some("Wi-Fi 6"),
        11 => Some("Wi-Fi 7"),
        _ => None,
    }
}

/// `DOT11_AUTH_ALGORITHM` to the label the card shows.
pub fn security_from_auth(auth: i32) -> Option<&'static str> {
    match auth {
        1 => Some("Open"),
        2 => Some("WEP"),
        3 => Some("WPA-Enterprise"),
        4 => Some("WPA"),
        6 => Some("WPA2-Enterprise"),
        7 => Some("WPA2"),
        8 | 11 => Some("WPA3-Enterprise"),
        9 => Some("WPA3"),
        _ => None,
    }
}

pub fn signal_quality_from_raw(raw: u32) -> Option<u8> {
    u8::try_from(raw).ok().filter(|quality| *quality <= 100)
}

/// The first 32 bytes as lossy UTF-8; empty is `None`.
pub fn ssid_from_bytes(bytes: &[u8]) -> Option<String> {
    let bytes = &bytes[..bytes.len().min(MAX_SSID_BYTES)];
    (!bytes.is_empty()).then(|| String::from_utf8_lossy(bytes).into_owned())
}

pub fn bound_text(text: &str, max_chars: usize) -> String {
    text.chars().take(max_chars).collect()
}
