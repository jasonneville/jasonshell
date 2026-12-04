//! The pure, Win32-free model of the virtual desktop list (PRD-24).
//!
//! No `crate::` and no `windows` (included by path in `tests/virtual_desktop_model.rs`): registry bytes and the
//! names map go in, the `virtual-desktops` feed payload comes out. `specta` is only the wire-type derive.

use serde::Serialize;
use std::collections::HashMap;

/// `DWM_CLOAKED_SHELL`: the shell cloaks a window that lives on another virtual desktop.
pub const DWM_CLOAKED_SHELL: u32 = 0x2;

/// Longest desktop name that reaches the renderer, in characters.
pub const MAX_DESKTOP_NAME_CHARS: usize = 64;

#[derive(Clone, Debug, PartialEq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct VirtualDesktop {
    /// `{XXXXXXXX-XXXX-XXXX-XXXX-XXXXXXXXXXXX}` (uppercase, Windows byte order).
    pub id: String,
    /// 1-based position in Task View order.
    pub index: u32,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct VirtualDesktopSnapshot {
    pub count: u32,
    /// 1-based; `None` when the current desktop is unknown or not in the list.
    pub current_index: Option<u32>,
    pub current_name: Option<String>,
    pub desktops: Vec<VirtualDesktop>,
}

/// Splits the `VirtualDesktopIDs` registry value into 16-byte GUIDs; trailing partial bytes are ignored.
pub fn parse_desktop_ids(bytes: &[u8]) -> Vec<[u8; 16]> {
    bytes
        .chunks_exact(16)
        .filter_map(|chunk| <[u8; 16]>::try_from(chunk).ok())
        .collect()
}

/// Formats a registry GUID (data1..3 little-endian, the rest verbatim) as `{XXXXXXXX-XXXX-XXXX-XXXX-XXXXXXXXXXXX}`.
pub fn guid_to_string(bytes: [u8; 16]) -> String {
    let data1 = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    let data2 = u16::from_le_bytes([bytes[4], bytes[5]]);
    let data3 = u16::from_le_bytes([bytes[6], bytes[7]]);
    format!(
        "{{{data1:08X}-{data2:04X}-{data3:04X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}}}",
        bytes[8], bytes[9], bytes[10], bytes[11], bytes[12], bytes[13], bytes[14], bytes[15]
    )
}

fn display_name(raw: Option<&String>, index: u32) -> String {
    let capped: String = raw
        .map(|name| {
            name.chars()
                .filter(|c| !c.is_control())
                .collect::<String>()
                .trim()
                .chars()
                .take(MAX_DESKTOP_NAME_CHARS)
                .collect()
        })
        .unwrap_or_default();
    // Truncation can expose trailing whitespace again.
    let trimmed = capped.trim_end();
    if trimmed.is_empty() {
        format!("Desktop {index}")
    } else {
        trimmed.to_owned()
    }
}

/// Builds the feed payload. `names` is keyed by [`guid_to_string`].
pub fn build_snapshot(
    ids: &[[u8; 16]],
    current: Option<[u8; 16]>,
    names: &HashMap<String, String>,
) -> VirtualDesktopSnapshot {
    let desktops: Vec<VirtualDesktop> = ids
        .iter()
        .zip(1u32..)
        .map(|(id, index)| {
            let id = guid_to_string(*id);
            let name = display_name(names.get(&id), index);
            VirtualDesktop { id, index, name }
        })
        .collect();
    let current_desktop = current
        .and_then(|current| ids.iter().position(|id| *id == current))
        .and_then(|position| desktops.get(position));
    VirtualDesktopSnapshot {
        count: u32::try_from(desktops.len()).unwrap_or(u32::MAX),
        current_index: current_desktop.map(|desktop| desktop.index),
        current_name: current_desktop.map(|desktop| desktop.name.clone()),
        desktops,
    }
}

/// Whether a window that DWM reports as cloaked still belongs in the taskbar list: only the exact shell cloak
/// (another desktop), a window known not to be on the current desktop, and the setting on. Anything else stays
/// hidden.
pub fn include_cloaked(cloak_flags: u32, on_current: Option<bool>, show_all: bool) -> bool {
    show_all && cloak_flags == DWM_CLOAKED_SHELL && on_current == Some(false)
}

/// 1-based position of the desktop `id` (a [`guid_to_string`] value) in the current snapshot. `None` when the window's
/// desktop is not in the list: such a window (a suspended app's ghost frame the shell cloaked, or a desktop that was
/// just removed) is not shown as an other-desktop window.
pub fn desktop_index_of(snapshot: &VirtualDesktopSnapshot, id: &str) -> Option<u32> {
    snapshot
        .desktops
        .iter()
        .find(|desktop| desktop.id == id)
        .map(|desktop| desktop.index)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot() -> VirtualDesktopSnapshot {
        let ids = [[1u8; 16], [2u8; 16]];
        build_snapshot(&ids, Some(ids[0]), &HashMap::new())
    }

    #[test]
    fn a_window_desktop_in_the_snapshot_maps_to_its_one_based_index() {
        let snap = snapshot();
        assert_eq!(desktop_index_of(&snap, &guid_to_string([2u8; 16])), Some(2));
    }

    #[test]
    fn a_window_desktop_missing_from_the_snapshot_has_no_index() {
        let snap = snapshot();
        assert_eq!(desktop_index_of(&snap, &guid_to_string([9u8; 16])), None);
        assert_eq!(desktop_index_of(&snap, ""), None);
    }
}
