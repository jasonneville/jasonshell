//! Observability: file logging, per-command dispatch statistics, a UI-stall
//! probe, and sampled IPC/emit payload sizes.
//!
//! Secret safety: nothing here records command arguments, command text,
//! clipboard, transcripts, terminal output, file contents, or environment
//! values. Only registered command names, webview labels, durations, counts and
//! byte sizes are recorded.
//!
//! Hook safety: the low-level keyboard hook callback and `emergency_restore_taskbar`
//! contain no logging, locking or allocation, and this module adds none. The panic
//! hook logs only after `emergency_restore_taskbar` has run.

pub mod logging;
pub mod stall;
pub mod stats;

use serde::Serialize;
use stats::{perf, CommandEntry, CommandSnapshot, PayloadKind, PayloadSnapshot, StallSnapshot};
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use tauri::ipc::Invoke;
use tauri::{AppHandle, Runtime};

/// Budget for flushing buffered log lines before the hard-exit deadline.
pub const EXIT_FLUSH_BUDGET: Duration = Duration::from_millis(200);
/// The exit watchdog starts the flush this long before the hard exit fires.
pub const EXIT_FLUSH_LEAD: Duration = Duration::from_millis(250);

const PANIC_PAYLOAD_LIMIT: usize = 512;

static FILTER_SOURCE: OnceLock<&'static str> = OnceLock::new();

/// Installs file logging. Call only from the main shell process, after every
/// helper-subprocess dispatch, so helpers never create log files. Failure never
/// prevents startup.
pub fn init() {
    match logging::init(
        std::env::var(logging::LOG_ENV_VAR).ok(),
        std::env::var_os("LOCALAPPDATA"),
    ) {
        logging::InitOutcome::Active { source } => {
            let _ = FILTER_SOURCE.set(source.name());
            tracing::info!(
                version = env!("CARGO_PKG_VERSION"),
                filter_source = source.name(),
                "jasonshell logging started"
            );
        }
        // No logger exists to report this to; startup continues without one.
        logging::InitOutcome::Disabled(reason) => {
            eprintln!("file logging disabled: {reason}");
        }
    }
}

/// Starts the periodic UI-stall probe.
pub fn start_stall_monitor<R: Runtime>(app: &AppHandle<R>) {
    stall::start(app.clone());
}

/// Called when graceful exit is accepted: the probe stops, and a flush of the
/// log writer is scheduled by the watchdog ahead of the hard exit.
pub fn on_exit_accepted() {
    stall::stop();
    tracing::info!("shell exit accepted");
}

/// Best-effort bounded flush of buffered log lines.
pub fn flush_for_exit(budget: Duration) {
    logging::flush_best_effort(budget);
}

/// Wraps the application's single invoke handler. Records, for every command,
/// the duration of the synchronous dispatch on the calling (main) thread:
/// async commands therefore measure only their spawn, not their awaited body.
/// Command semantics are untouched: the inner handler receives the same
/// `Invoke` and its result is returned unchanged.
pub fn instrument_handler<R, F>(inner: F) -> impl Fn(Invoke<R>) -> bool + Send + Sync + 'static
where
    R: Runtime,
    F: Fn(Invoke<R>) -> bool + Send + Sync + 'static,
{
    move |invoke: Invoke<R>| {
        let entry = perf().commands.entry(invoke.message.command());
        // Stack copy: no per-call heap allocation, with or without debug logging.
        let label = LabelBuf::new(invoke.message.webview_ref().label());
        let span = tracing::debug_span!("ipc", command = %entry.name, webview = %label.as_str());
        let _entered = span.enter();
        let started = Instant::now();
        let handled = inner(invoke);
        note_dispatch(&entry, label.as_str(), started.elapsed());
        handled
    }
}

/// Webview label copied into a fixed buffer (labels are short ASCII identifiers;
/// longer ones are cut at a character boundary).
struct LabelBuf {
    len: usize,
    bytes: [u8; 48],
}

impl LabelBuf {
    fn new(label: &str) -> Self {
        let mut end = label.len().min(48);
        while !label.is_char_boundary(end) {
            end -= 1;
        }
        let mut bytes = [0_u8; 48];
        bytes[..end].copy_from_slice(&label.as_bytes()[..end]);
        Self { len: end, bytes }
    }

    fn as_str(&self) -> &str {
        std::str::from_utf8(&self.bytes[..self.len]).unwrap_or("")
    }
}

/// Renders a value on one line so a multi-line error (process stderr, paths with
/// newlines, renderer text) cannot forge or split log records.
pub fn one_line(value: impl std::fmt::Display) -> String {
    let text = value.to_string();
    if !text.chars().any(char::is_control) {
        return text;
    }
    let mut out = String::with_capacity(text.len() + 8);
    for character in text.chars() {
        match character {
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push(' '),
            other if other.is_control() => out.push('?'),
            other => out.push(other),
        }
    }
    out
}

/// Records one dispatch and emits the `debug`/`warn` events. Returns whether it
/// was slow. Fields are limited to name, label and duration.
pub fn note_dispatch(entry: &CommandEntry, webview: &str, elapsed: Duration) -> bool {
    entry.dispatch.record(elapsed);
    let elapsed_us = elapsed.as_micros() as u64;
    tracing::debug!(elapsed_us, "ipc dispatch");
    let slow = elapsed > stats::SLOW_DISPATCH_WARN;
    if slow {
        entry
            .slow
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        tracing::warn!(
            command = %entry.name,
            webview,
            elapsed_ms = elapsed.as_millis() as u64,
            "slow main-thread command dispatch"
        );
    }
    slow
}

/// Records the serialized size of a high-volume payload on sampled calls only.
pub fn record_payload(kind: PayloadKind, value: &impl Serialize) {
    perf().payloads.record(kind, value);
}

/// Logs a panic after the taskbar has been restored. Thread, location and the
/// redacted, length-capped payload text.
pub fn log_panic(info: &std::panic::PanicHookInfo<'_>) {
    let thread = std::thread::current();
    let location = info
        .location()
        .map(|location| {
            format!(
                "{}:{}:{}",
                location.file(),
                location.line(),
                location.column()
            )
        })
        .unwrap_or_else(|| "<unknown>".to_string());
    let payload = info.payload();
    let (payload_type, payload_len) = if let Some(text) = payload.downcast_ref::<&str>() {
        ("str", text.len())
    } else if let Some(text) = payload.downcast_ref::<String>() {
        ("String", text.len())
    } else {
        ("other", 0)
    };
    // The persisted record carries no payload text (it may embed paths or user data);
    // the redacted text exists only at debug level.
    tracing::error!(
        thread = thread.name().unwrap_or("<unnamed>"),
        location = %location,
        payload_type,
        payload_len,
        "panic"
    );
    tracing::debug!(payload = %one_line(panic_payload_text(payload)), "panic payload");
}

pub fn panic_payload_text(payload: &(dyn std::any::Any + Send)) -> String {
    let raw = payload
        .downcast_ref::<&str>()
        .map(|text| (*text).to_string())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "<non-string panic payload>".to_string());
    truncate_chars(&crate::diagnostics::redact_text(&raw), PANIC_PAYLOAD_LIMIT)
}

pub fn truncate_chars(text: &str, limit: usize) -> String {
    match text.char_indices().nth(limit) {
        Some((index, _)) => format!("{}...", &text[..index]),
        None => text.to_string(),
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct LoggingReport {
    pub active: bool,
    #[specta(type = specta_typescript::Number)]
    pub max_files: usize,
    pub env_var: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filter_source: Option<&'static str>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ProcessMemory {
    #[specta(type = specta_typescript::Number)]
    pub working_set_bytes: u64,
    #[specta(type = specta_typescript::Number)]
    pub peak_working_set_bytes: u64,
    #[specta(type = specta_typescript::Number)]
    pub pagefile_bytes: u64,
}

/// Additive `performance` section of `export_diagnostics`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct PerformanceReport {
    #[specta(type = Vec<specta_typescript::Number>)]
    pub bucket_upper_bounds_us: Vec<u64>,
    pub logging: LoggingReport,
    pub commands: Vec<CommandSnapshot>,
    pub ui_stalls: StallSnapshot,
    pub payloads: Vec<PayloadSnapshot>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub process: Option<ProcessMemory>,
}

pub fn performance_report() -> PerformanceReport {
    let stats = perf();
    PerformanceReport {
        bucket_upper_bounds_us: stats::BUCKET_UPPER_BOUNDS_US.to_vec(),
        logging: LoggingReport {
            active: logging::is_active(),
            max_files: logging::MAX_LOG_FILES,
            env_var: logging::LOG_ENV_VAR,
            filter_source: FILTER_SOURCE.get().copied(),
        },
        commands: stats.commands.snapshot(),
        ui_stalls: stats.stalls.snapshot(),
        payloads: stats.payloads.snapshot(),
        process: current_process_memory(),
    }
}

#[cfg(windows)]
fn current_process_memory() -> Option<ProcessMemory> {
    use windows::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows::Win32::System::Threading::GetCurrentProcess;

    let mut counters = PROCESS_MEMORY_COUNTERS::default();
    let size = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    counters.cb = size;
    // SAFETY: the pseudo-handle is valid for this process and `counters` is a
    // correctly sized, writable PROCESS_MEMORY_COUNTERS.
    let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, size) };
    ok.as_bool().then_some(ProcessMemory {
        working_set_bytes: counters.WorkingSetSize as u64,
        peak_working_set_bytes: counters.PeakWorkingSetSize as u64,
        pagefile_bytes: counters.PagefileUsage as u64,
    })
}

#[cfg(not(windows))]
fn current_process_memory() -> Option<ProcessMemory> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn note_dispatch_counts_slow_calls_only_above_threshold() {
        let entry = CommandEntry::new("example_command");
        assert!(!note_dispatch(&entry, "top-bar", Duration::from_millis(50)));
        assert!(note_dispatch(&entry, "top-bar", Duration::from_millis(51)));
        let snapshot = entry.dispatch.snapshot();
        assert_eq!(snapshot.count, 2);
        assert_eq!(entry.slow.load(std::sync::atomic::Ordering::Relaxed), 1);
    }

    #[test]
    fn panic_payload_is_redacted_and_bounded() {
        let long = "x".repeat(2_000);
        let text = panic_payload_text(&long);
        assert!(text.chars().count() <= PANIC_PAYLOAD_LIMIT + 3);
        assert!(text.ends_with("..."));

        let redacted = panic_payload_text(&String::from("failed with Bearer secret-token"));
        assert_eq!(redacted, "failed with Bearer [REDACTED]");

        assert_eq!(
            panic_payload_text(&42_u32),
            "<non-string panic payload>".to_string()
        );
    }

    #[test]
    fn one_line_escapes_line_breaks_and_controls() {
        assert_eq!(one_line("a\nb\r\nc"), "a\\nb\\r\\nc");
        assert_eq!(one_line("plain"), "plain");
        assert_eq!(one_line("x\u{7}y"), "x?y");
    }

    #[test]
    fn label_buffer_keeps_short_labels_and_cuts_on_a_char_boundary() {
        assert_eq!(LabelBuf::new("top-bar").as_str(), "top-bar");
        let long = "\u{e9}".repeat(40);
        let cut = LabelBuf::new(&long);
        assert!(cut.as_str().chars().all(|c| c == '\u{e9}'));
        assert!(cut.as_str().len() <= 48);
    }

    #[test]
    fn instrument_handler_keeps_results_counts_dispatches_and_rejects_unknown_commands() {
        use tauri::ipc::{CallbackFn, InvokeBody};
        use tauri::test::{get_ipc_response, mock_builder, mock_context, noop_assets, INVOKE_KEY};

        #[tauri::command]
        fn instrumented_ping() -> String {
            "pong".to_string()
        }
        let app = mock_builder()
            .invoke_handler(instrument_handler(tauri::generate_handler![
                instrumented_ping
            ]))
            .build(mock_context(noop_assets()))
            .expect("mock app");
        let webview = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
            .build()
            .expect("mock window");
        let request = |cmd: &str| tauri::webview::InvokeRequest {
            cmd: cmd.into(),
            callback: CallbackFn(0),
            error: CallbackFn(1),
            url: "http://tauri.localhost".parse().expect("url"),
            body: InvokeBody::default(),
            headers: Default::default(),
            invoke_key: INVOKE_KEY.to_string(),
        };
        let count = || {
            perf()
                .commands
                .entry("instrumented_ping")
                .dispatch
                .snapshot()
                .count
        };
        let before = count();
        let response = get_ipc_response(&webview, request("instrumented_ping")).expect("handled");
        assert_eq!(response.deserialize::<String>().expect("string"), "pong");
        assert_eq!(count(), before + 1, "dispatch counter increments once");
        assert!(
            get_ipc_response(&webview, request("no_such_command")).is_err(),
            "an unknown command is not handled"
        );
        assert_eq!(
            count(),
            before + 1,
            "unknown commands do not touch the counter"
        );
    }

    #[test]
    fn truncate_chars_respects_char_boundaries() {
        assert_eq!(truncate_chars("abc", 5), "abc");
        assert_eq!(truncate_chars("aébcd", 2), "aé...");
        assert_eq!(truncate_chars("", 0), "");
    }

    #[test]
    fn performance_report_is_camel_case_and_additive_friendly() {
        let json = serde_json::to_value(performance_report()).unwrap();
        for key in [
            "bucketUpperBoundsUs",
            "logging",
            "commands",
            "uiStalls",
            "payloads",
        ] {
            assert!(json.get(key).is_some(), "missing {key}");
        }
        assert_eq!(json["logging"]["maxFiles"], logging::MAX_LOG_FILES);
        assert!(json["uiStalls"]["latency"]["p95Us"].is_number());
        assert_eq!(
            json["payloads"].as_array().unwrap().len(),
            PayloadKind::ALL.len()
        );
    }

    #[cfg(windows)]
    #[test]
    fn process_memory_is_reported_for_the_current_process() {
        let memory = current_process_memory().expect("memory counters");
        assert!(memory.working_set_bytes > 0);
        assert!(memory.peak_working_set_bytes >= memory.working_set_bytes);
    }
}
