//! The movable panels: their labels, size ranges, defaults and the name each one shows for its dock.

use super::math::SizeLimits;
use crate::shell_windows::{
    COMMAND_PANEL_LABEL, ISLAND_PANEL_LABEL, PROCESS_MANAGER_LABEL, SEARCH_PANEL_LABEL,
    SETTINGS_PANEL_LABEL, SPEECH_HISTORY_PANEL_LABEL, TERMINAL_PANEL_LABEL,
};
use serde::Serialize;

/// Size range and default of one panel (logical px). `min <= default <= max`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct PanelBounds {
    pub min_width: u32,
    pub min_height: u32,
    pub max_width: u32,
    pub max_height: u32,
    pub default_width: u32,
    pub default_height: u32,
}

impl PanelBounds {
    pub(crate) fn limits(self) -> SizeLimits {
        SizeLimits {
            min_width: self.min_width,
            min_height: self.min_height,
            max_width: self.max_width,
            max_height: self.max_height,
        }
    }
}

struct Entry {
    label: &'static str,
    anchor_label: &'static str,
    bounds: PanelBounds,
}

const fn bounds(default: (u32, u32), min: (u32, u32), max: (u32, u32)) -> PanelBounds {
    PanelBounds {
        min_width: min.0,
        min_height: min.1,
        max_width: max.0,
        max_height: max.1,
        default_width: default.0,
        default_height: default.1,
    }
}

/// The seven panels the user can move and resize. The search panel counts only while it is centered.
const ENTRIES: [Entry; 7] = [
    Entry {
        label: TERMINAL_PANEL_LABEL,
        anchor_label: "Terminal",
        bounds: bounds((860, 520), (480, 240), (1600, 1000)),
    },
    Entry {
        label: COMMAND_PANEL_LABEL,
        anchor_label: "Commands",
        bounds: bounds((460, 420), (416, 320), (1200, 900)),
    },
    Entry {
        label: SETTINGS_PANEL_LABEL,
        anchor_label: "Settings",
        bounds: bounds((960, 640), (560, 400), (1400, 900)),
    },
    Entry {
        label: PROCESS_MANAGER_LABEL,
        anchor_label: "Processes",
        bounds: bounds((720, 520), (520, 360), (1400, 1000)),
    },
    Entry {
        label: SPEECH_HISTORY_PANEL_LABEL,
        anchor_label: "Mic",
        bounds: bounds((360, 430), (320, 280), (720, 900)),
    },
    Entry {
        label: ISLAND_PANEL_LABEL,
        anchor_label: "Island",
        bounds: bounds((380, 600), (380, 600), (1600, 1200)),
    },
    Entry {
        label: SEARCH_PANEL_LABEL,
        anchor_label: "screen center",
        bounds: bounds((720, 560), (420, 320), (1200, 900)),
    },
];

/// The labels, in table order.
#[cfg(test)]
pub(crate) fn labels() -> impl Iterator<Item = &'static str> {
    ENTRIES.iter().map(|entry| entry.label)
}

/// The static copy of `label` when it is a movable panel (callers never trust a label they got as a `String`).
pub(crate) fn canonical_label(label: &str) -> Option<&'static str> {
    ENTRIES
        .iter()
        .find(|entry| entry.label == label)
        .map(|entry| entry.label)
}

/// The size range of a movable panel.
pub(crate) fn bounds_for(label: &str) -> Option<PanelBounds> {
    ENTRIES
        .iter()
        .find(|entry| entry.label == label)
        .map(|entry| entry.bounds)
}

/// The name shown for the panel's dock ("Terminal", "screen center", ...).
pub(crate) fn anchor_label_for(label: &str) -> Option<&'static str> {
    ENTRIES
        .iter()
        .find(|entry| entry.label == label)
        .map(|entry| entry.anchor_label)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell_windows::LAZY_SPECS;

    #[test]
    fn bounds_are_ordered_and_defaults_fit() {
        for label in labels() {
            let b = bounds_for(label).unwrap();
            assert!(b.min_width <= b.default_width && b.default_width <= b.max_width);
            assert!(b.min_height <= b.default_height && b.default_height <= b.max_height);
        }
    }

    #[test]
    fn defaults_equal_the_lazy_window_sizes_except_search() {
        for label in labels().filter(|label| *label != SEARCH_PANEL_LABEL) {
            let spec = LAZY_SPECS
                .iter()
                .find(|spec| spec.label == label)
                .unwrap_or_else(|| panic!("{label} is lazy"));
            let b = bounds_for(label).unwrap();
            assert_eq!(
                (f64::from(b.default_width), f64::from(b.default_height)),
                (spec.width, spec.height),
                "{label}"
            );
        }
        assert!(LAZY_SPECS
            .iter()
            .all(|spec| spec.label != SEARCH_PANEL_LABEL));
    }

    #[test]
    fn unknown_labels_have_no_bounds() {
        assert!(bounds_for("top-bar").is_none());
        assert!(canonical_label("audio-panel").is_none());
        assert!(anchor_label_for("network-card").is_none());
        assert_eq!(labels().count(), 7);
    }
}
