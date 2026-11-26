use crate::ipc::IpcError;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::State;

const DEFAULT_DIAGNOSTIC_CAPACITY: usize = 200;
const REDACTED: &str = "[REDACTED]";

#[derive(Default)]
pub struct DiagnosticsRuntimeState {
    entries: VecDeque<DiagnosticEntry>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq, specta::Type)]
#[serde(rename_all = "lowercase")]
pub enum DiagnosticLevel {
    Debug,
    Info,
    Warn,
    Error,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct IncomingDiagnosticEntry {
    pub level: DiagnosticLevel,
    pub source: String,
    pub message: String,
    #[serde(default)]
    #[specta(type = std::collections::BTreeMap<String, specta_typescript::Unknown>)]
    pub fields: Map<String, Value>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticEntry {
    #[specta(type = specta_typescript::Number)]
    pub timestamp_epoch_ms: u128,
    pub level: DiagnosticLevel,
    pub source: String,
    pub message: String,
    #[specta(type = std::collections::BTreeMap<String, specta_typescript::Unknown>)]
    pub fields: Map<String, Value>,
}

#[derive(Clone, Debug, Serialize, PartialEq, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticExport {
    #[specta(type = specta_typescript::Number)]
    pub generated_at_epoch_ms: u128,
    pub entries: Vec<DiagnosticEntry>,
    /// Additive: command dispatch stats, UI stalls, payload sizes, process memory.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub performance: Option<crate::observability::PerformanceReport>,
}

pub fn diagnostics_state() -> Mutex<DiagnosticsRuntimeState> {
    Mutex::new(DiagnosticsRuntimeState::default())
}

#[tauri::command]
#[specta::specta]
pub fn record_diagnostic(
    state: State<'_, Mutex<DiagnosticsRuntimeState>>,
    entry: IncomingDiagnosticEntry,
) -> Result<(), IpcError> {
    let mut guard = state
        .lock()
        .map_err(|_| "diagnostics state is unavailable".to_string())?;
    record_diagnostic_entry(&mut guard, entry, current_epoch_ms());
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn export_diagnostics(
    state: State<'_, Mutex<DiagnosticsRuntimeState>>,
) -> Result<DiagnosticExport, IpcError> {
    let guard = state
        .lock()
        .map_err(|_| "diagnostics state is unavailable".to_string())?;
    Ok(DiagnosticExport {
        generated_at_epoch_ms: current_epoch_ms(),
        entries: guard.entries.iter().cloned().collect(),
        performance: Some(crate::observability::performance_report()),
    })
}

fn record_diagnostic_entry(
    state: &mut DiagnosticsRuntimeState,
    entry: IncomingDiagnosticEntry,
    timestamp_epoch_ms: u128,
) {
    let entry = DiagnosticEntry {
        timestamp_epoch_ms,
        level: entry.level,
        source: redact_text(&entry.source),
        message: redact_text(&entry.message),
        fields: redact_fields(entry.fields),
    };
    trace_diagnostic(&entry);
    state.entries.push_back(entry);

    while state.entries.len() > DEFAULT_DIAGNOSTIC_CAPACITY {
        state.entries.pop_front();
    }
}

const TRACE_TEXT_LIMIT: usize = 512;
const TRACE_FIELDS_LIMIT: usize = 1024;

/// Per-source budget for mirroring renderer diagnostics into the file log: a noisy
/// surface cannot flood the log (the in-memory ring and export are unaffected).
const MIRROR_LINES_PER_WINDOW: u32 = 20;
const MIRROR_WINDOW: std::time::Duration = std::time::Duration::from_secs(10);
const MIRROR_MAX_SOURCES: usize = 64;

struct MirrorBudget {
    window_start: std::time::Instant,
    used: u32,
    suppressed: u32,
}

static MIRROR_BUDGETS: std::sync::LazyLock<Mutex<std::collections::HashMap<String, MirrorBudget>>> =
    std::sync::LazyLock::new(|| Mutex::new(std::collections::HashMap::new()));

/// Returns (allowed, suppressed-count-to-report) for one mirrored line.
fn mirror_admission(source: &str, now: std::time::Instant) -> (bool, u32) {
    let Ok(mut budgets) = MIRROR_BUDGETS.lock() else {
        return (true, 0);
    };
    mirror_admission_in(&mut budgets, source, now)
}

/// The admission rule over an explicit budget table (testable without the global).
fn mirror_admission_in(
    budgets: &mut std::collections::HashMap<String, MirrorBudget>,
    source: &str,
    now: std::time::Instant,
) -> (bool, u32) {
    let key = if budgets.contains_key(source) || budgets.len() < MIRROR_MAX_SOURCES {
        source
    } else {
        "<other>"
    };
    let budget = budgets.entry(key.to_owned()).or_insert(MirrorBudget {
        window_start: now,
        used: 0,
        suppressed: 0,
    });
    let mut report = 0;
    if now.duration_since(budget.window_start) >= MIRROR_WINDOW {
        report = std::mem::take(&mut budget.suppressed);
        budget.window_start = now;
        budget.used = 0;
    }
    if budget.used < MIRROR_LINES_PER_WINDOW {
        budget.used += 1;
        (true, report)
    } else {
        budget.suppressed += 1;
        (false, report)
    }
}

/// Mirrors an already redacted renderer diagnostic into the file log.
fn trace_diagnostic(entry: &DiagnosticEntry) {
    use crate::observability::{one_line, truncate_chars};
    let source = one_line(truncate_chars(&entry.source, 64));
    let (allowed, suppressed) = mirror_admission(&source, std::time::Instant::now());
    if suppressed > 0 {
        tracing::warn!(target: "jason_shell::renderer", source = %source, suppressed, "renderer diagnostics were rate limited");
    }
    if !allowed {
        return;
    }
    let message = one_line(truncate_chars(&entry.message, TRACE_TEXT_LIMIT));
    let fields = if entry.fields.is_empty() {
        String::new()
    } else {
        one_line(truncate_chars(
            &serde_json::to_string(&entry.fields).unwrap_or_default(),
            TRACE_FIELDS_LIMIT,
        ))
    };
    match entry.level {
        DiagnosticLevel::Debug => {
            tracing::debug!(target: "jason_shell::renderer", source = %source, fields = %fields, "{message}")
        }
        DiagnosticLevel::Info => {
            tracing::info!(target: "jason_shell::renderer", source = %source, fields = %fields, "{message}")
        }
        DiagnosticLevel::Warn => {
            tracing::warn!(target: "jason_shell::renderer", source = %source, fields = %fields, "{message}")
        }
        DiagnosticLevel::Error => {
            tracing::error!(target: "jason_shell::renderer", source = %source, fields = %fields, "{message}")
        }
    }
}

fn redact_fields(fields: Map<String, Value>) -> Map<String, Value> {
    fields
        .into_iter()
        .map(|(key, value)| {
            let value = if is_secret_key(&key) {
                Value::String(REDACTED.to_string())
            } else {
                redact_value(value)
            };
            (key, value)
        })
        .collect()
}

fn redact_value(value: Value) -> Value {
    match value {
        Value::String(text) => Value::String(redact_text(&text)),
        Value::Array(items) => Value::Array(items.into_iter().map(redact_value).collect()),
        Value::Object(fields) => Value::Object(redact_fields(fields)),
        value => value,
    }
}

const MASK: &str = "***";
/// Flag names (without their `--`, `-` or `/` prefix) whose next word is a secret.
const SECRET_FLAG_NAMES: [&str; 7] = [
    "password",
    "passwd",
    "token",
    "api-key",
    "apikey",
    "secret",
    "client-secret",
];
/// Last name segment that marks a key as secret (`db_pass`, `auth_token`, `APIKEY`).
const SECRET_LAST_SEGMENTS: [&str; 9] = [
    "pass",
    "password",
    "passwd",
    "passphrase",
    "pwd",
    "secret",
    "token",
    "auth",
    "authorization",
];
/// Long markers that also match as a suffix of the last segment (`PGPASSWORD`,
/// `GITHUBTOKEN`, `APIKEY`). Short ones (`pass`, `auth`) stay whole-segment so
/// `bypass` is not masked.
const SECRET_SUFFIX_MARKERS: [&str; 6] = [
    "password",
    "passwd",
    "passphrase",
    "secret",
    "token",
    "apikey",
];

/// Masks secrets in command-line style text. Pure and idempotent: secret values
/// become `***`, all other text (including whitespace) is preserved.
pub(crate) fn mask_command_line(text: &str) -> String {
    let tokens = tokenize_words(text);
    let mut out = String::with_capacity(text.len());
    let mut previous_word = String::new();
    let mut index = 0;
    while index < tokens.len() {
        let (is_space, token) = tokens[index];
        if is_space {
            out.push_str(token);
            index += 1;
            continue;
        }
        let trimmed = token.trim_matches(['"', '\'']).to_ascii_lowercase();
        let next = mask_word(&tokens, index, &trimmed, &previous_word, &mut out);
        previous_word = trimmed;
        index = next;
    }
    out
}

fn tokenize_words(text: &str) -> Vec<(bool, &str)> {
    let mut tokens = Vec::new();
    let mut start = 0;
    let mut current_space: Option<bool> = None;
    for (offset, ch) in text.char_indices() {
        let space = ch.is_whitespace();
        match current_space {
            Some(kind) if kind == space => {}
            Some(kind) => {
                tokens.push((kind, &text[start..offset]));
                start = offset;
                current_space = Some(space);
            }
            None => current_space = Some(space),
        }
    }
    if let Some(kind) = current_space {
        tokens.push((kind, &text[start..]));
    }
    tokens
}

/// Emits the (possibly masked) word at `index`; returns the next token index.
fn mask_word(
    tokens: &[(bool, &str)],
    index: usize,
    trimmed_lower: &str,
    previous_word: &str,
    out: &mut String,
) -> usize {
    let word = tokens[index].1;
    // `key=value`, `--key=value`, `-Dkey=value`, `/key:value`.
    if let Some(sep) = word.find(['=', ':']) {
        if sep + 1 < word.len() && is_secret_key_name(clean_key(&word[..sep])) {
            out.push_str(&word[..=sep]);
            return mask_value_span(tokens, index, sep + 1, out);
        }
    }
    if is_secret_flag_word(trimmed_lower) {
        out.push_str(word);
        return mask_following_value(tokens, index + 1, out);
    }
    if trimmed_lower == "bearer" || (trimmed_lower == "basic" && previous_word == "authorization:")
    {
        out.push_str(word);
        return mask_following_value(tokens, index + 1, out);
    }
    out.push_str(&mask_query_values(&mask_url_credentials(word)));
    index + 1
}

/// Strips a leading `-D` (Java property), `-`, `--`, `/` and quote characters.
fn clean_key(key: &str) -> &str {
    match key.get(..2) {
        Some(prefix) if prefix.eq_ignore_ascii_case("-d") => &key[2..],
        _ => key.trim_start_matches(['"', '\'', '/', '-']),
    }
}

/// `-Password`, `--token`, `/secret`, ... (a bare `token` word is not a flag).
fn is_secret_flag_word(trimmed_lower: &str) -> bool {
    let name = trimmed_lower.trim_start_matches(['-', '/']);
    name.len() < trimmed_lower.len() && SECRET_FLAG_NAMES.contains(&name)
}

/// Splits a key on `_ . -` and camelCase boundaries into lowercase segments.
fn key_segments(key: &str) -> Vec<String> {
    let mut segments = Vec::new();
    let mut current = String::new();
    let mut previous_lower = false;
    for ch in key.chars() {
        if matches!(ch, '_' | '.' | '-') {
            if !current.is_empty() {
                segments.push(std::mem::take(&mut current));
            }
            previous_lower = false;
            continue;
        }
        if ch.is_ascii_uppercase() && previous_lower && !current.is_empty() {
            segments.push(std::mem::take(&mut current));
        }
        previous_lower = ch.is_ascii_lowercase() || ch.is_ascii_digit();
        current.push(ch.to_ascii_lowercase());
    }
    if !current.is_empty() {
        segments.push(current);
    }
    segments
}

/// Word-segment match: `password`, `db_pass`, `auth_token`, `apiKey`, `client_secret`
/// are secret; `passed`, `bypass`, `authors`, `authorized`, `token_count` are not.
fn is_secret_key_name(key: &str) -> bool {
    if key.is_empty()
        || !key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
    {
        return false;
    }
    let segments = key_segments(key);
    let Some(last) = segments.last() else {
        return false;
    };
    if SECRET_LAST_SEGMENTS.contains(&last.as_str())
        || SECRET_SUFFIX_MARKERS
            .iter()
            .any(|marker| last.ends_with(marker))
    {
        return true;
    }
    last == "key"
        && segments
            .len()
            .checked_sub(2)
            .and_then(|i| segments.get(i))
            .is_some_and(|prev| matches!(prev.as_str(), "api" | "secret" | "private" | "access"))
}

/// Masks sensitive `?key=value` / `&key=value` query parameters in a word.
fn mask_query_values(word: &str) -> String {
    if !word.contains(['?', '&']) {
        return word.to_string();
    }
    let mut result = String::with_capacity(word.len());
    let mut rest = word;
    while let Some(start) = rest.find(['?', '&']) {
        result.push_str(&rest[..=start]);
        rest = &rest[start + 1..];
        let key_end = rest.find(['=', '&', '#']).unwrap_or(rest.len());
        let is_param = rest[key_end..].starts_with('=');
        if is_param && is_secret_key_name(&rest[..key_end]) {
            let value_start = key_end + 1;
            let value_len = rest[value_start..]
                .find(['&', '#', '"', '\''])
                .unwrap_or(rest.len() - value_start);
            result.push_str(&rest[..value_start]);
            result.push_str(MASK);
            rest = &rest[value_start + value_len..];
        }
    }
    result.push_str(rest);
    result
}

/// Copies whitespace from `start` then masks the next word as a secret value.
fn mask_following_value(tokens: &[(bool, &str)], start: usize, out: &mut String) -> usize {
    let mut cursor = start;
    while cursor < tokens.len() && tokens[cursor].0 {
        cursor += 1;
    }
    if cursor >= tokens.len() {
        return start;
    }
    for (_, space) in &tokens[start..cursor] {
        out.push_str(space);
    }
    mask_value_span(tokens, cursor, 0, out)
}

/// Masks a value beginning `skip` bytes into the word at `index`. A quoted
/// value is hidden completely, even when it spans whitespace. Returns the next
/// unconsumed token index.
fn mask_value_span(tokens: &[(bool, &str)], index: usize, skip: usize, out: &mut String) -> usize {
    let rest = &tokens[index].1[skip..];
    if rest.is_empty() {
        return index + 1;
    }
    let first = rest.chars().next().unwrap_or(' ');
    if first == '"' || first == '\'' {
        out.push_str(MASK);
        if rest[1..].contains(first) {
            return index + 1;
        }
        let mut cursor = index + 1;
        while cursor < tokens.len() {
            let closes = tokens[cursor].1.contains(first);
            cursor += 1;
            if closes {
                break;
            }
        }
        return cursor;
    }
    let trailing_len = rest.len() - rest.trim_end_matches(['"', '\'']).len();
    out.push_str(MASK);
    out.push_str(&rest[rest.len() - trailing_len..]);
    index + 1
}

/// `scheme://user:pass@host` -> `scheme://user:***@host`.
fn mask_url_credentials(word: &str) -> String {
    let mut result = String::with_capacity(word.len());
    let mut remaining = word;
    while let Some(scheme_end) = remaining.find("://") {
        let authority_start = scheme_end + 3;
        result.push_str(&remaining[..authority_start]);
        let after = &remaining[authority_start..];
        let authority_len = after
            .find(['/', '?', '#', '"', '\''])
            .unwrap_or(after.len());
        let authority = &after[..authority_len];
        match authority.rfind('@') {
            Some(at) if authority[..at].contains(':') => {
                let userinfo = &authority[..at];
                let colon = userinfo.find(':').unwrap_or(0);
                result.push_str(&userinfo[..=colon]);
                result.push_str(MASK);
                result.push_str(&authority[at..]);
            }
            _ => result.push_str(authority),
        }
        remaining = &after[authority_len..];
    }
    result.push_str(remaining);
    result
}

pub(crate) fn redact_text(text: &str) -> String {
    let masked = mask_command_line(text);
    let mut redacted = Vec::new();
    for token in masked.split_whitespace() {
        if token.to_ascii_lowercase().starts_with("bearer") {
            redacted.push("Bearer");
        } else if redacted.last().copied() == Some("Bearer") {
            redacted.push(REDACTED);
        } else {
            redacted.push(token);
        }
    }
    redacted.join(" ")
}

fn is_secret_key(key: &str) -> bool {
    let key = key.to_ascii_lowercase();
    [
        "token",
        "secret",
        "password",
        "credential",
        "api_key",
        "apikey",
        "authorization",
        "cookie",
    ]
    .iter()
    .any(|needle| key.contains(needle))
}

fn current_epoch_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mirror_admission_allows_the_budget_then_suppresses_and_reports_next_window() {
        let mut budgets = std::collections::HashMap::new();
        let start = std::time::Instant::now();
        for _ in 0..MIRROR_LINES_PER_WINDOW {
            assert_eq!(
                mirror_admission_in(&mut budgets, "surface", start),
                (true, 0)
            );
        }
        // Over budget inside the window: dropped, nothing to report yet.
        for _ in 0..5 {
            assert_eq!(
                mirror_admission_in(&mut budgets, "surface", start),
                (false, 0)
            );
        }
        // Another source has its own budget.
        assert_eq!(mirror_admission_in(&mut budgets, "other", start), (true, 0));
        // The next window admits again and reports what was dropped, once.
        let later = start + MIRROR_WINDOW;
        assert_eq!(
            mirror_admission_in(&mut budgets, "surface", later),
            (true, 5)
        );
        assert_eq!(
            mirror_admission_in(&mut budgets, "surface", later),
            (true, 0)
        );
    }

    #[test]
    fn mirror_admission_bounds_the_number_of_tracked_sources() {
        let mut budgets = std::collections::HashMap::new();
        let now = std::time::Instant::now();
        for index in 0..MIRROR_MAX_SOURCES {
            assert!(mirror_admission_in(&mut budgets, &format!("source-{index}"), now).0);
        }
        // Past the cap new sources share one bucket instead of growing the table.
        for index in 0..(MIRROR_LINES_PER_WINDOW as usize + 3) {
            let (allowed, _) = mirror_admission_in(&mut budgets, &format!("extra-{index}"), now);
            assert_eq!(allowed, index < MIRROR_LINES_PER_WINDOW as usize);
        }
        assert_eq!(budgets.len(), MIRROR_MAX_SOURCES + 1);
        // Known sources keep their own budget.
        assert!(mirror_admission_in(&mut budgets, "source-0", now).0);
    }

    fn incoming(message: &str) -> IncomingDiagnosticEntry {
        IncomingDiagnosticEntry {
            level: DiagnosticLevel::Warn,
            source: "settings".to_string(),
            message: message.to_string(),
            fields: Map::new(),
        }
    }

    #[test]
    fn export_adds_performance_section_without_changing_existing_fields() {
        let export = DiagnosticExport {
            generated_at_epoch_ms: 5,
            entries: Vec::new(),
            performance: Some(crate::observability::performance_report()),
        };
        let json = serde_json::to_value(&export).unwrap();
        assert_eq!(json["generatedAtEpochMs"], 5);
        assert!(json["entries"].as_array().unwrap().is_empty());
        assert!(json["performance"]["uiStalls"].is_object());
        assert!(json["performance"]["commands"].is_array());

        let legacy = DiagnosticExport {
            performance: None,
            ..export
        };
        let json = serde_json::to_value(&legacy).unwrap();
        assert!(json.get("performance").is_none());
    }

    #[test]
    fn trace_diagnostic_accepts_every_level_after_redaction() {
        let mut state = DiagnosticsRuntimeState::default();
        for level in [
            DiagnosticLevel::Debug,
            DiagnosticLevel::Info,
            DiagnosticLevel::Warn,
            DiagnosticLevel::Error,
        ] {
            let mut entry = incoming("token Bearer abc");
            entry.level = level;
            record_diagnostic_entry(&mut state, entry, 1);
        }
        assert!(state
            .entries
            .iter()
            .all(|entry| entry.message == "token Bearer [REDACTED]"));
    }

    #[test]
    fn diagnostic_ring_buffer_is_bounded() {
        let mut state = DiagnosticsRuntimeState::default();
        for index in 0..(DEFAULT_DIAGNOSTIC_CAPACITY + 3) {
            record_diagnostic_entry(
                &mut state,
                incoming(&format!("entry {index}")),
                index as u128,
            );
        }

        assert_eq!(state.entries.len(), DEFAULT_DIAGNOSTIC_CAPACITY);
        assert_eq!(state.entries.front().unwrap().message, "entry 3");
    }

    #[test]
    fn diagnostics_redact_secret_fields_and_bearer_tokens() {
        let mut fields = Map::new();
        fields.insert("apiToken".to_string(), Value::String("abc".to_string()));
        fields.insert(
            "path".to_string(),
            Value::String("Bearer should-not-export".to_string()),
        );
        let entry = IncomingDiagnosticEntry {
            level: DiagnosticLevel::Error,
            source: "auth".to_string(),
            message: "failed with Bearer secret-token".to_string(),
            fields,
        };
        let mut state = DiagnosticsRuntimeState::default();

        record_diagnostic_entry(&mut state, entry, 1);

        let exported = state.entries.pop_front().unwrap();
        assert_eq!(exported.message, "failed with Bearer [REDACTED]");
        assert_eq!(
            exported.fields["apiToken"],
            Value::String(REDACTED.to_string())
        );
        assert_eq!(
            exported.fields["path"],
            Value::String("Bearer [REDACTED]".to_string())
        );
    }
}

#[cfg(test)]
mod sec_tests;
