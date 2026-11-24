//! Crash-marker contents shared by the shell and the out-of-process watchdog.
//!
//! The marker file's *presence* has always meant "JasonShell hid the Explorer
//! taskbar and has not yet shown it again". Legacy files contain exactly
//! `hidden\n`. Version 2 keeps that first line (so any legacy reader that only
//! checks presence keeps working) and appends `key=value` lines carrying what a
//! watchdog needs to finish the restore on its own:
//!
//! ```text
//! hidden
//! v=2
//! owner_pid=1234
//! owner_start=133456789012345678
//! work_area=0,0,1920,1040
//! monitor=0,0,1920,1080
//! ```
//!
//! Parsing is lenient by design: unknown keys are ignored, malformed values are
//! treated as absent, and any unparsable file still counts as a legacy marker.

use std::sync::Mutex;

pub type Rect4 = [i32; 4];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MarkerData {
    /// `true` when the file carried the version-2 header.
    pub v2: bool,
    pub owner_pid: Option<u32>,
    /// Owner process creation time (FILETIME ticks); defeats PID reuse.
    pub owner_start: Option<u64>,
    /// Work area to restore (left, top, right, bottom).
    pub work_area: Option<Rect4>,
    /// Monitor rectangle the work area belongs to.
    pub monitor: Option<Rect4>,
}

pub fn parse(bytes: &[u8]) -> MarkerData {
    let text = String::from_utf8_lossy(bytes);
    let mut data = MarkerData::default();
    let mut lines = text.lines();
    if lines.next().map(str::trim) != Some("hidden") {
        return data;
    }
    for line in lines {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let (key, value) = (key.trim(), value.trim());
        match key {
            "v" => data.v2 = value == "2",
            "owner_pid" => data.owner_pid = value.parse().ok().filter(|pid| *pid != 0),
            "owner_start" => data.owner_start = value.parse().ok().filter(|start| *start != 0),
            "work_area" => data.work_area = parse_rect(value),
            "monitor" => data.monitor = parse_rect(value),
            _ => {}
        }
    }
    data
}

pub fn render(data: &MarkerData) -> String {
    let mut out = String::from("hidden\nv=2\n");
    if let Some(pid) = data.owner_pid {
        out.push_str(&format!("owner_pid={pid}\n"));
    }
    if let Some(start) = data.owner_start {
        out.push_str(&format!("owner_start={start}\n"));
    }
    if let Some(rect) = data.work_area {
        out.push_str(&format!(
            "work_area={},{},{},{}\n",
            rect[0], rect[1], rect[2], rect[3]
        ));
    }
    if let Some(rect) = data.monitor {
        out.push_str(&format!(
            "monitor={},{},{},{}\n",
            rect[0], rect[1], rect[2], rect[3]
        ));
    }
    out
}

fn parse_rect(value: &str) -> Option<Rect4> {
    let mut parts = value.split(',').map(|part| part.trim().parse::<i32>());
    let rect = [
        parts.next()?.ok()?,
        parts.next()?.ok()?,
        parts.next()?.ok()?,
        parts.next()?.ok()?,
    ];
    if parts.next().is_some() || rect[2] <= rect[0] || rect[3] <= rect[1] {
        return None;
    }
    Some(rect)
}

/// What this process knows and writes into the marker. Set by activation and
/// read (without any other lock) wherever the marker is written.
static CURRENT: Mutex<MarkerData> = Mutex::new(MarkerData {
    v2: true,
    owner_pid: None,
    owner_start: None,
    work_area: None,
    monitor: None,
});

/// Records the baseline work area to restore. Called before the first hide.
pub fn note_baseline(work_area: Rect4, monitor: Rect4) {
    if let Ok(mut current) = CURRENT.lock() {
        current.work_area = Some(work_area);
        current.monitor = Some(monitor);
    }
}

/// Records this process's creation time for the watchdog's identity check.
pub fn note_owner_start(start: u64) {
    if let Ok(mut current) = CURRENT.lock() {
        current.owner_start = Some(start);
    }
}

/// Marker bytes for this process right now. Never panics and never blocks on
/// anything but a leaf mutex.
pub fn render_current() -> String {
    let mut data = CURRENT
        .lock()
        .map(|current| current.clone())
        .unwrap_or_default();
    data.owner_pid = Some(std::process::id());
    render(&data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_marker_parses_as_ownerless_v1() {
        let data = parse(b"hidden\n");
        assert_eq!(data, MarkerData::default());
        assert!(!data.v2);
    }

    #[test]
    fn legacy_marker_with_crlf_still_parses() {
        assert_eq!(parse(b"hidden\r\n"), MarkerData::default());
    }

    #[test]
    fn garbage_and_empty_files_degrade_to_legacy_never_panic() {
        assert_eq!(parse(b""), MarkerData::default());
        assert_eq!(parse(b"\xff\xfe\x00garbage"), MarkerData::default());
        assert_eq!(parse(b"not-hidden\nowner_pid=5\n"), MarkerData::default());
    }

    #[test]
    fn v2_roundtrips_every_field() {
        let data = MarkerData {
            v2: true,
            owner_pid: Some(4242),
            owner_start: Some(133_456_789_012_345_678),
            work_area: Some([0, 0, 1920, 1040]),
            monitor: Some([-1920, 0, 0, 1080]),
        };
        assert_eq!(parse(render(&data).as_bytes()), data);
    }

    #[test]
    fn rendered_marker_starts_with_the_legacy_hidden_line() {
        let text = render(&MarkerData::default());
        assert!(text.starts_with("hidden\n"));
    }

    #[test]
    fn unknown_keys_and_malformed_values_are_ignored_field_by_field() {
        let data = parse(
            b"hidden\nv=2\nfuture=1\nowner_pid=abc\nowner_start=-4\nwork_area=1,2,3\nmonitor=0,0,1920,1080\nnonsense\n",
        );
        assert!(data.v2);
        assert_eq!(data.owner_pid, None);
        assert_eq!(data.owner_start, None);
        assert_eq!(data.work_area, None);
        assert_eq!(data.monitor, Some([0, 0, 1920, 1080]));
    }

    #[test]
    fn degenerate_rects_and_zero_ids_are_rejected() {
        let data = parse(b"hidden\nowner_pid=0\nwork_area=10,10,10,50\nmonitor=0,0,0,0\n");
        assert_eq!(data.owner_pid, None);
        assert_eq!(data.work_area, None);
        assert_eq!(data.monitor, None);
    }

    #[test]
    fn future_version_marker_keeps_known_fields() {
        let data = parse(b"hidden\nv=3\nowner_pid=9\n");
        assert!(!data.v2);
        assert_eq!(data.owner_pid, Some(9));
    }

    #[test]
    fn current_marker_always_names_this_process() {
        let data = parse(render_current().as_bytes());
        assert_eq!(data.owner_pid, Some(std::process::id()));
        assert!(data.v2);
    }
}
