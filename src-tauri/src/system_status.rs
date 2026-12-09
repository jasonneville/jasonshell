//! Source of the `system-status` feed topic: battery, network, CPU, memory and system-drive readings for the
//! top-bar status widgets.
//!
//! Everything here runs on the state-feed topic's dispatcher worker, which exists only while the top bar
//! subscribes (the hub polls every two seconds and nothing else). This module owns no thread and no timer; it
//! keeps the CPU sampler and the diff baseline, and the hub resets both when the last subscriber leaves.
//! Pure mapping from raw readings is in [`mapping`].

mod mapping;
mod network_details;

use crate::ipc::IpcError;
use mapping::round_and_diff;
pub use mapping::SystemStatus;
#[cfg(target_os = "windows")]
use mapping::{
    battery_from_power_status, disk_from_space, network_from_adapters, percent_from_ratio,
    AdapterSample, Network, NetworkState, PowerStatusRaw,
};
pub use network_details::NetworkDetails;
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

/// On-demand details for the top-bar network hover card. Read only while the card is open (plus once per feed
/// network change), so nothing polls this; it never touches the feed state.
#[tauri::command]
#[specta::specta]
pub async fn get_network_details(window: tauri::WebviewWindow) -> Result<NetworkDetails, IpcError> {
    crate::ipc::policy::authorize(&window, "get_network_details")?;
    (crate::ipc::blocking::run_blocking("get_network_details", read_network_details).await)
        .map_err(IpcError::from)
}

#[cfg(not(target_os = "windows"))]
fn read_network_details() -> Result<NetworkDetails, String> {
    Err("network details are only available on Windows".to_string())
}

#[cfg(target_os = "windows")]
fn read_network_details() -> Result<NetworkDetails, String> {
    windows_reads::network_details().ok_or_else(|| "network adapters unavailable".to_string())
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
    use super::network_details::{
        band_from_center_khz, bound_text, connectivity_from_hint, format_ipv4, link_speed_bps,
        metered_from_cost_hint, pick_dns, pick_gateway, pick_ipv6, pick_primary, presence_for_kind,
        security_from_auth, signal_quality_from_raw, ssid_from_bytes, standard_from_phy,
        AdapterDetails, NetworkConnectivity, NetworkDetails, WifiDetails, MAX_TEXT_CHARS,
    };
    use super::{mapping::kind_of, mapping::NetworkKind, AdapterSample, PowerStatusRaw};
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
    use windows::{
        core::{GUID, PCWSTR},
        Win32::{
            Foundation::HANDLE,
            NetworkManagement::{
                IpHelper::{
                    GetAdaptersAddresses, GetNetworkConnectivityHint, GAA_FLAG_INCLUDE_GATEWAYS,
                    GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST,
                    IP_ADAPTER_ADDRESSES_LH, IP_ADAPTER_DNS_SERVER_ADDRESS_XP,
                    IP_ADAPTER_GATEWAY_ADDRESS_LH, IP_ADAPTER_UNICAST_ADDRESS_LH,
                },
                WiFi::{
                    dot11_BSS_type_infrastructure, wlan_intf_opcode_channel_number,
                    wlan_intf_opcode_current_connection, WlanCloseHandle, WlanEnumInterfaces,
                    WlanFreeMemory, WlanGetNetworkBssList, WlanOpenHandle, WlanQueryInterface,
                    DOT11_SSID, WLAN_BSS_ENTRY, WLAN_BSS_LIST, WLAN_CONNECTION_ATTRIBUTES,
                    WLAN_INTERFACE_INFO, WLAN_INTERFACE_INFO_LIST,
                },
            },
            Networking::WinSock::{NL_NETWORK_CONNECTIVITY_HINT, SOCKET_ADDRESS},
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

    const MAX_ADDRESSES: usize = 64;
    const MAX_NARROW_BYTES: usize = 128;
    const AF_INET: u16 = 2;
    const AF_INET6: u16 = 23;
    const WLAN_CLIENT_VERSION: u32 = 2;
    const MAX_WLAN_INTERFACES: usize = 64;
    const MAX_BSS_ENTRIES: usize = 512;
    const WLAN_STATE_CONNECTED: i32 = 1;

    /// The OS-filled adapter buffer, with the checks every pointer read out of it goes through.
    struct Bounds {
        base: usize,
        end: usize,
    }

    impl Bounds {
        fn contains_bytes(&self, ptr: *const u8, len: usize) -> bool {
            let at = ptr as usize;
            !ptr.is_null()
                && at >= self.base
                && at.checked_add(len).is_some_and(|stop| stop <= self.end)
        }

        /// Non-null, aligned and wholly inside the buffer.
        fn contains<T>(&self, ptr: *const T) -> bool {
            (ptr as usize) % std::mem::align_of::<T>() == 0
                && self.contains_bytes(ptr.cast(), std::mem::size_of::<T>())
        }

        fn wide_text(&self, ptr: *const u16) -> String {
            if (ptr as usize) % 2 != 0 || !self.contains_bytes(ptr.cast(), 2) {
                return String::new();
            }
            let units = ((self.end - ptr as usize) / 2).min(MAX_TEXT_CHARS * 2);
            // SAFETY: `units` u16s starting at `ptr` lie inside the buffer (checked above) and are aligned.
            let text = unsafe { std::slice::from_raw_parts(ptr, units) };
            let len = text
                .iter()
                .position(|unit| *unit == 0)
                .unwrap_or(text.len());
            bound_text(&String::from_utf16_lossy(&text[..len]), MAX_TEXT_CHARS)
        }

        fn narrow_text(&self, ptr: *const u8) -> String {
            if !self.contains_bytes(ptr, 1) {
                return String::new();
            }
            let len = (self.end - ptr as usize).min(MAX_NARROW_BYTES);
            // SAFETY: `len` bytes starting at `ptr` lie inside the buffer (checked above).
            let text = unsafe { std::slice::from_raw_parts(ptr, len) };
            let len = text
                .iter()
                .position(|byte| *byte == 0)
                .unwrap_or(text.len());
            String::from_utf8_lossy(&text[..len]).into_owned()
        }

        fn socket_ip(&self, address: &SOCKET_ADDRESS) -> Option<IpAddr> {
            let len = usize::try_from(address.iSockaddrLength).ok()?;
            let ptr = address.lpSockaddr.cast::<u8>().cast_const();
            if len < 2 || !self.contains_bytes(ptr, len) {
                return None;
            }
            // SAFETY: `len` bytes starting at `ptr` lie inside the buffer (checked above).
            let raw = unsafe { std::slice::from_raw_parts(ptr, len) };
            match u16::from_ne_bytes([raw[0], raw[1]]) {
                AF_INET if len >= 8 => {
                    Some(IpAddr::V4(Ipv4Addr::new(raw[4], raw[5], raw[6], raw[7])))
                }
                AF_INET6 if len >= 24 => {
                    let octets: [u8; 16] = raw[8..24].try_into().ok()?;
                    Some(IpAddr::V6(Ipv6Addr::from(octets)))
                }
                _ => None,
            }
        }
    }

    fn adapter_buffer(
        flags: windows::Win32::NetworkManagement::IpHelper::GET_ADAPTERS_ADDRESSES_FLAGS,
    ) -> Option<Vec<u64>> {
        let mut bytes = 15_000u32;
        let mut buffer = vec![0u64; (bytes as usize).div_ceil(8)];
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
        (status == 0).then_some(buffer)
    }

    /// The details for the hover card; `None` only when `GetAdaptersAddresses` fails.
    pub(super) fn network_details() -> Option<NetworkDetails> {
        let flags = GAA_FLAG_INCLUDE_GATEWAYS | GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST;
        let buffer = adapter_buffer(flags)?;
        let bounds = Bounds {
            base: buffer.as_ptr() as usize,
            end: buffer.as_ptr() as usize + buffer.len() * 8,
        };
        let mut records: Vec<&IP_ADAPTER_ADDRESSES_LH> = Vec::new();
        let mut next = buffer.as_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
        for _ in 0..MAX_ADAPTERS {
            if !bounds.contains(next) {
                break;
            }
            // SAFETY: the pointer is aligned and the whole struct lies inside `buffer`, which the OS filled; the
            // reference does not outlive `buffer`.
            let adapter = unsafe { &*next };
            records.push(adapter);
            next = adapter.Next;
        }
        let samples: Vec<AdapterSample> = records
            .iter()
            .map(|adapter| AdapterSample {
                if_type: adapter.IfType,
                is_up: adapter.OperStatus.0 == OPER_STATUS_UP,
                has_gateway: !adapter.FirstGatewayAddress.is_null(),
            })
            .collect();
        let primary = pick_primary(&samples).map(|index| adapter_details(&bounds, records[index]));
        let (connectivity, metered) = connectivity_hint();
        Some(NetworkDetails {
            connectivity,
            metered,
            primary,
            wifi: presence_for_kind(&samples, NetworkKind::Wifi),
            ethernet: presence_for_kind(&samples, NetworkKind::Ethernet),
        })
    }

    fn connectivity_hint() -> (NetworkConnectivity, Option<bool>) {
        let mut hint = NL_NETWORK_CONNECTIVITY_HINT::default();
        // SAFETY: `hint` is a live NL_NETWORK_CONNECTIVITY_HINT.
        if unsafe { GetNetworkConnectivityHint(&mut hint) }.0 != 0 {
            return (NetworkConnectivity::Unknown, None);
        }
        (
            connectivity_from_hint(hint.ConnectivityLevel.0),
            metered_from_cost_hint(hint.ConnectivityCost.0),
        )
    }

    fn adapter_details(bounds: &Bounds, adapter: &IP_ADAPTER_ADDRESSES_LH) -> AdapterDetails {
        let kind = kind_of(adapter.IfType);
        let mut ipv4 = None;
        let mut v6 = Vec::new();
        let mut node = adapter.FirstUnicastAddress;
        for _ in 0..MAX_ADDRESSES {
            if !bounds.contains::<IP_ADAPTER_UNICAST_ADDRESS_LH>(node) {
                break;
            }
            // SAFETY: aligned and wholly inside the OS-filled buffer (checked above).
            let entry = unsafe { &*node };
            match bounds.socket_ip(&entry.Address) {
                Some(IpAddr::V4(address)) if ipv4.is_none() => {
                    ipv4 = Some(format_ipv4(address, entry.OnLinkPrefixLength));
                }
                Some(IpAddr::V6(address)) => v6.push(address),
                _ => {}
            }
            node = entry.Next;
        }
        let mut gateways = Vec::new();
        let mut node = adapter.FirstGatewayAddress;
        for _ in 0..MAX_ADDRESSES {
            if !bounds.contains::<IP_ADAPTER_GATEWAY_ADDRESS_LH>(node) {
                break;
            }
            // SAFETY: aligned and wholly inside the OS-filled buffer (checked above).
            let entry = unsafe { &*node };
            gateways.extend(bounds.socket_ip(&entry.Address));
            node = entry.Next;
        }
        let mut servers = Vec::new();
        let mut node = adapter.FirstDnsServerAddress;
        for _ in 0..MAX_ADDRESSES {
            if !bounds.contains::<IP_ADAPTER_DNS_SERVER_ADDRESS_XP>(node) {
                break;
            }
            // SAFETY: aligned and wholly inside the OS-filled buffer (checked above).
            let entry = unsafe { &*node };
            servers.extend(bounds.socket_ip(&entry.Address));
            node = entry.Next;
        }
        let wifi = (kind == NetworkKind::Wifi)
            .then(|| wlan_guid_text(&bounds.narrow_text(adapter.AdapterName.0.cast_const())))
            .filter(|guid| !guid.is_empty())
            .and_then(|guid| wifi_details(&guid));
        AdapterDetails {
            kind,
            name: bounds.wide_text(adapter.FriendlyName.0.cast_const()),
            description: bounds.wide_text(adapter.Description.0.cast_const()),
            link_speed_bps: link_speed_bps(adapter.TransmitLinkSpeed, adapter.ReceiveLinkSpeed),
            ipv4,
            ipv6: pick_ipv6(&v6),
            gateway: pick_gateway(&gateways),
            dns: pick_dns(&servers),
            wifi,
        }
    }

    /// `AdapterName` is the interface GUID in braces; normalised for comparison with a WLAN interface GUID.
    fn wlan_guid_text(adapter_name: &str) -> String {
        adapter_name.to_ascii_uppercase()
    }

    fn guid_text(guid: &GUID) -> String {
        let d = guid.data4;
        format!(
            "{{{:08X}-{:04X}-{:04X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}}}",
            guid.data1, guid.data2, guid.data3, d[0], d[1], d[2], d[3], d[4], d[5], d[6], d[7]
        )
    }

    /// Closes the WLAN client handle on every exit path.
    struct WlanHandle(HANDLE);

    impl Drop for WlanHandle {
        fn drop(&mut self) {
            // SAFETY: the handle came from a successful WlanOpenHandle and is closed exactly once.
            unsafe { WlanCloseHandle(self.0, None) };
        }
    }

    /// Frees WLAN-allocated memory on every exit path.
    struct WlanMemory(*const std::ffi::c_void);

    impl Drop for WlanMemory {
        fn drop(&mut self) {
            // SAFETY: the pointer was returned by a WLAN call that documents WlanFreeMemory for it.
            unsafe { WlanFreeMemory(self.0) };
        }
    }

    /// Wi-Fi block of the connection on the interface whose GUID text is `guid`; `None` on any WLAN failure.
    fn wifi_details(guid: &str) -> Option<WifiDetails> {
        let mut negotiated = 0u32;
        let mut raw_handle = HANDLE::default();
        // SAFETY: both outputs are live locals.
        let opened =
            unsafe { WlanOpenHandle(WLAN_CLIENT_VERSION, None, &mut negotiated, &mut raw_handle) };
        if opened != 0 {
            return None;
        }
        let handle = WlanHandle(raw_handle);
        let mut list: *mut WLAN_INTERFACE_INFO_LIST = std::ptr::null_mut();
        // SAFETY: `handle` is open and `list` is a live out pointer.
        if unsafe { WlanEnumInterfaces(handle.0, None, &mut list) } != 0 || list.is_null() {
            return None;
        }
        let _list_memory = WlanMemory(list.cast_const().cast());
        // SAFETY: WlanEnumInterfaces filled `list`; dwNumberOfItems entries follow the header contiguously.
        let interfaces: &[WLAN_INTERFACE_INFO] = unsafe {
            let count = ((*list).dwNumberOfItems as usize).min(MAX_WLAN_INTERFACES);
            std::slice::from_raw_parts(std::ptr::addr_of!((*list).InterfaceInfo).cast(), count)
        };
        let interface = interfaces
            .iter()
            .find(|info| guid_text(&info.InterfaceGuid) == guid)?;
        if interface.isState.0 != WLAN_STATE_CONNECTED {
            return None;
        }
        let interface_guid = interface.InterfaceGuid;

        let mut size = 0u32;
        let mut data: *mut std::ffi::c_void = std::ptr::null_mut();
        // SAFETY: `handle` is open, `interface_guid` is live and both outputs are live locals.
        let status = unsafe {
            WlanQueryInterface(
                handle.0,
                &interface_guid,
                wlan_intf_opcode_current_connection,
                None,
                &mut size,
                &mut data,
                None,
            )
        };
        if status != 0 || data.is_null() {
            return None;
        }
        let _connection_memory = WlanMemory(data.cast_const());
        if (size as usize) < std::mem::size_of::<WLAN_CONNECTION_ATTRIBUTES>()
            || (data as usize) % std::mem::align_of::<WLAN_CONNECTION_ATTRIBUTES>() != 0
        {
            return None;
        }
        // SAFETY: the OS returned at least size_of::<WLAN_CONNECTION_ATTRIBUTES>() aligned bytes (checked above)
        // that stay allocated until `_connection_memory` drops.
        let connection = unsafe { &*data.cast::<WLAN_CONNECTION_ATTRIBUTES>() };
        let association = &connection.wlanAssociationAttributes;
        let security = &connection.wlanSecurityAttributes;
        let ssid_len = (association.dot11Ssid.uSSIDLength as usize).min(32);
        let channel = query_channel(&handle, &interface_guid);
        Some(WifiDetails {
            ssid: ssid_from_bytes(&association.dot11Ssid.ucSSID[..ssid_len]),
            signal_quality: signal_quality_from_raw(association.wlanSignalQuality),
            band: bss_center_khz(
                &handle,
                &interface_guid,
                &association.dot11Ssid,
                &association.dot11Bssid,
                security.bSecurityEnabled.as_bool(),
            )
            .and_then(band_from_center_khz),
            channel,
            standard: standard_from_phy(association.dot11PhyType.0).map(str::to_string),
            security: if security.bSecurityEnabled.as_bool() {
                security_from_auth(security.dot11AuthAlgorithm.0)
            } else {
                Some("Open")
            }
            .map(str::to_string),
        })
    }

    /// Centre frequency (kHz) of the BSS the interface is associated with, matched by BSSID; `None` on any failure.
    fn bss_center_khz(
        handle: &WlanHandle,
        interface_guid: &GUID,
        ssid: &DOT11_SSID,
        bssid: &[u8; 6],
        security_enabled: bool,
    ) -> Option<u32> {
        let mut list: *mut WLAN_BSS_LIST = std::ptr::null_mut();
        // SAFETY: `handle` is open; `interface_guid` and `ssid` are live; the output is a live out pointer.
        let status = unsafe {
            WlanGetNetworkBssList(
                handle.0,
                interface_guid,
                Some(ssid),
                dot11_BSS_type_infrastructure,
                security_enabled,
                None,
                &mut list,
            )
        };
        if status != 0 || list.is_null() {
            return None;
        }
        let _memory = WlanMemory(list.cast_const().cast());
        // SAFETY: the OS returned a WLAN_BSS_LIST header that stays allocated until `_memory` drops.
        let (total, items) = unsafe {
            (
                (*list).dwTotalSize as usize,
                (*list).dwNumberOfItems as usize,
            )
        };
        let header = std::mem::offset_of!(WLAN_BSS_LIST, wlanBssEntries);
        let fit = total.saturating_sub(header) / std::mem::size_of::<WLAN_BSS_ENTRY>();
        let count = items.min(fit).min(MAX_BSS_ENTRIES);
        // SAFETY: `count` entries lie inside the `total` bytes the OS reports for the list (bounded above).
        let entries: &[WLAN_BSS_ENTRY] = unsafe {
            std::slice::from_raw_parts(std::ptr::addr_of!((*list).wlanBssEntries).cast(), count)
        };
        entries
            .iter()
            .find(|entry| entry.dot11Bssid == *bssid)
            .map(|entry| entry.ulChCenterFrequency)
    }

    fn query_channel(handle: &WlanHandle, interface_guid: &GUID) -> Option<u32> {
        let mut size = 0u32;
        let mut data: *mut std::ffi::c_void = std::ptr::null_mut();
        // SAFETY: `handle` is open, `interface_guid` is live and both outputs are live locals.
        let status = unsafe {
            WlanQueryInterface(
                handle.0,
                interface_guid,
                wlan_intf_opcode_channel_number,
                None,
                &mut size,
                &mut data,
                None,
            )
        };
        if status != 0 || data.is_null() {
            return None;
        }
        let _memory = WlanMemory(data.cast_const());
        if (size as usize) < std::mem::size_of::<u32>()
            || (data as usize) % std::mem::align_of::<u32>() != 0
        {
            return None;
        }
        // SAFETY: the OS returned at least four aligned bytes (checked above) that stay allocated until `_memory`
        // drops.
        let channel = unsafe { *data.cast::<u32>() };
        (channel != 0).then_some(channel)
    }
}
