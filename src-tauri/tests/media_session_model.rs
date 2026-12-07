//! PRD-33 media now-playing: the pure, Win32-free model of the `media` feed topic.
//! RED until `src-tauri/src/media_session/model.rs` exists.
//!
//! # Seam the production code must provide
//!
//! `src-tauri/src/media_session/model.rs` is `std` + `serde` only (no `crate::`, no `windows`), so this test
//! includes it by path like the other pure contracts. `media_session.rs` declares `mod model;`, owns the WinRT
//! (GlobalSystemMediaTransportControls) reads and feeds raw values to these items. Required API (all `pub`):
//!
//! * `MediaStatus` enum (`Debug + Clone + Copy + PartialEq + Eq + Serialize`), variants `Playing`, `Paused`,
//!   `Stopped`, `Changing`, `Closed`, `Opened`, `Unknown`; wire form is the lowercase variant name.
//! * `status_from_raw(i32) -> MediaStatus` (GSMTC PlaybackStatus: 0 Closed, 1 Opened, 2 Changing, 3 Stopped,
//!   4 Playing, 5 Paused; any other value is `Unknown`).
//! * `MediaSession { app_name: String, title: String, artist: String, album: Option<String>, status: MediaStatus,
//!   can_play_pause: bool, can_next: bool, can_previous: bool }` and `MediaSnapshot { session: Option<MediaSession> }`
//!   (`Debug + Clone + PartialEq + Serialize`), camelCase on the wire; `album: None` serialises as `null`
//!   (the key is always present).
//! * `MAX_TEXT_CHARS: usize = 200`; `sanitize_text(&str, usize) -> String`: strips control characters, trims, caps
//!   at `max` chars on char boundaries (never panics on multi-byte text).
//! * `Candidate { id: String, status: MediaStatus }` and
//!   `choose_session<'a>(current: Option<&str>, sessions: &'a [Candidate]) -> Option<&'a str>`: the current session
//!   if it is still listed, else the first `Playing`, else the first, else `None`.
//! * `display_app_name(&str) -> String`: take the text after the last `!`, strip a trailing `.exe`
//!   (case-insensitive), then keep the last `.`-separated segment.
#![allow(dead_code)]
#[path = "../src/media_session/model.rs"]
mod model;

use model::*;
use serde_json::json;

fn cand(id: &str, status: MediaStatus) -> Candidate {
    Candidate {
        id: id.to_string(),
        status,
    }
}

fn session() -> MediaSession {
    MediaSession {
        app_name: "Spotify".into(),
        app_icon_url: String::new(),
        art_url: String::new(),
        art_palette: None,
        title: "Song".into(),
        artist: "Artist".into(),
        album: Some("Album".into()),
        status: MediaStatus::Playing,
        can_play_pause: true,
        can_next: true,
        can_previous: false,
    }
}

#[test]
fn status_from_raw_maps_every_gsmtc_playback_status() {
    assert_eq!(status_from_raw(0), MediaStatus::Closed);
    assert_eq!(status_from_raw(1), MediaStatus::Opened);
    assert_eq!(status_from_raw(2), MediaStatus::Changing);
    assert_eq!(status_from_raw(3), MediaStatus::Stopped);
    assert_eq!(status_from_raw(4), MediaStatus::Playing);
    assert_eq!(status_from_raw(5), MediaStatus::Paused);
}

#[test]
fn status_from_raw_out_of_range_is_unknown() {
    for raw in [-1, 6, 7, 99, i32::MIN, i32::MAX] {
        assert_eq!(status_from_raw(raw), MediaStatus::Unknown, "{raw}");
    }
}

#[test]
fn status_wire_names_are_lowercase() {
    let cases = [
        (MediaStatus::Playing, "playing"),
        (MediaStatus::Paused, "paused"),
        (MediaStatus::Stopped, "stopped"),
        (MediaStatus::Changing, "changing"),
        (MediaStatus::Closed, "closed"),
        (MediaStatus::Opened, "opened"),
        (MediaStatus::Unknown, "unknown"),
    ];
    for (status, wire) in cases {
        assert_eq!(serde_json::to_value(status).unwrap(), json!(wire));
    }
}

#[test]
fn snapshot_wire_shape_is_camel_case_with_a_null_album_key() {
    let value = serde_json::to_value(MediaSnapshot {
        session: Some(session()),
    })
    .unwrap();
    assert_eq!(
        value,
        json!({"session": {
            "appName": "Spotify", "appIconUrl": "", "artUrl": "", "artPalette": null, "title": "Song", "artist": "Artist", "album": "Album",
            "status": "playing", "canPlayPause": true, "canNext": true, "canPrevious": false
        }})
    );
    let mut no_album = session();
    no_album.album = None;
    let value = serde_json::to_value(MediaSnapshot {
        session: Some(no_album),
    })
    .unwrap();
    assert!(value["session"]["album"].is_null());
    assert!(value["session"].as_object().unwrap().contains_key("album"));
}

#[test]
fn art_fields_serialise_camel_case_and_the_palette_keeps_both_lowercase_hex_colours() {
    let icon = "http://icon.localhost/0123456789abcdef0123456789abcdef";
    let art = "http://icon.localhost/fedcba9876543210fedcba9876543210";
    let mut with_art = session();
    with_art.app_icon_url = icon.into();
    with_art.art_url = art.into();
    with_art.art_palette = Some(ArtPalette {
        dominant: "#aa3322".into(),
        secondary: "#11080a".into(),
    });
    let value = serde_json::to_value(MediaSnapshot {
        session: Some(with_art),
    })
    .unwrap();
    let s = &value["session"];
    assert_eq!(s["appIconUrl"], json!(icon));
    assert_eq!(s["artUrl"], json!(art));
    assert_eq!(
        s["artPalette"],
        json!({"dominant": "#aa3322", "secondary": "#11080a"})
    );
    let obj = s.as_object().unwrap();
    for key in ["appIconUrl", "artUrl", "artPalette"] {
        assert!(obj.contains_key(key), "`{key}` must always be on the wire");
    }
    assert!(
        !obj.contains_key("app_icon_url") && !obj.contains_key("art_palette"),
        "snake_case keys must not leak"
    );
}

#[test]
fn a_missing_palette_serialises_as_null_not_an_absent_key() {
    let value = serde_json::to_value(MediaSnapshot {
        session: Some(session()),
    })
    .unwrap();
    assert!(value["session"]["artPalette"].is_null());
    assert!(value["session"].as_object().unwrap().contains_key("artPalette"));
}

#[test]
fn an_empty_snapshot_serialises_as_a_null_session() {
    assert_eq!(
        serde_json::to_value(MediaSnapshot { session: None }).unwrap(),
        json!({"session": null})
    );
}

#[test]
fn sanitize_text_trims_and_strips_control_characters() {
    assert_eq!(sanitize_text("  Hello  ", 200), "Hello");
    assert_eq!(sanitize_text("a\nb\tc\r", 200), "abc");
    assert_eq!(sanitize_text("\u{0}\u{7}x\u{1b}[0m\u{7f}", 200), "x[0m");
    assert_eq!(sanitize_text("", 200), "");
    assert_eq!(sanitize_text("   \n\t ", 200), "");
}

#[test]
fn sanitize_text_caps_on_char_boundaries_and_never_panics_on_multibyte() {
    assert_eq!(MAX_TEXT_CHARS, 200);
    let long = "x".repeat(500);
    assert_eq!(
        sanitize_text(&long, MAX_TEXT_CHARS).chars().count(),
        MAX_TEXT_CHARS
    );
    let exact = "y".repeat(200);
    assert_eq!(sanitize_text(&exact, MAX_TEXT_CHARS), exact);
    assert_eq!(sanitize_text("abcdef", 3), "abc");
    assert_eq!(sanitize_text("abc", 0), "");
    // 4-byte and 3-byte code points: cutting by bytes would split them.
    let emoji = "\u{1F3B5}".repeat(300);
    let cut = sanitize_text(&emoji, MAX_TEXT_CHARS);
    assert_eq!(cut.chars().count(), 200);
    assert!(cut.chars().all(|c| c == '\u{1F3B5}'));
    assert_eq!(
        sanitize_text("\u{65E5}\u{672C}\u{8A9E}", 2),
        "\u{65E5}\u{672C}"
    );
}

#[test]
fn choose_session_prefers_the_current_one_even_when_paused() {
    let sessions = [
        cand("a", MediaStatus::Playing),
        cand("b", MediaStatus::Paused),
    ];
    assert_eq!(choose_session(Some("b"), &sessions), Some("b"));
    assert_eq!(choose_session(Some("a"), &sessions), Some("a"));
}

#[test]
fn choose_session_falls_back_to_first_playing_then_first() {
    let sessions = [
        cand("a", MediaStatus::Paused),
        cand("b", MediaStatus::Playing),
        cand("c", MediaStatus::Playing),
    ];
    assert_eq!(choose_session(None, &sessions), Some("b"));
    assert_eq!(
        choose_session(Some("gone"), &sessions),
        Some("b"),
        "a current id that is no longer listed is ignored"
    );
    let idle = [
        cand("x", MediaStatus::Stopped),
        cand("y", MediaStatus::Paused),
    ];
    assert_eq!(choose_session(None, &idle), Some("x"));
}

#[test]
fn choose_session_with_no_sessions_is_none() {
    assert_eq!(choose_session(None, &[]), None);
    assert_eq!(choose_session(Some("a"), &[]), None);
}

#[test]
fn display_app_name_rule_is_pinned() {
    for (raw, shown) in [
        ("Spotify.exe", "Spotify"),
        ("spotify.EXE", "spotify"),
        (
            "Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic",
            "ZuneMusic",
        ),
        ("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify", "Spotify"),
        ("chrome.exe", "chrome"),
        ("MSEdge", "MSEdge"),
        ("vlc.exe", "vlc"),
    ] {
        assert_eq!(display_app_name(raw), shown, "{raw}");
    }
}

#[test]
fn display_app_name_tolerates_empty_and_odd_input() {
    let _ = display_app_name("");
    let _ = display_app_name("!");
    let _ = display_app_name(".exe");
    assert_eq!(display_app_name("\u{65E5}\u{672C}.exe"), "\u{65E5}\u{672C}");
}
