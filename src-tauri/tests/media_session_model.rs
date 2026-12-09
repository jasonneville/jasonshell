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
        position_ms: None,
        duration_ms: None,
        position_updated_at_ms: None,
        can_seek: false,
        is_live: false,
        volume: None,
    }
}

const MS: i64 = 10_000;
const EPOCH: i64 = WINRT_TO_UNIX_EPOCH_TICKS;

#[test]
fn timeline_maps_ticks_to_ms_relative_to_start() {
    let t = timeline_from_ticks(
        5_000 * MS,
        215_000 * MS,
        65_000 * MS,
        EPOCH + 1_000 * MS,
        true,
    );
    assert_eq!(t.duration_ms, Some(210_000));
    assert_eq!(t.position_ms, Some(60_000));
    assert_eq!(t.position_updated_at_ms, Some(1_000.0));
    assert!(t.can_seek);
}

#[test]
fn timeline_unknown_or_live_has_no_duration_position_or_seek() {
    for (start, end) in [(0, 0), (10 * MS, 10 * MS), (100 * MS, 50 * MS), (0, 5_000)] {
        let t = timeline_from_ticks(start, end, 3 * MS, EPOCH + MS, true);
        assert_eq!(t.duration_ms, None, "{start}..{end}");
        assert_eq!(t.position_ms, None);
        assert_eq!(t.position_updated_at_ms, None);
        assert!(!t.can_seek, "no seek without a duration");
    }
}

#[test]
fn live_needs_no_range_and_a_running_position() {
    // No range + position past start: live.
    assert!(timeline_from_ticks(0, 0, 3 * MS, EPOCH + MS, false).is_live);
    assert!(timeline_from_ticks(10 * MS, 10 * MS, 11 * MS, 0, false).is_live);
    assert!(timeline_from_ticks(100 * MS, 50 * MS, 200 * MS, 0, true).is_live);
    // An app that never reports a timeline (0/0/0), or sits at start: not live.
    assert!(!timeline_from_ticks(0, 0, 0, 0, false).is_live);
    assert!(!timeline_from_ticks(10 * MS, 10 * MS, 10 * MS, 0, false).is_live);
    assert!(!timeline_from_ticks(10 * MS, 10 * MS, 5 * MS, 0, false).is_live);
    // A real range is never live, whatever the position.
    assert!(!timeline_from_ticks(0, 1_000 * MS, 500 * MS, EPOCH + MS, true).is_live);
    assert!(!timeline_from_ticks(0, 1_000 * MS, 0, EPOCH + MS, true).is_live);
    assert!(is_live_timeline(0, 0, 1) && !is_live_timeline(0, 1, 5));
}

#[test]
fn timeline_clamps_position_into_the_track() {
    let before = timeline_from_ticks(100 * MS, 1_100 * MS, 0, EPOCH + MS, true);
    assert_eq!(before.position_ms, Some(0));
    let after = timeline_from_ticks(0, 1_000 * MS, 9_999 * MS, EPOCH + MS, true);
    assert_eq!(after.position_ms, Some(1_000));
    let huge = timeline_from_ticks(0, i64::MAX, i64::MAX, EPOCH + MS, true);
    assert_eq!(huge.duration_ms, Some(u32::MAX));
    assert!(huge.position_ms.is_some());
}

#[test]
fn timeline_seek_flag_follows_the_app_and_unset_update_time_is_null() {
    let t = timeline_from_ticks(0, 1_000 * MS, 0, 0, false);
    assert!(!t.can_seek);
    assert_eq!(t.position_updated_at_ms, None, "a 1601 DateTime is unset");
    assert_eq!(t.duration_ms, Some(1_000));
}

#[test]
fn seek_target_clamps_and_rejects_bad_input() {
    assert_eq!(
        seek_target_ticks(7 * MS, Some(1_000), 250.0),
        Some(257 * MS)
    );
    assert_eq!(seek_target_ticks(0, Some(1_000), -5.0), Some(0));
    assert_eq!(seek_target_ticks(0, Some(1_000), 5_000.0), Some(1_000 * MS));
    assert_eq!(seek_target_ticks(0, None, 10.0), None);
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert_eq!(seek_target_ticks(0, Some(1_000), bad), None);
    }
}

#[test]
fn volume_percent_validation_and_clamping() {
    assert_eq!(percent_to_scalar(50.0), Some(0.5));
    assert_eq!(percent_to_scalar(-3.0), Some(0.0));
    assert_eq!(percent_to_scalar(250.0), Some(1.0));
    assert_eq!(percent_to_scalar(f64::NAN), None);
    assert_eq!(percent_to_scalar(f64::INFINITY), None);
    assert_eq!(scalar_to_percent(0.0), 0);
    assert_eq!(scalar_to_percent(0.555), 56);
    assert_eq!(scalar_to_percent(1.0), 100);
    assert_eq!(scalar_to_percent(7.0), 100);
    assert_eq!(scalar_to_percent(-1.0), 0);
    assert_eq!(scalar_to_percent(f32::NAN), 0);
}

#[test]
fn bare_and_short_ids_match_the_process_exe_stem_case_insensitively() {
    assert!(audio_session_matches("Spotify.exe", Some("spotify"), &[]));
    assert!(audio_session_matches("Chrome", Some("chrome"), &[]));
    assert!(audio_session_matches("msedge", Some("MSEdge"), &[]));
    assert!(audio_session_matches(
        "com.squirrel.Teams.Teams",
        Some("teams"),
        &[]
    ));
    assert!(!audio_session_matches("Spotify.exe", Some("chrome"), &[]));
    assert!(!audio_session_matches("Spotify.exe", None, &["spotify"]));
    assert!(!audio_session_matches("", Some("x"), &[]));
    assert!(!audio_session_matches(".exe", Some(""), &[]));
}

#[test]
fn packaged_ids_match_the_package_family_in_a_session_identifier() {
    let id = r"{0.0.0.00000000}.{guid}|\Device\HarddiskVolume3\Program Files\WindowsApps\SpotifyAB.SpotifyMusic_zpdnekdrzrea0\Spotify.exe%b{0}";
    let aumid = "SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify";
    assert!(audio_session_matches(aumid, None, &["other", id]));
    assert!(audio_session_matches(&aumid.to_uppercase(), None, &[id]));
    assert!(!audio_session_matches(
        aumid,
        Some("spotify"),
        &["unrelated"]
    ));
    assert!(!audio_session_matches("!App", Some("app"), &["anything"]));
}

#[test]
fn multiple_matches_report_the_first_active_else_the_first() {
    let v = |percent, active| VolumeReading {
        volume: MediaVolume {
            percent,
            muted: false,
        },
        active,
    };
    assert_eq!(
        pick_volume(&[v(10, false), v(20, true), v(30, true)])
            .unwrap()
            .percent,
        20
    );
    assert_eq!(
        pick_volume(&[v(10, false), v(20, false)]).unwrap().percent,
        10
    );
    assert_eq!(pick_volume(&[]), None);
}

#[test]
fn timeline_and_volume_serialise_camel_case_and_stay_far_under_the_cap() {
    let mut s = session();
    s.position_ms = Some(60_000);
    s.duration_ms = Some(210_000);
    s.position_updated_at_ms = Some(1_700_000_000_123.0);
    s.can_seek = true;
    s.volume = Some(MediaVolume {
        percent: 42,
        muted: true,
    });
    let value = serde_json::to_value(MediaSnapshot { session: Some(s) }).unwrap();
    let s = &value["session"];
    assert_eq!(s["positionMs"], json!(60_000));
    assert_eq!(s["durationMs"], json!(210_000));
    assert_eq!(s["positionUpdatedAtMs"], json!(1_700_000_000_123.0));
    assert_eq!(s["canSeek"], json!(true));
    assert_eq!(s["isLive"], json!(false));
    assert_eq!(s["volume"], json!({"percent": 42, "muted": true}));
    let empty = serde_json::to_value(MediaSnapshot {
        session: Some(session()),
    })
    .unwrap();
    for key in ["positionMs", "durationMs", "positionUpdatedAtMs", "volume"] {
        assert!(empty["session"][key].is_null(), "{key} is present and null");
        assert!(empty["session"].as_object().unwrap().contains_key(key));
    }
    assert!(serde_json::to_string(&value).unwrap().len() < 16 * 1024);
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
            "status": "playing", "canPlayPause": true, "canNext": true, "canPrevious": false,
            "positionMs": null, "durationMs": null, "positionUpdatedAtMs": null, "canSeek": false, "isLive": false, "volume": null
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
    assert!(value["session"]
        .as_object()
        .unwrap()
        .contains_key("artPalette"));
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
