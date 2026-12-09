//! Pure request model of the network card window: the finished card the top bar pushes, and its validation. `std`,
//! `serde` and `specta` only (no Win32, no crate paths), so `tests/network_card_model.rs` includes this file by path.
//! Rejection messages name the wire field and never echo the rejected text (it can be an SSID).

use serde::{Deserialize, Serialize};

pub const MAX_ROWS: usize = 8;
pub const MAX_TITLE_CHARS: usize = 96;
pub const MAX_SUBTITLE_CHARS: usize = 96;
pub const MAX_CHIP_CHARS: usize = 32;
pub const MAX_LABEL_CHARS: usize = 32;
pub const MAX_VALUE_CHARS: usize = 128;
pub const MAX_BARS: u8 = 4;

const KINDS: &[&str] = &[
    "wifi", "ethernet", "cellular", "other", "offline", "unknown",
];
const TONES: &[&str] = &["ok", "warn", "neutral"];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NetworkCardRow {
    pub label: String,
    pub value: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NetworkCardChip {
    pub tone: String,
    pub text: String,
    pub shield: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NetworkCard {
    pub kind: String,
    pub signal_bars: Option<u8>,
    pub title: String,
    pub subtitle: String,
    pub chip: Option<NetworkCardChip>,
    pub rows: Vec<NetworkCardRow>,
}

pub const FIT_MIN_HEIGHT_LOGICAL: f64 = 24.0;
pub const FIT_MAX_HEIGHT_LOGICAL: f64 = 360.0;

/// The card surface reports its measured height so the window hugs the visible card.
#[derive(Clone, Debug, PartialEq, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FitNetworkCardRequest {
    pub height_logical: f64,
}

/// `height_logical` clamped to the allowed range; non-finite values are rejected.
pub fn clamp_fit_height(height_logical: f64) -> Result<f64, String> {
    if !height_logical.is_finite() {
        return Err("heightLogical must be a finite number".to_string());
    }
    Ok(height_logical.clamp(FIT_MIN_HEIGHT_LOGICAL, FIT_MAX_HEIGHT_LOGICAL))
}

/// Height (physical px) for a show: an already visible window is never resized; a hidden one uses the remembered
/// fitted height, or `default` before the first fit.
pub fn show_height_physical(
    was_visible: bool,
    current: u32,
    remembered: Option<u32>,
    default: u32,
) -> u32 {
    if was_visible {
        current
    } else {
        remembered.unwrap_or(default)
    }
}

/// Payload of the `network-card:open` event: the card wrapped under one `card` key.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkCardOpenPayload {
    pub card: NetworkCard,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ShowNetworkCardRequest {
    /// The readout's left edge, CSS px relative to the top bar window.
    pub anchor_left: f64,
    pub anchor_width: f64,
    pub card: NetworkCard,
}

fn bounded(text: &str, min_one: bool, max_chars: usize) -> bool {
    let count = text.chars().count();
    (!min_one || count > 0) && count <= max_chars && !text.chars().any(char::is_control)
}

impl ShowNetworkCardRequest {
    pub fn validate(&self) -> Result<(), String> {
        if !self.anchor_left.is_finite() {
            return Err("anchorLeft must be a finite number".to_string());
        }
        if !self.anchor_width.is_finite() || self.anchor_width < 0.0 {
            return Err("anchorWidth must be a finite, non-negative number".to_string());
        }
        let card = &self.card;
        if !KINDS.contains(&card.kind.as_str()) {
            return Err("kind is not a known network card kind".to_string());
        }
        if card
            .signal_bars
            .is_some_and(|bars| !(1..=MAX_BARS).contains(&bars))
        {
            return Err("signalBars must be 1 to 4 or null".to_string());
        }
        if !bounded(&card.title, true, MAX_TITLE_CHARS) {
            return Err("title must be 1 to 96 printable characters".to_string());
        }
        if !bounded(&card.subtitle, false, MAX_SUBTITLE_CHARS) {
            return Err("subtitle must be at most 96 printable characters".to_string());
        }
        if let Some(chip) = &card.chip {
            if !TONES.contains(&chip.tone.as_str()) || !bounded(&chip.text, true, MAX_CHIP_CHARS) {
                return Err(
                    "chip must have a known tone and 1 to 32 printable characters".to_string(),
                );
            }
        }
        if card.rows.len() > MAX_ROWS {
            return Err("rows has too many entries".to_string());
        }
        for row in &card.rows {
            if !bounded(&row.label, true, MAX_LABEL_CHARS) {
                return Err("label must be 1 to 32 printable characters".to_string());
            }
            if !bounded(&row.value, true, MAX_VALUE_CHARS) {
                return Err("value must be 1 to 128 printable characters".to_string());
            }
        }
        Ok(())
    }
}
