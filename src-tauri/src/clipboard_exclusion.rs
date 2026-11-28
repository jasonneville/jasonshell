//! Shared Windows clipboard exclusion formats (SEC-13). Content that carries these formats stays out of
//! Windows clipboard history, the cloud clipboard and well-behaved clipboard monitors. Self-contained so
//! the snipping tree (compiled standalone by test crates) can `#[path]`-include it.
//!
//! Policy: the formats are a best-effort privacy hint. Callers that already committed the primary
//! content must not turn a failure to add them into a failed copy.

/// Registered clipboard format names. Presence of each (value 0) opts the content out.
/// Documents the `w!` literals in `register_exclusion_formats` (guarded by a test).
#[allow(dead_code)]
pub const EXCLUSION_FORMAT_NAMES: [&str; 3] = [
    "ExcludeClipboardContentFromMonitorProcessing",
    "CanIncludeInClipboardHistory",
    "CanUploadToCloudClipboard",
];

/// Payload for every exclusion format: a little-endian DWORD 0.
pub const EXCLUSION_VALUE: [u8; 4] = 0u32.to_le_bytes();

/// Registers the exclusion formats, in `EXCLUSION_FORMAT_NAMES` order. An id of 0 means registration failed.
#[cfg(windows)]
pub fn register_exclusion_formats() -> [u32; 3] {
    use windows::{
        core::{w, PCWSTR},
        Win32::System::DataExchange::RegisterClipboardFormatW,
    };
    let names: [PCWSTR; 3] = [
        w!("ExcludeClipboardContentFromMonitorProcessing"),
        w!("CanIncludeInClipboardHistory"),
        w!("CanUploadToCloudClipboard"),
    ];
    names.map(|name| unsafe { RegisterClipboardFormatW(name) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exclusion_names_cover_monitor_history_and_cloud() {
        assert_eq!(
            EXCLUSION_FORMAT_NAMES,
            [
                "ExcludeClipboardContentFromMonitorProcessing",
                "CanIncludeInClipboardHistory",
                "CanUploadToCloudClipboard",
            ]
        );
    }

    #[test]
    fn exclusion_value_is_zero_dword() {
        assert_eq!(EXCLUSION_VALUE, 0u32.to_le_bytes());
    }

    #[cfg(windows)]
    #[test]
    fn registration_matches_documented_names() {
        use windows::{core::PCWSTR, Win32::System::DataExchange::RegisterClipboardFormatW};
        let ids = register_exclusion_formats();
        for (name, id) in EXCLUSION_FORMAT_NAMES.iter().zip(ids) {
            let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
            assert_eq!(
                unsafe { RegisterClipboardFormatW(PCWSTR(wide.as_ptr())) },
                id
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn registered_ids_are_distinct_registered_range() {
        let ids = register_exclusion_formats();
        for id in ids {
            assert!((0xC000..=0xFFFF).contains(&id), "id {id:#x}");
        }
        assert!(ids[0] != ids[1] && ids[1] != ids[2] && ids[0] != ids[2]);
    }
}
