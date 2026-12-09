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
    /// Elapsed time at `position_updated_at_ms`; `null` for an unknown or live timeline.
    pub position_ms: Option<u32>,
    /// Track length; `null` when the app reports no usable range (live stream, nothing loaded).
    pub duration_ms: Option<u32>,
    /// Wall-clock Unix epoch ms of the timeline's last update, so the renderer can extrapolate while playing.
    pub position_updated_at_ms: Option<f64>,
    /// The app accepts seeks and the duration is known.
    pub can_seek: bool,
    /// A live stream: no timeline range but a running position (see [`is_live_timeline`]). `false` for an app that
    /// reports no timeline at all.
    pub is_live: bool,
    /// The media app's own mixer volume; `null` when no audio session matches the app.
    pub volume: Option<MediaVolume>,
}

/// The source app's Windows per-app mixer state: `percent` is an integer in `0..=100`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct MediaVolume {
    pub percent: u8,
    pub muted: bool,
}

/// Ticks (100 ns) between 1601-01-01 (WinRT `DateTime` epoch) and 1970-01-01.
pub const WINRT_TO_UNIX_EPOCH_TICKS: i64 = 116_444_736_000_000_000;
const TICKS_PER_MS: i64 = 10_000;

/// The timeline part of a session, derived from the raw GSMTC values.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Timeline {
    pub position_ms: Option<u32>,
    pub duration_ms: Option<u32>,
    pub position_updated_at_ms: Option<f64>,
    pub can_seek: bool,
    pub is_live: bool,
}

/// Live-stream heuristic: the timeline has no range (`end <= start`, so no duration) yet reports a position past
/// `start`. Apps that never publish a timeline report 0/0/0 and are not live; neither is a timeline with a range.
pub fn is_live_timeline(start: i64, end: i64, position: i64) -> bool {
    end <= start && position > start
}

/// Maps GSMTC timeline ticks (100 ns; `last_updated` as a WinRT `DateTime`, ticks since 1601) to the wire form.
/// Duration is `end - start` and unknown when that is under 1 ms (live streams report 0/0); position is
/// `position - start` clamped into `0..=duration` and unknown when the duration is. `seek_enabled` is
/// `IsPlaybackPositionEnabled`; seeking additionally needs a known duration.
pub fn timeline_from_ticks(
    start: i64,
    end: i64,
    position: i64,
    last_updated: i64,
    seek_enabled: bool,
) -> Timeline {
    let span = end.saturating_sub(start);
    let duration_ms = span / TICKS_PER_MS;
    if span <= 0 || duration_ms <= 0 {
        return Timeline {
            is_live: is_live_timeline(start, end, position),
            ..Timeline::default()
        };
    }
    let duration_ms = duration_ms.min(i64::from(u32::MAX));
    let into_track = position
        .saturating_sub(start)
        .clamp(0, span)
        .saturating_div(TICKS_PER_MS)
        .min(duration_ms);
    let updated = (last_updated > WINRT_TO_UNIX_EPOCH_TICKS)
        .then(|| (last_updated - WINRT_TO_UNIX_EPOCH_TICKS) / TICKS_PER_MS)
        .map(|ms| ms as f64);
    Timeline {
        position_ms: u32::try_from(into_track).ok(),
        duration_ms: u32::try_from(duration_ms).ok(),
        position_updated_at_ms: updated,
        can_seek: seek_enabled,
        is_live: false,
    }
}

/// The absolute timeline position to request for a seek to `position_ms`: `start + clamp(position, 0, duration)`
/// in ticks. `None` for a non-finite position or an unknown duration.
pub fn seek_target_ticks(start: i64, duration_ms: Option<u32>, position_ms: f64) -> Option<i64> {
    let duration = i64::from(duration_ms?);
    if !position_ms.is_finite() {
        return None;
    }
    let clamped = position_ms.clamp(0.0, duration as f64).round() as i64;
    Some(start.saturating_add(clamped.saturating_mul(TICKS_PER_MS)))
}

/// A requested volume percent as a Core Audio scalar in `0.0..=1.0`: out-of-range values clamp, non-finite is
/// rejected.
pub fn percent_to_scalar(percent: f64) -> Option<f32> {
    percent
        .is_finite()
        .then(|| (percent.clamp(0.0, 100.0) / 100.0) as f32)
}

/// A Core Audio scalar as an integer percent in `0..=100`.
pub fn scalar_to_percent(scalar: f32) -> u8 {
    if scalar.is_finite() {
        (scalar.clamp(0.0, 1.0) * 100.0).round() as u8
    } else {
        0
    }
}

/// True when a Core Audio session belongs to the GSMTC source app `aumid`. A packaged id (`Family!App`) matches a
/// session identifier that contains the package family name; any other id (`Spotify.exe`, `Chrome`, `msedge`)
/// matches the session process's exe stem, case-insensitively (also by the id's last `.` segment).
pub fn audio_session_matches(aumid: &str, exe_stem: Option<&str>, identifiers: &[&str]) -> bool {
    if let Some((family, _)) = aumid.split_once('!') {
        let family = family.to_ascii_lowercase();
        return !family.is_empty()
            && identifiers
                .iter()
                .any(|id| id.to_ascii_lowercase().contains(&family));
    }
    let Some(stem) = exe_stem.map(str::trim).filter(|stem| !stem.is_empty()) else {
        return false;
    };
    let name = aumid.trim();
    let len = name.len();
    let name = if len >= 4
        && name.is_char_boundary(len - 4)
        && name[len - 4..].eq_ignore_ascii_case(".exe")
    {
        &name[..len - 4]
    } else {
        name
    };
    if name.is_empty() {
        return false;
    }
    let last_segment = name.rsplit('.').next().unwrap_or(name);
    name.eq_ignore_ascii_case(stem) || last_segment.eq_ignore_ascii_case(stem)
}

/// One matched audio session's reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VolumeReading {
    pub volume: MediaVolume,
    pub active: bool,
}

/// The volume to report for several matched sessions: the first active one, else the first.
pub fn pick_volume(readings: &[VolumeReading]) -> Option<MediaVolume> {
    readings
        .iter()
        .find(|reading| reading.active)
        .or_else(|| readings.first())
        .map(|reading| reading.volume)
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
