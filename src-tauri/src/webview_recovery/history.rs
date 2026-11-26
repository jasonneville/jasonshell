//! Relaunch history: a tiny file with one epoch-millisecond timestamp per line. It caps relaunch loops at
//! `MAX_RELAUNCHES` in the previous `WINDOW_MS`. `std` only; the single I/O entry point is [`permit_and_record`].

use std::{
    fs::{self, File},
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
};

pub const FILE_NAME: &str = "webview-relaunches";
pub const MAX_ENTRIES: usize = 16;
pub const MAX_RELAUNCHES: usize = 2;
pub const WINDOW_MS: u64 = 600_000;
/// The file never legitimately exceeds a few hundred bytes; anything past this is not read.
const MAX_READ_BYTES: u64 = 64 * 1024;

fn newest(mut history: Vec<u64>) -> Vec<u64> {
    history.sort_unstable();
    let excess = history.len().saturating_sub(MAX_ENTRIES);
    history.drain(..excess);
    history
}

/// Lenient: garbage lines, blanks, zero and timestamps later than `now` are dropped; ascending; newest 16 kept.
pub fn parse(text: &str, now: u64) -> Vec<u64> {
    newest(
        text.lines()
            .filter_map(|line| line.trim().parse::<u64>().ok())
            .filter(|at| *at > 0 && *at <= now)
            .collect(),
    )
}

/// True when fewer than `MAX_RELAUNCHES` entries are younger than `WINDOW_MS`. Future entries never count.
pub fn may_relaunch(history: &[u64], now: u64) -> bool {
    history
        .iter()
        .filter(|at| **at <= now && now - **at < WINDOW_MS)
        .count()
        < MAX_RELAUNCHES
}

/// `history` plus `now`, ascending, newest `MAX_ENTRIES` kept.
pub fn record(history: &[u64], now: u64) -> Vec<u64> {
    let mut next = history.to_vec();
    next.push(now);
    newest(next)
}

/// One decimal per line with a trailing newline.
pub fn render(history: &[u64]) -> String {
    history.iter().map(|at| format!("{at}\n")).collect()
}

fn read_history(path: &Path, now: u64) -> Option<Vec<u64>> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Some(Vec::new()),
        Err(_) => return None,
    };
    let mut bytes = Vec::new();
    file.take(MAX_READ_BYTES).read_to_end(&mut bytes).ok()?;
    Some(parse(&String::from_utf8_lossy(&bytes), now))
}

/// Temp file next to `path`, flushed, then renamed over it: a crash leaves the old or the new file, never a torn one.
fn write_durably(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut temp_name = path.as_os_str().to_owned();
    temp_name.push(".tmp");
    let temp = PathBuf::from(temp_name);
    let written = (|| {
        let mut file = File::create(&temp)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temp, path)
    })();
    if written.is_err() {
        let _ = fs::remove_file(&temp);
    }
    written
}

/// Reads `path` (a missing file is empty history; any other read failure refuses), refuses when the history already
/// holds `MAX_RELAUNCHES` recent entries (file untouched), otherwise records `now` durably and only then permits.
/// Any doubt answers `false`: the caller exits without relaunching.
pub fn permit_and_record(path: &Path, now: u64) -> bool {
    let Some(history) = read_history(path, now) else {
        return false;
    };
    if !may_relaunch(&history, now) {
        return false;
    }
    write_durably(path, &render(&record(&history, now))).is_ok()
}
