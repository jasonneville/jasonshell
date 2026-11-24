//! File logging setup: daily-rolling, bounded retention, lossy non-blocking writer.
//!
//! Never log command arguments, command text, clipboard, transcripts, terminal
//! output, file contents, or environment values. Callers pass identifiers,
//! counts, and durations. Paths appear only where older diagnostics already
//! exposed them.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;
use tracing_appender::non_blocking::{NonBlockingBuilder, WorkerGuard};
use tracing_appender::rolling::{InitError, RollingFileAppender, Rotation};
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::EnvFilter;

pub const LOG_ENV_VAR: &str = "JASONSHELL_LOG";
/// This crate at `info`, every dependency at `warn`.
pub const DEFAULT_FILTER: &str = "warn,jason_shell=info";
/// One file per day; the appender prunes beyond this many on each rotation.
pub const MAX_LOG_FILES: usize = 7;
pub const LOG_FILE_PREFIX: &str = "jasonshell";
pub const LOG_FILE_SUFFIX: &str = "log";
/// Bytes written to the current day's file before further lines are dropped.
pub const DAILY_BYTE_CAP: u64 = 20 * 1024 * 1024;
const CAP_MARKER: &[u8] = b"log volume cap reached; further lines are dropped until the next day\n";

/// Lines buffered for the writer thread. Excess lines are dropped, never blocked on.
const BUFFERED_LINES_LIMIT: usize = 8_192;

static GUARD: Mutex<Option<WorkerGuard>> = Mutex::new(None);
static ACTIVE: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilterSource {
    Default,
    Environment,
    /// The variable was set but unusable, so the default applies.
    InvalidFallback,
}

impl FilterSource {
    pub fn name(self) -> &'static str {
        match self {
            FilterSource::Default => "default",
            FilterSource::Environment => "environment",
            FilterSource::InvalidFallback => "invalidFallback",
        }
    }
}

#[derive(Debug)]
pub enum InitOutcome {
    Active {
        source: FilterSource,
    },
    /// Logging is off; startup continues without it.
    Disabled(String),
}

/// Parses `JASONSHELL_LOG`. Unset or blank uses the default; an invalid
/// directive string falls back to the default rather than failing.
pub fn parse_filter(raw: Option<&str>) -> (EnvFilter, FilterSource) {
    let default = || EnvFilter::new(DEFAULT_FILTER);
    match raw.map(str::trim).filter(|value| !value.is_empty()) {
        None => (default(), FilterSource::Default),
        Some(directives) => match EnvFilter::try_new(directives) {
            Ok(filter) => (filter, FilterSource::Environment),
            Err(_) => (default(), FilterSource::InvalidFallback),
        },
    }
}

/// `%LOCALAPPDATA%\JasonShell\logs`, the sibling of the existing `state` dir.
pub fn log_dir_from(local_app_data: Option<OsString>) -> Option<PathBuf> {
    let base = PathBuf::from(local_app_data?);
    base.is_absolute()
        .then(|| base.join("JasonShell").join("logs"))
}

/// Caps the bytes written per UTC day. After the cap one marker line is written and
/// everything else is dropped (reported as written, so logging never errors or
/// blocks) until the day changes.
pub struct DailyCap<W> {
    inner: W,
    cap: u64,
    day: u64,
    written: u64,
    marker_written: bool,
}

impl<W: std::io::Write> DailyCap<W> {
    pub fn new(inner: W, cap: u64) -> Self {
        Self::seeded(inner, cap, 0)
    }

    /// Starts with `already_written` bytes counted for today, so a restart on the
    /// same UTC day continues the budget of the file it appends to instead of
    /// granting a fresh one.
    pub fn seeded(inner: W, cap: u64, already_written: u64) -> Self {
        Self {
            inner,
            cap,
            day: current_day(),
            written: already_written,
            marker_written: already_written >= cap,
        }
    }

    fn write_on_day(&mut self, day: u64, buf: &[u8]) -> std::io::Result<usize> {
        if day != self.day {
            self.day = day;
            self.written = 0;
            self.marker_written = false;
        }
        if self.written + buf.len() as u64 > self.cap {
            if !self.marker_written {
                self.marker_written = true;
                let _ = self.inner.write_all(CAP_MARKER);
            }
            return Ok(buf.len());
        }
        let count = self.inner.write(buf)?;
        self.written += count as u64;
        Ok(count)
    }
}

/// `YYYY-MM-DD` (UTC) for a day count since 1970-01-01, the stamp the daily
/// appender puts in its file names.
fn date_for_day(day: u64) -> String {
    // Howard Hinnant's civil_from_days.
    let z = day as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day_of_month = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = if month <= 2 { year + 1 } else { year };
    format!("{year:04}-{month:02}-{day_of_month:02}")
}

/// Bytes already in the log file the appender will write to on `day`.
pub fn existing_len_for_day(dir: &Path, day: u64) -> u64 {
    let name = format!("{LOG_FILE_PREFIX}.{}.{LOG_FILE_SUFFIX}", date_for_day(day));
    std::fs::metadata(dir.join(name))
        .map(|metadata| metadata.len())
        .unwrap_or(0)
}

fn current_day() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs() / 86_400)
}

impl<W: std::io::Write> std::io::Write for DailyCap<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.write_on_day(current_day(), buf)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

pub fn build_appender(dir: &Path, max_files: usize) -> Result<RollingFileAppender, InitError> {
    RollingFileAppender::builder()
        .rotation(Rotation::DAILY)
        .filename_prefix(LOG_FILE_PREFIX)
        .filename_suffix(LOG_FILE_SUFFIX)
        .max_log_files(max_files)
        .build(dir)
}

pub fn is_active() -> bool {
    ACTIVE.load(Ordering::Relaxed)
}

/// Installs the global subscriber. Any failure leaves logging disabled and the
/// shell starting normally.
pub fn init(env_value: Option<String>, local_app_data: Option<OsString>) -> InitOutcome {
    if ACTIVE.load(Ordering::Relaxed) {
        return InitOutcome::Disabled("already initialized".into());
    }
    let Some(dir) = log_dir_from(local_app_data) else {
        return InitOutcome::Disabled("no per-user log directory".into());
    };
    if let Err(error) = std::fs::create_dir_all(&dir) {
        return InitOutcome::Disabled(format!("create log directory: {}", error.kind()));
    }
    let appender = match build_appender(&dir, MAX_LOG_FILES) {
        Ok(appender) => appender,
        Err(error) => return InitOutcome::Disabled(format!("open log file: {error}")),
    };
    let (writer, guard) = NonBlockingBuilder::default()
        .lossy(true)
        .buffered_lines_limit(BUFFERED_LINES_LIMIT)
        .thread_name("jasonshell-log-writer")
        .finish(DailyCap::seeded(
            appender,
            DAILY_BYTE_CAP,
            existing_len_for_day(&dir, current_day()),
        ));
    let (filter, source) = parse_filter(env_value.as_deref());
    let layer = tracing_subscriber::fmt::layer()
        .with_ansi(false)
        .with_writer(writer)
        .with_target(true)
        .with_thread_names(true)
        // Spans are `debug`: at the default filter none exist; with `debug`
        // each closed span reports its busy/idle time.
        .with_span_events(tracing_subscriber::fmt::format::FmtSpan::CLOSE);
    let subscriber = tracing_subscriber::registry().with(filter).with(layer);
    if tracing::subscriber::set_global_default(subscriber).is_err() {
        return InitOutcome::Disabled("a tracing subscriber is already installed".into());
    }
    if let Ok(mut slot) = GUARD.lock() {
        *slot = Some(guard);
    }
    ACTIVE.store(true, Ordering::Relaxed);
    InitOutcome::Active { source }
}

/// Drops the writer guard on its own thread and waits at most `budget` for the
/// buffered lines to reach disk. Safe to call more than once and from the exit
/// watchdog: it never blocks past `budget`.
pub fn flush_best_effort(budget: Duration) {
    let guard = GUARD.try_lock().ok().and_then(|mut slot| slot.take());
    let Some(guard) = guard else {
        return;
    };
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name("jasonshell-log-flush".into())
        .spawn(move || {
            drop(guard);
            let _ = done_tx.send(());
        });
    if spawned.is_ok() {
        let _ = done_rx.recv_timeout(budget);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unset_or_blank_filter_uses_default() {
        assert_eq!(parse_filter(None).1, FilterSource::Default);
        assert_eq!(parse_filter(Some("   ")).1, FilterSource::Default);
        assert_eq!(parse_filter(Some("")).1, FilterSource::Default);
    }

    #[test]
    fn valid_filter_is_taken_from_environment() {
        let (filter, source) = parse_filter(Some("debug"));
        assert_eq!(source, FilterSource::Environment);
        assert_eq!(filter.to_string(), "debug");
        let (filter, source) = parse_filter(Some(" jason_shell=trace,warn "));
        assert_eq!(source, FilterSource::Environment);
        assert!(filter.to_string().contains("jason_shell=trace"));
    }

    #[test]
    fn invalid_filter_falls_back_to_default() {
        let (filter, source) = parse_filter(Some("jason_shell=not_a_level"));
        assert_eq!(source, FilterSource::InvalidFallback);
        assert_eq!(
            filter.to_string(),
            EnvFilter::new(DEFAULT_FILTER).to_string()
        );
    }

    #[test]
    fn default_filter_is_info_for_this_crate_and_warn_elsewhere() {
        let rendered = EnvFilter::new(DEFAULT_FILTER).to_string();
        assert!(rendered.contains("jason_shell=info"), "{rendered}");
        assert!(rendered.contains("warn"), "{rendered}");
        assert_eq!(parse_filter(None).0.to_string(), rendered);
    }

    #[test]
    fn log_dir_is_the_per_user_logs_sibling_of_state() {
        let dir = log_dir_from(Some(OsString::from(r"C:\Users\x\AppData\Local")));
        #[cfg(windows)]
        assert_eq!(
            dir,
            Some(PathBuf::from(r"C:\Users\x\AppData\Local\JasonShell\logs"))
        );
        #[cfg(not(windows))]
        let _ = dir;
        assert_eq!(log_dir_from(None), None);
        assert_eq!(log_dir_from(Some(OsString::from("relative"))), None);
    }

    #[test]
    fn retention_prunes_to_the_configured_file_count() {
        let dir = std::env::temp_dir().join(format!(
            "jasonshell-log-retention-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |elapsed| elapsed.as_nanos())
        ));
        std::fs::create_dir_all(&dir).unwrap();
        for day in 1..=10 {
            std::fs::write(
                dir.join(format!(
                    "{LOG_FILE_PREFIX}.2020-01-{day:02}.{LOG_FILE_SUFFIX}"
                )),
                b"old",
            )
            .unwrap();
        }
        std::fs::write(dir.join("unrelated.txt"), b"keep").unwrap();
        let appender = build_appender(&dir, MAX_LOG_FILES).expect("appender");
        drop(appender);
        let logs: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with(LOG_FILE_PREFIX))
            .collect();
        assert!(
            logs.len() <= MAX_LOG_FILES,
            "retained {} files: {logs:?}",
            logs.len()
        );
        assert!(dir.join("unrelated.txt").exists());
        // Oldest days go first.
        assert!(!dir
            .join(format!("{LOG_FILE_PREFIX}.2020-01-01.{LOG_FILE_SUFFIX}"))
            .exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn daily_cap_drops_after_the_cap_with_one_marker_and_resets_next_day() {
        let mut capped = DailyCap {
            inner: Vec::new(),
            cap: 10,
            day: 5,
            written: 0,
            marker_written: false,
        };
        assert_eq!(capped.write_on_day(5, b"12345").unwrap(), 5);
        assert_eq!(capped.write_on_day(5, b"1234567").unwrap(), 7);
        assert_eq!(capped.write_on_day(5, b"more").unwrap(), 4);
        let text = String::from_utf8(capped.inner.clone()).unwrap();
        assert_eq!(text.matches("log volume cap reached").count(), 1);
        assert!(text.starts_with("12345"));
        assert_eq!(capped.write_on_day(6, b"fresh").unwrap(), 5);
        assert!(String::from_utf8(capped.inner).unwrap().ends_with("fresh"));
    }

    #[test]
    fn daily_cap_seeds_from_the_existing_file_so_a_restart_keeps_the_budget() {
        let mut capped = DailyCap::seeded(Vec::new(), 10, 8);
        capped.day = 5;
        assert_eq!(capped.write_on_day(5, b"abc").unwrap(), 3);
        let text = String::from_utf8(capped.inner.clone()).unwrap();
        assert_eq!(text.matches("log volume cap reached").count(), 1);
        assert!(
            !text.starts_with("abc"),
            "write past the seeded budget is dropped"
        );
        // A file already over the cap writes nothing but the single marker.
        let mut full = DailyCap::seeded(Vec::new(), 10, 99);
        full.day = 5;
        assert_eq!(full.write_on_day(5, b"x").unwrap(), 1);
        assert!(full.inner.is_empty());
        // The next UTC day starts a new file with a fresh budget.
        assert_eq!(full.write_on_day(6, b"fresh").unwrap(), 5);
    }

    #[test]
    fn existing_len_reads_the_file_the_appender_names_for_that_day() {
        assert_eq!(date_for_day(0), "1970-01-01");
        assert_eq!(date_for_day(19_723), "2024-01-01");
        assert_eq!(date_for_day(20_000), "2024-10-04");
        let dir = std::env::temp_dir().join(format!("jasonshell-cap-seed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(existing_len_for_day(&dir, 20_000), 0);
        std::fs::write(
            dir.join(format!("{LOG_FILE_PREFIX}.2024-10-04.{LOG_FILE_SUFFIX}")),
            [0_u8; 123],
        )
        .unwrap();
        assert_eq!(existing_len_for_day(&dir, 20_000), 123);
        assert_eq!(existing_len_for_day(&dir, 20_001), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn flush_without_initialization_is_a_noop() {
        flush_best_effort(Duration::from_millis(10));
    }
}
