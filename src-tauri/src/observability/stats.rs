//! Bounded, lock-light in-memory performance statistics.
//!
//! Everything here is fixed-size atomics or a small capped map keyed by command
//! name. Nothing records arguments, payload contents, or any user data: only
//! names that Rust itself registered, durations, and byte counts.

use serde::Serialize;
use std::collections::HashMap;
use std::io;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, RwLock};
use std::time::Duration;

/// Upper bounds (inclusive, microseconds) of the duration histogram buckets. A final
/// implicit bucket holds everything above the last bound.
pub const BUCKET_UPPER_BOUNDS_US: [u64; 13] = [
    100, 250, 500, 1_000, 2_000, 5_000, 10_000, 25_000, 50_000, 100_000, 250_000, 500_000,
    1_000_000,
];
pub const BUCKET_COUNT: usize = BUCKET_UPPER_BOUNDS_US.len() + 1;

/// Main-thread dispatch above this duration is reported at `warn`.
pub const SLOW_DISPATCH_WARN: Duration = Duration::from_millis(50);
/// UI probe latency above this is a `warn`.
pub const STALL_WARN: Duration = Duration::from_millis(100);
/// UI probe latency above this is an `error`.
pub const STALL_ERROR: Duration = Duration::from_secs(1);

/// Distinct command names tracked before further names collapse into `<other>`.
const MAX_TRACKED_COMMANDS: usize = 512;
const OTHER_COMMAND: &str = "<other>";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StallLevel {
    Ok,
    Warn,
    Error,
}

/// Classifies one UI-thread probe latency. Strictly greater than the thresholds.
pub fn classify_stall(latency: Duration) -> StallLevel {
    if latency > STALL_ERROR {
        StallLevel::Error
    } else if latency > STALL_WARN {
        StallLevel::Warn
    } else {
        StallLevel::Ok
    }
}

pub fn bucket_index(micros: u64) -> usize {
    BUCKET_UPPER_BOUNDS_US
        .iter()
        .position(|bound| micros <= *bound)
        .unwrap_or(BUCKET_UPPER_BOUNDS_US.len())
}

fn micros(duration: Duration) -> u64 {
    u64::try_from(duration.as_micros()).unwrap_or(u64::MAX)
}

/// Fixed-size duration histogram with running count/total/max/last.
pub struct Histogram {
    buckets: [AtomicU64; BUCKET_COUNT],
    count: AtomicU64,
    total_us: AtomicU64,
    max_us: AtomicU64,
    last_us: AtomicU64,
}

impl Default for Histogram {
    fn default() -> Self {
        Self::new()
    }
}

impl Histogram {
    pub const fn new() -> Self {
        Self {
            buckets: [const { AtomicU64::new(0) }; BUCKET_COUNT],
            count: AtomicU64::new(0),
            total_us: AtomicU64::new(0),
            max_us: AtomicU64::new(0),
            last_us: AtomicU64::new(0),
        }
    }

    pub fn record(&self, duration: Duration) {
        let us = micros(duration);
        self.buckets[bucket_index(us)].fetch_add(1, Ordering::Relaxed);
        self.count.fetch_add(1, Ordering::Relaxed);
        self.total_us.fetch_add(us, Ordering::Relaxed);
        self.max_us.fetch_max(us, Ordering::Relaxed);
        self.last_us.store(us, Ordering::Relaxed);
    }

    pub fn snapshot(&self) -> HistogramSnapshot {
        let buckets: Vec<u64> = self
            .buckets
            .iter()
            .map(|bucket| bucket.load(Ordering::Relaxed))
            .collect();
        let count = self.count.load(Ordering::Relaxed);
        let total_us = self.total_us.load(Ordering::Relaxed);
        let max_us = self.max_us.load(Ordering::Relaxed);
        HistogramSnapshot {
            count,
            total_us,
            max_us,
            last_us: self.last_us.load(Ordering::Relaxed),
            mean_us: total_us.checked_div(count).unwrap_or(0),
            p95_us: percentile_upper_bound_us(&buckets, 95, max_us),
            buckets,
        }
    }
}

/// Upper bound of the bucket holding the `percent`-th observation. The overflow
/// bucket reports the observed maximum, and no estimate exceeds the maximum.
pub fn percentile_upper_bound_us(buckets: &[u64], percent: u64, max_us: u64) -> u64 {
    let total: u64 = buckets.iter().sum();
    if total == 0 {
        return 0;
    }
    let rank = (total * percent).div_ceil(100).max(1);
    let mut seen = 0;
    for (index, count) in buckets.iter().enumerate() {
        seen += count;
        if seen >= rank {
            return BUCKET_UPPER_BOUNDS_US
                .get(index)
                .copied()
                .map_or(max_us, |bound| bound.min(max_us.max(1)));
        }
    }
    max_us
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct HistogramSnapshot {
    #[specta(type = specta_typescript::Number)]
    pub count: u64,
    #[specta(type = specta_typescript::Number)]
    pub total_us: u64,
    #[specta(type = specta_typescript::Number)]
    pub mean_us: u64,
    #[specta(type = specta_typescript::Number)]
    pub max_us: u64,
    #[specta(type = specta_typescript::Number)]
    pub last_us: u64,
    /// Upper bound of the bucket containing the 95th percentile ("p95-ish").
    #[specta(type = specta_typescript::Number)]
    pub p95_us: u64,
    /// Per-bucket counts, aligned with `bucketUpperBoundsUs` plus one overflow bucket.
    #[specta(type = Vec<specta_typescript::Number>)]
    pub buckets: Vec<u64>,
}

pub struct CommandEntry {
    pub name: Box<str>,
    pub dispatch: Histogram,
    pub slow: AtomicU64,
}

impl CommandEntry {
    pub fn new(name: &str) -> Self {
        Self {
            name: name.into(),
            dispatch: Histogram::new(),
            slow: AtomicU64::new(0),
        }
    }
}

/// Per-command main-thread dispatch statistics, keyed by registered command name.
pub struct CommandTable {
    entries: RwLock<HashMap<Box<str>, Arc<CommandEntry>>>,
    other: Arc<CommandEntry>,
}

impl Default for CommandTable {
    fn default() -> Self {
        Self::new()
    }
}

impl CommandTable {
    pub fn new() -> Self {
        Self {
            entries: RwLock::new(HashMap::new()),
            other: Arc::new(CommandEntry::new(OTHER_COMMAND)),
        }
    }

    /// Fast path is a shared read lock; a name is inserted once. After the cap,
    /// unknown names share one `<other>` bucket, so memory stays bounded.
    pub fn entry(&self, command: &str) -> Arc<CommandEntry> {
        if let Ok(entries) = self.entries.read() {
            if let Some(entry) = entries.get(command) {
                return Arc::clone(entry);
            }
        }
        let Ok(mut entries) = self.entries.write() else {
            return Arc::clone(&self.other);
        };
        if let Some(entry) = entries.get(command) {
            return Arc::clone(entry);
        }
        if entries.len() >= MAX_TRACKED_COMMANDS {
            return Arc::clone(&self.other);
        }
        let entry = Arc::new(CommandEntry::new(command));
        entries.insert(command.into(), Arc::clone(&entry));
        entry
    }

    pub fn snapshot(&self) -> Vec<CommandSnapshot> {
        let mut rows: Vec<CommandSnapshot> = self
            .entries
            .read()
            .map(|entries| {
                entries
                    .iter()
                    .map(|(name, entry)| CommandSnapshot::of(name, entry))
                    .collect()
            })
            .unwrap_or_default();
        let other = CommandSnapshot::of(OTHER_COMMAND, &self.other);
        if other.dispatch.count > 0 {
            rows.push(other);
        }
        rows.sort_by(|left, right| {
            right
                .dispatch
                .total_us
                .cmp(&left.dispatch.total_us)
                .then_with(|| left.command.cmp(&right.command))
        });
        rows
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct CommandSnapshot {
    pub command: String,
    #[specta(type = specta_typescript::Number)]
    pub slow_dispatch_count: u64,
    #[serde(flatten)]
    pub dispatch: HistogramSnapshot,
}

impl CommandSnapshot {
    fn of(name: &str, entry: &CommandEntry) -> Self {
        Self {
            command: name.to_string(),
            slow_dispatch_count: entry.slow.load(Ordering::Relaxed),
            dispatch: entry.dispatch.snapshot(),
        }
    }
}

/// UI-thread probe latency distribution.
#[derive(Default)]
pub struct StallStats {
    pub latency: Histogram,
    warn: AtomicU64,
    error: AtomicU64,
}

impl StallStats {
    pub fn record(&self, latency: Duration) -> StallLevel {
        self.latency.record(latency);
        let level = classify_stall(latency);
        match level {
            StallLevel::Ok => {}
            StallLevel::Warn => {
                self.warn.fetch_add(1, Ordering::Relaxed);
            }
            StallLevel::Error => {
                self.error.fetch_add(1, Ordering::Relaxed);
            }
        }
        level
    }

    pub fn snapshot(&self) -> StallSnapshot {
        StallSnapshot {
            warn_threshold_ms: STALL_WARN.as_millis() as u64,
            error_threshold_ms: STALL_ERROR.as_millis() as u64,
            warn_count: self.warn.load(Ordering::Relaxed),
            error_count: self.error.load(Ordering::Relaxed),
            latency: self.latency.snapshot(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StallSnapshot {
    #[specta(type = specta_typescript::Number)]
    pub warn_threshold_ms: u64,
    #[specta(type = specta_typescript::Number)]
    pub error_threshold_ms: u64,
    #[specta(type = specta_typescript::Number)]
    pub warn_count: u64,
    #[specta(type = specta_typescript::Number)]
    pub error_count: u64,
    pub latency: HistogramSnapshot,
}

/// High-volume payload families whose serialized size is sampled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PayloadKind {
    TaskbarSnapshot,
    SearchProgress,
    TerminalOutput,
    ProcessList,
    TaskOutput,
    /// Every state-feed snapshot frame payload (all topics).
    StateFeed,
}

impl PayloadKind {
    pub const ALL: [PayloadKind; 6] = [
        PayloadKind::TaskbarSnapshot,
        PayloadKind::SearchProgress,
        PayloadKind::TerminalOutput,
        PayloadKind::ProcessList,
        PayloadKind::TaskOutput,
        PayloadKind::StateFeed,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            PayloadKind::TaskbarSnapshot => "taskbarSnapshot",
            PayloadKind::SearchProgress => "searchProgress",
            PayloadKind::TerminalOutput => "terminalOutput",
            PayloadKind::ProcessList => "processList",
            PayloadKind::TaskOutput => "taskOutput",
            PayloadKind::StateFeed => "stateFeed",
        }
    }

    /// The first call and then every Nth call are measured; the rest cost one
    /// relaxed atomic increment.
    pub const fn sample_every(self) -> u64 {
        match self {
            PayloadKind::TaskbarSnapshot | PayloadKind::ProcessList | PayloadKind::StateFeed => 4,
            PayloadKind::SearchProgress => 8,
            PayloadKind::TerminalOutput | PayloadKind::TaskOutput => 32,
        }
    }

    const fn index(self) -> usize {
        self as usize
    }
}

#[derive(Default)]
struct PayloadEntry {
    calls: AtomicU64,
    sampled: AtomicU64,
    sampled_bytes: AtomicU64,
    max_bytes: AtomicU64,
    last_bytes: AtomicU64,
}

#[derive(Default)]
pub struct PayloadStats {
    entries: [PayloadEntry; PayloadKind::ALL.len()],
}

/// `io::Write` sink that only counts, so measuring never allocates a buffer.
struct CountingWriter(u64);

impl io::Write for CountingWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0 = self.0.saturating_add(buf.len() as u64);
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub fn serialized_len(value: &impl Serialize) -> Option<u64> {
    let mut counter = CountingWriter(0);
    serde_json::to_writer(&mut counter, value).ok()?;
    Some(counter.0)
}

impl PayloadStats {
    /// Returns true when this call is a sampled one (the caller then measures).
    pub fn should_sample(&self, kind: PayloadKind) -> bool {
        let calls = self.entries[kind.index()]
            .calls
            .fetch_add(1, Ordering::Relaxed);
        calls % kind.sample_every() == 0
    }

    pub fn record_bytes(&self, kind: PayloadKind, bytes: u64) {
        let entry = &self.entries[kind.index()];
        entry.sampled.fetch_add(1, Ordering::Relaxed);
        entry.sampled_bytes.fetch_add(bytes, Ordering::Relaxed);
        entry.max_bytes.fetch_max(bytes, Ordering::Relaxed);
        entry.last_bytes.store(bytes, Ordering::Relaxed);
    }

    /// Serializes `value` only on sampled calls.
    pub fn record(&self, kind: PayloadKind, value: &impl Serialize) {
        if self.should_sample(kind) {
            if let Some(bytes) = serialized_len(value) {
                self.record_bytes(kind, bytes);
            }
        }
    }

    pub fn snapshot(&self) -> Vec<PayloadSnapshot> {
        PayloadKind::ALL
            .iter()
            .map(|kind| {
                let entry = &self.entries[kind.index()];
                let calls = entry.calls.load(Ordering::Relaxed);
                let sampled = entry.sampled.load(Ordering::Relaxed);
                let sampled_bytes = entry.sampled_bytes.load(Ordering::Relaxed);
                let mean_bytes = sampled_bytes.checked_div(sampled).unwrap_or(0);
                PayloadSnapshot {
                    kind: kind.name().to_string(),
                    sample_every: kind.sample_every(),
                    calls,
                    sampled,
                    mean_bytes,
                    max_bytes: entry.max_bytes.load(Ordering::Relaxed),
                    last_bytes: entry.last_bytes.load(Ordering::Relaxed),
                    estimated_total_bytes: mean_bytes.saturating_mul(calls),
                }
            })
            .collect()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct PayloadSnapshot {
    pub kind: String,
    #[specta(type = specta_typescript::Number)]
    pub sample_every: u64,
    #[specta(type = specta_typescript::Number)]
    pub calls: u64,
    #[specta(type = specta_typescript::Number)]
    pub sampled: u64,
    #[specta(type = specta_typescript::Number)]
    pub mean_bytes: u64,
    #[specta(type = specta_typescript::Number)]
    pub max_bytes: u64,
    #[specta(type = specta_typescript::Number)]
    pub last_bytes: u64,
    #[specta(type = specta_typescript::Number)]
    pub estimated_total_bytes: u64,
}

/// Process-wide statistics.
#[derive(Default)]
pub struct PerfStats {
    pub commands: CommandTable,
    pub stalls: StallStats,
    pub payloads: PayloadStats,
}

pub fn perf() -> &'static PerfStats {
    static PERF: OnceLock<PerfStats> = OnceLock::new();
    PERF.get_or_init(PerfStats::default)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bucket_index_places_boundaries_and_overflow() {
        assert_eq!(bucket_index(0), 0);
        assert_eq!(bucket_index(100), 0);
        assert_eq!(bucket_index(101), 1);
        assert_eq!(bucket_index(1_000_000), BUCKET_UPPER_BOUNDS_US.len() - 1);
        assert_eq!(bucket_index(1_000_001), BUCKET_UPPER_BOUNDS_US.len());
        assert_eq!(bucket_index(u64::MAX), BUCKET_COUNT - 1);
    }

    #[test]
    fn histogram_tracks_count_total_max_last_and_p95() {
        let histogram = Histogram::new();
        for _ in 0..94 {
            histogram.record(Duration::from_micros(80));
        }
        for _ in 0..5 {
            histogram.record(Duration::from_millis(4));
        }
        histogram.record(Duration::from_millis(300));
        let snapshot = histogram.snapshot();
        assert_eq!(snapshot.count, 100);
        assert_eq!(snapshot.max_us, 300_000);
        assert_eq!(snapshot.last_us, 300_000);
        assert_eq!(snapshot.total_us, 94 * 80 + 5 * 4_000 + 300_000);
        assert_eq!(snapshot.mean_us, snapshot.total_us / 100);
        // Rank 95 falls in the 2-5 ms bucket.
        assert_eq!(snapshot.p95_us, 5_000);
        assert_eq!(snapshot.buckets.iter().sum::<u64>(), 100);
        assert_eq!(snapshot.buckets.len(), BUCKET_COUNT);
    }

    #[test]
    fn percentile_never_exceeds_max_and_handles_overflow_and_empty() {
        let histogram = Histogram::new();
        assert_eq!(histogram.snapshot().p95_us, 0);
        histogram.record(Duration::from_secs(5));
        assert_eq!(histogram.snapshot().p95_us, 5_000_000);
        let small = Histogram::new();
        small.record(Duration::from_micros(3));
        assert_eq!(small.snapshot().p95_us, 3);
    }

    #[test]
    fn command_table_aggregates_per_name_and_sorts_by_total() {
        let table = CommandTable::new();
        table
            .entry("fast")
            .dispatch
            .record(Duration::from_micros(10));
        table
            .entry("slow")
            .dispatch
            .record(Duration::from_millis(7));
        table
            .entry("slow")
            .dispatch
            .record(Duration::from_millis(9));
        let rows = table.snapshot();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].command, "slow");
        assert_eq!(rows[0].dispatch.count, 2);
        assert_eq!(rows[0].dispatch.max_us, 9_000);
        assert_eq!(rows[1].command, "fast");
    }

    #[test]
    fn command_table_collapses_names_past_the_cap_into_other() {
        let table = CommandTable::new();
        for index in 0..(MAX_TRACKED_COMMANDS + 25) {
            table
                .entry(&format!("cmd_{index}"))
                .dispatch
                .record(Duration::from_micros(1));
        }
        let rows = table.snapshot();
        assert_eq!(rows.len(), MAX_TRACKED_COMMANDS + 1);
        let other = rows
            .iter()
            .find(|row| row.command == OTHER_COMMAND)
            .expect("overflow bucket");
        assert_eq!(other.dispatch.count, 25);
        // An already tracked name keeps its own entry after the cap is hit.
        table
            .entry("cmd_0")
            .dispatch
            .record(Duration::from_micros(1));
        let again = table.snapshot();
        let cmd0 = again.iter().find(|row| row.command == "cmd_0").unwrap();
        assert_eq!(cmd0.dispatch.count, 2);
    }

    #[test]
    fn stall_classification_is_strictly_greater_than_thresholds() {
        assert_eq!(classify_stall(Duration::from_millis(100)), StallLevel::Ok);
        assert_eq!(classify_stall(Duration::from_millis(101)), StallLevel::Warn);
        assert_eq!(
            classify_stall(Duration::from_millis(1000)),
            StallLevel::Warn
        );
        assert_eq!(
            classify_stall(Duration::from_millis(1001)),
            StallLevel::Error
        );
        assert_eq!(classify_stall(Duration::ZERO), StallLevel::Ok);
    }

    #[test]
    fn stall_stats_count_levels() {
        let stats = StallStats::default();
        assert_eq!(stats.record(Duration::from_millis(5)), StallLevel::Ok);
        assert_eq!(stats.record(Duration::from_millis(250)), StallLevel::Warn);
        assert_eq!(stats.record(Duration::from_secs(2)), StallLevel::Error);
        let snapshot = stats.snapshot();
        assert_eq!(snapshot.warn_count, 1);
        assert_eq!(snapshot.error_count, 1);
        assert_eq!(snapshot.latency.count, 3);
    }

    #[test]
    fn payload_sampling_measures_first_call_then_every_nth() {
        #[derive(Serialize)]
        struct Row {
            name: &'static str,
        }
        let stats = PayloadStats::default();
        let kind = PayloadKind::TaskbarSnapshot;
        let calls = kind.sample_every() * 2 + 1;
        for _ in 0..calls {
            stats.record(kind, &Row { name: "abc" });
        }
        let row = stats
            .snapshot()
            .into_iter()
            .find(|snapshot| snapshot.kind == "taskbarSnapshot")
            .unwrap();
        assert_eq!(row.calls, calls);
        assert_eq!(row.sampled, 3);
        assert_eq!(row.max_bytes, r#"{"name":"abc"}"#.len() as u64);
        assert_eq!(row.estimated_total_bytes, row.mean_bytes * calls);
    }

    #[test]
    fn serialized_len_matches_serde_json_without_allocating_output() {
        let value = serde_json::json!({"a": [1, 2, 3], "b": "x"});
        assert_eq!(
            serialized_len(&value),
            Some(serde_json::to_vec(&value).unwrap().len() as u64)
        );
    }

    #[test]
    fn snapshots_serialize_camel_case() {
        let json = serde_json::to_value(CommandSnapshot::of("x", &CommandEntry::new("x"))).unwrap();
        assert!(json.get("slowDispatchCount").is_some());
        assert!(json.get("p95Us").is_some());
        assert!(json.get("totalUs").is_some());
    }
}
