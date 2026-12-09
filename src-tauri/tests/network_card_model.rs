//! Network card window: validation of the show request the top bar sends (pure, Win32-free). RED until
//! `src-tauri/src/network_card/model.rs` exists.
//!
//! # Seam the production code must provide (pinned here; implement EXACTLY these names/signatures)
//!
//! `src-tauri/src/network_card/model.rs` is `std` + `serde` + `specta` only (no `crate::`, no `tauri`, no `windows`);
//! this test includes it by path. `network_card.rs` declares `mod model;` and calls `request.validate()` before it touches
//! any window. All types derive `Clone + Debug + PartialEq + Serialize + Deserialize + specta::Type`, use
//! `#[serde(rename_all = "camelCase")]` and `#[serde(deny_unknown_fields)]` (the card is a pure view of a finished
//! model: an unknown key is a contract violation, never silently dropped).
//!
//! * `NetworkCardRow { label: String, value: String }`
//! * `NetworkCardChip { tone: String, text: String, shield: bool }`
//! * `NetworkCard { kind: String, signal_bars: Option<u8>, title: String, subtitle: String,
//!   chip: Option<NetworkCardChip>, rows: Vec<NetworkCardRow> }`   (`signalBars` / `chip` are explicit `null` on the wire)
//! * `ShowNetworkCardRequest { anchor_left: f64, anchor_width: f64, card: NetworkCard }`
//! * `impl ShowNetworkCardRequest { pub fn validate(&self) -> Result<(), String> }`
//!   - the `Err` text names the offending wire field (`kind`, `signalBars`, `title`, `subtitle`, `chip`, `rows`,
//!     `label`, `value`, `anchorLeft`, `anchorWidth`) and never echoes the rejected text itself;
//!   - `kind` in {wifi, ethernet, cellular, other, offline, unknown};
//!   - `signal_bars` is `None` or `Some(1..=4)`;
//!   - `title` non-empty and <= 96 chars; `subtitle` <= 96 chars;
//!   - `chip`: `tone` in {ok, warn, neutral}, `text` non-empty and <= 32 chars;
//!   - `rows`: at most 8 (the model never emits more; Wi-Fi is the widest card); `label` non-empty <= 32 chars; `value` non-empty <= 128 chars (all counted in chars);
//!   - no control character (`char::is_control`, so no newline or tab either) in any string;
//!   - `anchor_left` and `anchor_width` finite (no NaN or infinity), `anchor_width >= 0`.
//! * `NetworkCardOpenPayload { card: NetworkCard }` (same derives, camelCase): the EXACT payload of the `network-card:open` event.
//!   `tests/fixtures/network-card-open-payload.json` is the single shared wire fixture: Rust must serialise to it and the
//!   renderer test feeds it verbatim to the surface (a bare card instead of `{ card }` once shipped and nothing noticed).
//! * `FitNetworkCardRequest { height_logical: f64 }` (`Deserialize`, camelCase, deny_unknown_fields, `specta::Type`); consts
//!   `FIT_MIN_HEIGHT_LOGICAL: f64 = 24.0`, `FIT_MAX_HEIGHT_LOGICAL: f64 = 360.0`;
//!   `pub fn clamp_fit_height(height_logical: f64) -> Result<f64, String>`: `Err` (naming `heightLogical`) for NaN/infinity, otherwise
//!   the value clamped to [24, 360]. `fit_network_card` calls it before resizing.
//! * `pub fn show_height_physical(was_visible: bool, current: u32, remembered: Option<u32>, default: u32) -> u32`: the window height (physical
//!   px) a show applies. Already visible -> `current` (a re-send never resizes); hidden with a remembered fitted height -> `remembered`;
//!   hidden with none -> `default`. (`network_card.rs` keeps the last fitted height in `static FITTED_HEIGHT`.)
//! * `pub const MAX_ROWS: usize = 8`, `MAX_TITLE_CHARS: usize = 96`, `MAX_SUBTITLE_CHARS: usize = 96`,
//!   `MAX_CHIP_CHARS: usize = 32`, `MAX_LABEL_CHARS: usize = 32`, `MAX_VALUE_CHARS: usize = 128`.
#![allow(dead_code)]

#[path = "../src/network_card/model.rs"]
mod model;

use model::*;
use serde_json::json;

fn row(label: &str, value: &str) -> NetworkCardRow {
    NetworkCardRow {
        label: label.to_string(),
        value: value.to_string(),
    }
}

fn card() -> NetworkCard {
    NetworkCard {
        kind: "wifi".to_string(),
        signal_bars: Some(4),
        title: "Home-5G".to_string(),
        subtitle: "Connected".to_string(),
        chip: Some(NetworkCardChip {
            tone: "neutral".to_string(),
            text: "WPA3".to_string(),
            shield: true,
        }),
        rows: vec![
            row("Band / ch", "5 GHz · 44"),
            row("DNS", "1.1.1.1, 8.8.8.8"),
        ],
    }
}

fn request(card: NetworkCard) -> ShowNetworkCardRequest {
    ShowNetworkCardRequest {
        anchor_left: 1180.0,
        anchor_width: 18.0,
        card,
    }
}

fn err_of(card: NetworkCard) -> String {
    request(card).validate().expect_err("must be rejected")
}

#[test]
fn constants_match_the_contract() {
    assert_eq!(MAX_ROWS, 8);
    assert_eq!(MAX_TITLE_CHARS, 96);
    assert_eq!(MAX_SUBTITLE_CHARS, 96);
    assert_eq!(MAX_CHIP_CHARS, 32);
    assert_eq!(MAX_LABEL_CHARS, 32);
    assert_eq!(MAX_VALUE_CHARS, 128);
}

#[test]
fn a_complete_request_is_valid_and_the_wire_shape_is_camel_case_with_explicit_nulls() {
    assert_eq!(request(card()).validate(), Ok(()));
    let parsed: ShowNetworkCardRequest = serde_json::from_value(json!({
        "anchorLeft": 1180.0,
        "anchorWidth": 18.0,
        "card": {
            "kind": "offline",
            "signalBars": null,
            "title": "Offline",
            "subtitle": "No connection",
            "chip": null,
            "rows": [{ "label": "Last network", "value": "Home-5G" }]
        }
    }))
    .unwrap();
    assert_eq!(parsed.validate(), Ok(()));
    assert_eq!(parsed.card.signal_bars, None);
    assert_eq!(parsed.card.chip, None);
    let back = serde_json::to_value(&request(card())).unwrap();
    assert_eq!(back["anchorLeft"], json!(1180.0));
    assert_eq!(back["card"]["signalBars"], json!(4));
    assert_eq!(
        back["card"]["chip"],
        json!({ "tone": "neutral", "text": "WPA3", "shield": true })
    );
}

#[test]
fn unknown_keys_and_missing_keys_are_rejected_at_deserialisation() {
    let base = json!({ "anchorLeft": 1.0, "anchorWidth": 2.0, "card": { "kind": "wifi", "signalBars": null, "title": "t", "subtitle": "s", "chip": null, "rows": [] } });
    assert!(serde_json::from_value::<ShowNetworkCardRequest>(base.clone()).is_ok());
    let mut extra = base.clone();
    extra["extra"] = json!(1);
    assert!(serde_json::from_value::<ShowNetworkCardRequest>(extra).is_err());
    let mut nested = base.clone();
    nested["card"]["bssid"] = json!("aa:bb");
    assert!(serde_json::from_value::<ShowNetworkCardRequest>(nested).is_err());
    let mut row_extra = base.clone();
    row_extra["card"]["rows"] = json!([{ "label": "a", "value": "b", "mac": "x" }]);
    assert!(serde_json::from_value::<ShowNetworkCardRequest>(row_extra).is_err());
    let mut missing = base.clone();
    missing["card"].as_object_mut().unwrap().remove("title");
    assert!(serde_json::from_value::<ShowNetworkCardRequest>(missing).is_err());
    let mut bars_string = base;
    bars_string["card"]["signalBars"] = json!("4");
    assert!(serde_json::from_value::<ShowNetworkCardRequest>(bars_string).is_err());
}

#[test]
fn every_kind_in_the_set_is_accepted_and_anything_else_is_rejected() {
    for kind in [
        "wifi", "ethernet", "cellular", "other", "offline", "unknown",
    ] {
        let mut c = card();
        c.kind = kind.to_string();
        assert_eq!(request(c).validate(), Ok(()), "{kind}");
    }
    for kind in ["", "WIFI", "satellite", "wifi ", "lan"] {
        let mut c = card();
        c.kind = kind.to_string();
        assert!(err_of(c).contains("kind"), "{kind:?}");
    }
}

#[test]
fn signal_bars_are_none_or_one_to_four() {
    for bars in [None, Some(1), Some(2), Some(3), Some(4)] {
        let mut c = card();
        c.signal_bars = bars;
        assert_eq!(request(c).validate(), Ok(()), "{bars:?}");
    }
    for bars in [0u8, 5, 100, 255] {
        let mut c = card();
        c.signal_bars = Some(bars);
        assert!(err_of(c).contains("signalBars"), "{bars}");
    }
}

#[test]
fn title_and_subtitle_are_bounded_in_chars_and_the_title_is_required() {
    let mut c = card();
    c.title = "é".repeat(MAX_TITLE_CHARS);
    assert_eq!(
        request(c).validate(),
        Ok(()),
        "96 multibyte chars is fine: the limit counts chars, not bytes"
    );
    let mut c = card();
    c.title = "a".repeat(MAX_TITLE_CHARS + 1);
    assert!(err_of(c).contains("title"));
    let mut c = card();
    c.title = String::new();
    assert!(err_of(c).contains("title"));
    let mut c = card();
    c.subtitle = "b".repeat(MAX_SUBTITLE_CHARS);
    assert_eq!(request(c).validate(), Ok(()));
    let mut c = card();
    c.subtitle = "b".repeat(MAX_SUBTITLE_CHARS + 1);
    assert!(err_of(c).contains("subtitle"));
}

#[test]
fn the_chip_is_optional_with_a_known_tone_and_bounded_text() {
    let mut c = card();
    c.chip = None;
    assert_eq!(request(c).validate(), Ok(()));
    for tone in ["ok", "warn", "neutral"] {
        let mut c = card();
        c.chip = Some(NetworkCardChip {
            tone: tone.to_string(),
            text: "Online".to_string(),
            shield: false,
        });
        assert_eq!(request(c).validate(), Ok(()), "{tone}");
    }
    for tone in ["", "err", "OK", "danger"] {
        let mut c = card();
        c.chip = Some(NetworkCardChip {
            tone: tone.to_string(),
            text: "Online".to_string(),
            shield: false,
        });
        assert!(err_of(c).contains("chip"), "{tone:?}");
    }
    let mut c = card();
    c.chip = Some(NetworkCardChip {
        tone: "ok".to_string(),
        text: "x".repeat(MAX_CHIP_CHARS),
        shield: false,
    });
    assert_eq!(request(c).validate(), Ok(()));
    let mut c = card();
    c.chip = Some(NetworkCardChip {
        tone: "ok".to_string(),
        text: "x".repeat(MAX_CHIP_CHARS + 1),
        shield: false,
    });
    assert!(err_of(c).contains("chip"));
    let mut c = card();
    c.chip = Some(NetworkCardChip {
        tone: "ok".to_string(),
        text: String::new(),
        shield: false,
    });
    assert!(err_of(c).contains("chip"));
}

#[test]
fn rows_are_capped_at_eight_with_bounded_non_empty_label_and_value() {
    let mut c = card();
    c.rows = (0..MAX_ROWS).map(|i| row(&format!("L{i}"), "v")).collect();
    assert_eq!(request(c).validate(), Ok(()));
    let mut c = card();
    c.rows = (0..=MAX_ROWS).map(|i| row(&format!("L{i}"), "v")).collect();
    assert!(err_of(c).contains("rows"));
    let mut c = card();
    c.rows = vec![];
    assert_eq!(request(c).validate(), Ok(()), "header-only card");
    let mut c = card();
    c.rows = vec![row(
        &"l".repeat(MAX_LABEL_CHARS),
        &"v".repeat(MAX_VALUE_CHARS),
    )];
    assert_eq!(request(c).validate(), Ok(()));
    let mut c = card();
    c.rows = vec![row(&"l".repeat(MAX_LABEL_CHARS + 1), "v")];
    assert!(err_of(c).contains("label"));
    let mut c = card();
    c.rows = vec![row("l", &"v".repeat(MAX_VALUE_CHARS + 1))];
    assert!(err_of(c).contains("value"));
    let mut c = card();
    c.rows = vec![row("", "v")];
    assert!(err_of(c).contains("label"));
    let mut c = card();
    c.rows = vec![row("l", "")];
    assert!(err_of(c).contains("value"));
}

#[test]
fn control_characters_are_rejected_in_every_string_but_ordinary_unicode_is_fine() {
    for bad in [
        "a\nb",
        "a\tb",
        "a\u{0}b",
        "a\u{7f}b",
        "a\u{1b}[31mb",
        "a\rb",
    ] {
        let mut c = card();
        c.title = bad.to_string();
        assert!(err_of(c).contains("title"), "title {bad:?}");
        let mut c = card();
        c.subtitle = bad.to_string();
        assert!(err_of(c).contains("subtitle"), "subtitle {bad:?}");
        let mut c = card();
        c.chip = Some(NetworkCardChip {
            tone: "ok".to_string(),
            text: bad.to_string(),
            shield: false,
        });
        assert!(err_of(c).contains("chip"), "chip {bad:?}");
        let mut c = card();
        c.rows = vec![row(bad, "v")];
        assert!(err_of(c).contains("label"), "label {bad:?}");
        let mut c = card();
        c.rows = vec![row("l", bad)];
        assert!(err_of(c).contains("value"), "value {bad:?}");
    }
    let mut c = card();
    c.title = "Café ☕ 日本語 · 5 GHz".to_string();
    assert_eq!(request(c).validate(), Ok(()));
}

#[test]
fn rejection_messages_never_echo_the_rejected_text() {
    let mut c = card();
    c.title = "SECRET-SSID\nline".to_string();
    assert!(!err_of(c).contains("SECRET-SSID"));
    let mut c = card();
    c.rows = vec![row("Adapter", &"SECRET-DESC".repeat(30))];
    assert!(!err_of(c).contains("SECRET-DESC"));
}

#[test]
fn anchors_must_be_finite_and_the_width_non_negative() {
    for (left, width) in [(0.0, 0.0), (-40.0, 10.0), (1180.5, 18.25), (10_000.0, 1.0)] {
        let mut r = request(card());
        r.anchor_left = left;
        r.anchor_width = width;
        assert_eq!(r.validate(), Ok(()), "{left} {width}");
    }
    for left in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let mut r = request(card());
        r.anchor_left = left;
        assert!(r.validate().unwrap_err().contains("anchorLeft"), "{left}");
    }
    for width in [f64::NAN, f64::INFINITY, -1.0] {
        let mut r = request(card());
        r.anchor_width = width;
        assert!(r.validate().unwrap_err().contains("anchorWidth"), "{width}");
    }
}

#[test]
fn the_open_event_payload_wraps_the_card_under_a_single_card_key() {
    let payload = NetworkCardOpenPayload { card: card() };
    let value = serde_json::to_value(&payload).unwrap();
    let object = value.as_object().expect("an object");
    assert_eq!(
        object.keys().collect::<Vec<_>>(),
        ["card"],
        "exactly one top-level key"
    );
    assert_eq!(value["card"], serde_json::to_value(card()).unwrap());
    assert_eq!(value["card"]["title"], json!("Home-5G"));
    assert_eq!(value["card"]["signalBars"], json!(4));
    assert!(
        value.get("title").is_none(),
        "the card fields are not at the top level"
    );
}

#[test]
fn the_open_event_payload_serialises_to_the_shared_fixture_the_renderer_consumes() {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../tests/fixtures/network-card-open-payload.json");
    let fixture: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).expect("shared fixture exists"))
            .expect("fixture parses");
    let card = NetworkCard {
        kind: "wifi".to_string(),
        signal_bars: Some(3),
        title: "Home-5G".to_string(),
        subtitle: "Connected · 26 m".to_string(),
        chip: Some(NetworkCardChip {
            tone: "neutral".to_string(),
            text: "WPA3".to_string(),
            shield: true,
        }),
        rows: vec![
            row("Band / ch", "5 GHz · 44"),
            row("Standard", "Wi-Fi 6"),
            row("Link speed", "866 Mbps"),
            row("IPv4", "192.168.1.23/24"),
            row("IPv6", "2001:db8:85a3:8d3:1319:8a2e:370:7348"),
            row("Gateway", "192.168.1.1"),
            row("DNS", "1.1.1.1, 8.8.8.8"),
            row("Adapter", "Intel(R) Wi-Fi 6 AX201 160MHz"),
        ],
    };
    assert_eq!(
        serde_json::to_value(NetworkCardOpenPayload { card: card.clone() }).unwrap(),
        fixture
    );
    // The fixture is also a card Rust accepts end to end (same values the top bar would send).
    let request = ShowNetworkCardRequest {
        anchor_left: 0.0,
        anchor_width: 0.0,
        card,
    };
    assert_eq!(request.validate(), Ok(()));
    assert!(
        fixture.get("card").is_some() && fixture.get("kind").is_none(),
        "wrapped in {{ card }}, never the bare card"
    );
}

#[test]
fn fit_height_is_finite_checked_and_clamped_to_the_card_bounds() {
    assert_eq!(FIT_MIN_HEIGHT_LOGICAL, 24.0);
    assert_eq!(FIT_MAX_HEIGHT_LOGICAL, 360.0);
    assert_eq!(clamp_fit_height(180.5), Ok(180.5));
    assert_eq!(clamp_fit_height(24.0), Ok(24.0));
    assert_eq!(clamp_fit_height(360.0), Ok(360.0));
    assert_eq!(clamp_fit_height(0.0), Ok(24.0));
    assert_eq!(clamp_fit_height(-50.0), Ok(24.0));
    assert_eq!(clamp_fit_height(361.0), Ok(360.0));
    assert_eq!(clamp_fit_height(1.0e9), Ok(360.0));
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert!(
            clamp_fit_height(bad).unwrap_err().contains("heightLogical"),
            "{bad}"
        );
    }
}

#[test]
fn the_fit_request_wire_shape_is_strict() {
    let ok: FitNetworkCardRequest =
        serde_json::from_value(json!({ "heightLogical": 143.0 })).unwrap();
    assert_eq!(ok.height_logical, 143.0);
    assert!(serde_json::from_value::<FitNetworkCardRequest>(
        json!({ "heightLogical": 1.0, "width": 2 })
    )
    .is_err());
    assert!(serde_json::from_value::<FitNetworkCardRequest>(json!({})).is_err());
    assert!(
        serde_json::from_value::<FitNetworkCardRequest>(json!({ "heightLogical": "tall" }))
            .is_err()
    );
}

#[test]
fn a_show_never_resizes_a_visible_card_and_a_fresh_show_reuses_the_last_fit() {
    assert_eq!(
        show_height_physical(true, 180, Some(220), 360),
        180,
        "visible: keep the current fitted height"
    );
    assert_eq!(show_height_physical(true, 180, None, 360), 180);
    assert_eq!(
        show_height_physical(false, 360, Some(220), 360),
        220,
        "hidden + remembered fit"
    );
    assert_eq!(
        show_height_physical(false, 90, Some(220), 360),
        220,
        "the stale window height is ignored"
    );
    assert_eq!(
        show_height_physical(false, 90, None, 360),
        360,
        "hidden + nothing remembered: the default"
    );
}
