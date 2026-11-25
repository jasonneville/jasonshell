//! Rust-owned search usage: how often each stable result was activated, and the ranking boost it earns.
//!
//! The book lives in the `searchUsage` UI-state section (`{"version":1,"counts":{"<key>":<count>}}`).
//! Keys are stable record identities only: apps, files and folders, settings, saved Quick Commands,
//! bookmarks and static plugin entries. Typed text never becomes a key (calculator input, web queries,
//! clipboard text, plugin template text, window handles), so usage can never record what was typed.
//! The stored key is a hash of the identity (`h1:` + 32 hex digits), so the saved book never names a path.

use crate::search::contracts::{SearchProviderId, SearchResult, SearchResultKind};
use crate::ui_state::{self, UiStateSectionName};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use tauri::AppHandle;

pub(crate) const MAX_USAGE_BOOST: i32 = 80;
pub(crate) const MAX_USAGE_KEYS: usize = 1000;
pub(crate) const MAX_USAGE_KEY_CHARS: usize = 256;
pub(crate) const MAX_USAGE_COUNT: u32 = 1_000_000;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct UsageBook {
    counts: BTreeMap<String, u32>,
}

impl UsageBook {
    /// One more activation of `key`. Empty and over-long keys are ignored; at the cap the least used
    /// OTHER key (ties: smallest key) makes room, so the key just recorded is never its own victim.
    pub(crate) fn record(&mut self, key: &str) {
        let chars = key.chars().count();
        if chars == 0 || chars > MAX_USAGE_KEY_CHARS {
            return;
        }
        let count = self.counts.entry(key.to_string()).or_insert(0);
        *count = count.saturating_add(1).min(MAX_USAGE_COUNT);
        if self.counts.len() > MAX_USAGE_KEYS {
            let victim = self
                .counts
                .iter()
                .filter(|(other, _)| other.as_str() != key)
                .min_by(|a, b| a.1.cmp(b.1).then_with(|| a.0.cmp(b.0)))
                .map(|(other, _)| other.clone());
            if let Some(victim) = victim {
                self.counts.remove(&victim);
            }
        }
    }

    /// Ranking bonus: 0 for an unseen key, positive from the first use, monotonic, capped.
    pub(crate) fn boost(&self, key: &str) -> i32 {
        match self.counts.get(key) {
            None | Some(0) => 0,
            Some(count) => {
                let raw = 12.0 + 14.0 * f64::from(*count).log2();
                (raw.round() as i32).min(MAX_USAGE_BOOST)
            }
        }
    }

    pub(crate) fn to_section_value(&self) -> Value {
        let counts: Map<String, Value> = self
            .counts
            .iter()
            .map(|(key, count)| (key.clone(), json!(count)))
            .collect();
        json!({ "version": 1, "counts": counts })
    }

    /// The exact shape the UI-state store validates; anything else is `None`.
    pub(crate) fn from_section_value(value: &Value) -> Option<Self> {
        let object = value.as_object()?;
        if object.len() != 2 || object.get("version")?.as_u64() != Some(1) {
            return None;
        }
        let counts = object.get("counts")?.as_object()?;
        if counts.len() > MAX_USAGE_KEYS {
            return None;
        }
        let mut book = BTreeMap::new();
        for (key, count) in counts {
            let chars = key.chars().count();
            if chars == 0 || chars > MAX_USAGE_KEY_CHARS {
                return None;
            }
            let count = u32::try_from(count.as_u64()?).ok()?;
            if count == 0 || count > MAX_USAGE_COUNT {
                return None;
            }
            book.insert(key.clone(), count);
        }
        Some(Self { counts: book })
    }
}

/// The stable identity a row's usage is counted under, or `None` for rows that must never be counted.
pub(crate) fn usage_key(row: &SearchResult) -> Option<String> {
    let counted = match (row.provider_id, row.kind) {
        (SearchProviderId::Clipboard | SearchProviderId::WindowActions, _) => false,
        (SearchProviderId::Plugins, _) => !is_template_plugin_row(row),
        (_, SearchResultKind::App | SearchResultKind::Folder | SearchResultKind::File) => true,
        (_, SearchResultKind::Setting | SearchResultKind::Bookmark) => true,
        (SearchProviderId::Commands, SearchResultKind::Command) => true,
        _ => false,
    };
    if !counted {
        return None;
    }
    let key = row.record_key.trim();
    let key = if key.is_empty() { row.id.trim() } else { key };
    (!key.is_empty()).then(|| hashed_key(key))
}

/// Prefix of every stored key: a key without it is a legacy plain one and is not trusted.
const HASHED_KEY_PREFIX: &str = "h1:";

/// The stored form of a record key: a truncated SHA-256, so the saved book never holds a file path, a
/// folder, an application location or a URL. Counting needs equality only, and equal keys hash equally.
fn hashed_key(key: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(key.as_bytes());
    let hex: String = digest[..16]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!("{HASHED_KEY_PREFIX}{hex}")
}

impl UsageBook {
    /// Drops keys that are not in the hashed form: books saved before keys were hashed (or migrated from
    /// the old renderer-side store) held plain paths and are discarded rather than kept on disk.
    fn without_plain_keys(mut self) -> Self {
        self.counts
            .retain(|key, _| key.starts_with(HASHED_KEY_PREFIX));
        self
    }
}

/// Template rows carry the typed text in their record key (`plugin:<id>:<entry>:<text>`).
fn is_template_plugin_row(row: &SearchResult) -> bool {
    row.record_key.matches(':').count() > 2
}

/// Cached book keyed by the saved section revision: a search costs a revision check, not a parse.
static CACHE: Mutex<Option<(u32, Arc<UsageBook>)>> = Mutex::new(None);

/// The saved usage book for ranking. Unreadable or invalid data ranks as no usage.
pub(crate) fn current_book(app_handle: &AppHandle) -> Arc<UsageBook> {
    let Ok(store) = ui_state::store_for_app(app_handle) else {
        return Arc::default();
    };
    let Ok(revision) = store.section_revision(UiStateSectionName::SearchUsage) else {
        return Arc::default();
    };
    let mut cache = CACHE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some((cached, book)) = cache.as_ref() {
        if *cached == revision {
            return Arc::clone(book);
        }
    }
    let section = store
        .section(UiStateSectionName::SearchUsage)
        .ok()
        .filter(|section| section.revision == revision);
    let book = Arc::new(
        section
            .and_then(|section| section.value)
            .and_then(|value| UsageBook::from_section_value(&value))
            .map(UsageBook::without_plain_keys)
            .unwrap_or_default(),
    );
    *cache = Some((revision, Arc::clone(&book)));
    book
}

/// Counts one activation. Runs on a blocking worker (file write); a failure only means no boost.
pub(crate) fn record_activation(app_handle: &AppHandle, key: &str) -> Result<(), String> {
    ui_state::update_section_with_retry(app_handle, UiStateSectionName::SearchUsage, |current| {
        let mut book = current
            .value
            .as_ref()
            .and_then(UsageBook::from_section_value)
            .map(UsageBook::without_plain_keys)
            .unwrap_or_default();
        book.record(key);
        Some(book.to_section_value())
    })
    .map_err(|error| error.message)
}

#[cfg(test)]
#[path = "usage_tier3c_tests.rs"]
mod tier3c_tests;
