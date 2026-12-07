//! Pure model of the `media` feed topic: wire types and the selection/sanitising rules. `std` + `serde` (+ the
//! `specta` derive for the bindings) only, so it is testable without WinRT.

use serde::Serialize;

/// Longest title/artist/album/app text sent to the renderer, in characters.
pub const MAX_TEXT_CHARS: usize = 200;

/// GSMTC `PlaybackStatus`, lowercase on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "lowercase")]
pub enum MediaStatus {
    Closed,
    Opened,
    Changing,
    Stopped,
    Playing,
    Paused,
    Unknown,
}

/// Maps the raw GSMTC `PlaybackStatus` value; anything outside 0..=5 is `Unknown`.
pub fn status_from_raw(raw: i32) -> MediaStatus {
    match raw {
        0 => MediaStatus::Closed,
        1 => MediaStatus::Opened,
        2 => MediaStatus::Changing,
        3 => MediaStatus::Stopped,
        4 => MediaStatus::Playing,
        5 => MediaStatus::Paused,
        _ => MediaStatus::Unknown,
    }
}

/// Two colours of the album art as lowercase `#rrggbb`, for the island panel's duotone backdrop.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ArtPalette {
    pub dominant: String,
    pub secondary: String,
}

/// The chosen session as the top bar renders it. `album` is always serialised (`null` when absent). `app_icon_url`
/// and `art_url` are icon-store URLs, `""` when there is none; `art_palette` is `null` without readable art.
#[derive(Debug, Clone, PartialEq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct MediaSession {
    pub app_name: String,
    pub app_icon_url: String,
    pub art_url: String,
    pub art_palette: Option<ArtPalette>,
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub status: MediaStatus,
    pub can_play_pause: bool,
    pub can_next: bool,
    pub can_previous: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct MediaSnapshot {
    pub session: Option<MediaSession>,
}

/// Strips control characters, trims, and caps at `max` characters (never splits a code point).
pub fn sanitize_text(text: &str, max: usize) -> String {
    let cleaned: String = text.chars().filter(|c| !c.is_control()).collect();
    cleaned.trim().chars().take(max).collect()
}

/// One listed session: its app-model id and playback status.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub id: String,
    pub status: MediaStatus,
}

/// The current session if still listed, else the first playing one, else the first, else none.
pub fn choose_session<'a>(current: Option<&str>, sessions: &'a [Candidate]) -> Option<&'a str> {
    current
        .and_then(|id| sessions.iter().find(|c| c.id == id))
        .or_else(|| sessions.iter().find(|c| c.status == MediaStatus::Playing))
        .or_else(|| sessions.first())
        .map(|c| c.id.as_str())
}

/// Friendly app name from a source app-model id: text after the last `!`, without a trailing `.exe`
/// (any case), then the last `.`-separated segment.
pub fn display_app_name(app_id: &str) -> String {
    let tail = app_id.rsplit('!').next().unwrap_or(app_id);
    let len = tail.len();
    let stem = if len >= 4
        && tail.is_char_boundary(len - 4)
        && tail[len - 4..].eq_ignore_ascii_case(".exe")
    {
        &tail[..len - 4]
    } else {
        tail
    };
    stem.rsplit('.').next().unwrap_or(stem).to_string()
}
