//! Rust-owned UI state (FE-41, FE-42): themes, UI preferences, the taskbar
//! launcher order and the top-bar control order.
//!
//! These used to live only in each WebView's `localStorage`, reconciled by a
//! BroadcastChannel + `storage` + CustomEvent triple broadcast. They now live in
//! one file beside the shell settings (`jasonshell-ui-state-v1.json`):
//!
//! * every section has its own revision; a save names the revision it was made
//!   against and loses with [`IpcErrorCode::Stale`] if another window won;
//! * one document revision orders the snapshots of the `ui-state` state feed, which
//!   every subscribed shell surface receives after the commit (and once on subscribe),
//!   so listeners drop anything older than what they already hold;
//! * writes are atomic (temp file + rename), a corrupt file is moved aside to a
//!   `.corrupt-<secs>.bak` and replaced by an empty store, and a file written by a
//!   newer schema is never touched: the store reads as empty and refuses writes;
//! * [`UiStateStore::migrate_if_absent`] seeds sections from a renderer's
//!   `localStorage` exactly once (first writer wins, later calls change nothing).
//!
//! The renderer validates and normalizes section contents (it owns the palette
//! and font models); Rust enforces shape, uniqueness and the size caps.

use crate::ipc::{IpcError, IpcErrorCode};
use crate::sync_ext::LockExt;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

/// A debug build (`tauri dev`, tests) shares the app-local data directory with the installed
/// shell, so it must never read or seed the real store. `tauri dev` also has its own localStorage
/// origin; a debug bundle does not, and the renderer backs up cached values it did not mirror.
#[cfg(debug_assertions)]
const UI_STATE_FILE: &str = "jasonshell-ui-state-v1.dev.json";
#[cfg(not(debug_assertions))]
const UI_STATE_FILE: &str = "jasonshell-ui-state-v1.json";
const UI_STATE_VERSION: u32 = 1;
const MAX_CUSTOM_THEMES: usize = 100;
const MAX_THEMES_BYTES: usize = 1024 * 1024;
const MAX_PREFERENCES_BYTES: usize = 64 * 1024;
const MAX_LAUNCHER_ORDER_ENTRIES: usize = 512;
const MAX_LAUNCHER_KEY_CHARS: usize = 1024;
const MAX_CONTROL_ORDER_ENTRIES: usize = 64;
const MAX_CONTROL_KEY_CHARS: usize = 64;
const MAX_THEME_ID_CHARS: usize = 160;
const MAX_SEARCH_USAGE_ENTRIES: usize = 1000;
const MAX_SEARCH_USAGE_KEY_CHARS: usize = 256;
const MAX_SEARCH_USAGE_COUNT: u64 = 1_000_000;
const MAX_SEARCH_USAGE_BYTES: usize = 256 * 1024;
const SEARCH_PANEL_MIN_WIDTH: u64 = 420;
const SEARCH_PANEL_MAX_WIDTH: u64 = 1_200;
const SEARCH_PANEL_MIN_HEIGHT: u64 = 320;
const SEARCH_PANEL_MAX_HEIGHT: u64 = 900;
const ISLAND_PANEL_MIN_WIDTH: u64 = 380;
const ISLAND_PANEL_MAX_WIDTH: u64 = 1_600;
const ISLAND_PANEL_MIN_HEIGHT: u64 = 600;
const ISLAND_PANEL_MAX_HEIGHT: u64 = 1_200;
const MAX_WEATHER_BYTES: usize = 16 * 1024;
const MAX_WEATHER_CITIES: usize = 10;
const MAX_WEATHER_TEXT_CHARS: usize = 100;
const MAX_NEWS_BYTES: usize = 16 * 1024;
const MAX_NEWS_TOPICS: usize = 16;
const MAX_NEWS_OUTLETS: usize = 32;
const MAX_NEWS_DISMISSED: usize = 16;
const MAX_NEWS_READ: usize = 200;
/// A saved time may be at most this far ahead of the clock (clock skew, not a clamp).
const NEWS_MAX_FUTURE_MS: i64 = 86_400_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum UiStateSectionName {
    Preferences,
    Themes,
    LauncherOrder,
    ControlOrder,
    SearchUsage,
    SearchPanel,
    Weather,
    IslandPanel,
    PanelGeometry,
    News,
}

impl UiStateSectionName {
    fn label(self) -> &'static str {
        match self {
            Self::Preferences => "preferences",
            Self::Themes => "themes",
            Self::LauncherOrder => "launcher order",
            Self::ControlOrder => "control order",
            Self::SearchUsage => "search usage",
            Self::SearchPanel => "search panel",
            Self::Weather => "weather",
            Self::IslandPanel => "island panel",
            Self::PanelGeometry => "panel geometry",
            Self::News => "news",
        }
    }
}

/// One stored section; revision 0 means "never written".
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct UiStateSection {
    pub revision: u32,
    #[serde(default)]
    #[specta(type = Option<specta_typescript::Unknown>)]
    pub value: Option<Value>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Document {
    version: u32,
    revision: u32,
    #[serde(default)]
    preferences: UiStateSection,
    #[serde(default)]
    themes: UiStateSection,
    #[serde(default)]
    launcher_order: UiStateSection,
    #[serde(default)]
    control_order: UiStateSection,
    #[serde(default)]
    search_usage: UiStateSection,
    #[serde(default)]
    search_panel: UiStateSection,
    #[serde(default)]
    weather: UiStateSection,
    #[serde(default)]
    island_panel: UiStateSection,
    #[serde(default)]
    panel_geometry: UiStateSection,
    #[serde(default)]
    news: UiStateSection,
}

impl Document {
    fn section(&self, name: UiStateSectionName) -> &UiStateSection {
        match name {
            UiStateSectionName::Preferences => &self.preferences,
            UiStateSectionName::Themes => &self.themes,
            UiStateSectionName::LauncherOrder => &self.launcher_order,
            UiStateSectionName::ControlOrder => &self.control_order,
            UiStateSectionName::SearchUsage => &self.search_usage,
            UiStateSectionName::SearchPanel => &self.search_panel,
            UiStateSectionName::Weather => &self.weather,
            UiStateSectionName::IslandPanel => &self.island_panel,
            UiStateSectionName::PanelGeometry => &self.panel_geometry,
            UiStateSectionName::News => &self.news,
        }
    }

    fn section_mut(&mut self, name: UiStateSectionName) -> &mut UiStateSection {
        match name {
            UiStateSectionName::Preferences => &mut self.preferences,
            UiStateSectionName::Themes => &mut self.themes,
            UiStateSectionName::LauncherOrder => &mut self.launcher_order,
            UiStateSectionName::ControlOrder => &mut self.control_order,
            UiStateSectionName::SearchUsage => &mut self.search_usage,
            UiStateSectionName::SearchPanel => &mut self.search_panel,
            UiStateSectionName::Weather => &mut self.weather,
            UiStateSectionName::IslandPanel => &mut self.island_panel,
            UiStateSectionName::PanelGeometry => &mut self.panel_geometry,
            UiStateSectionName::News => &mut self.news,
        }
    }
}

/// What every renderer sees: the sections plus how trustworthy they are.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct UiStateSnapshot {
    /// Orders snapshots of the `ui-state` feed and save results; bumps on every committed change.
    pub revision: u32,
    /// A newer schema owns the file: reads are empty, writes are refused.
    pub read_only: bool,
    pub error: Option<String>,
    /// Nothing was ever stored: a renderer may seed it with `migrate_ui_state_if_absent`.
    pub initial: bool,
    pub preferences: UiStateSection,
    pub themes: UiStateSection,
    pub launcher_order: UiStateSection,
    pub control_order: UiStateSection,
    pub search_usage: UiStateSection,
    pub search_panel: UiStateSection,
    /// Saved cities and units of the island weather tab; written only through `save_weather_state`.
    pub weather: UiStateSection,
    /// Saved logical size of the island panel from before movable panels; read only by the one-time migration
    /// into `panel_geometry` and never written again.
    pub island_panel: UiStateSection,
    /// Remembered size and place of the movable panels; written only by Rust (`set_panel_geometry` commits).
    pub panel_geometry: UiStateSection,
    /// Learned weights, follows, hidden outlets, read ids and reader options of the island News tab; written only
    /// through `save_news_state`.
    pub news: UiStateSection,
}

#[derive(Debug, Clone, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SaveUiStateRequest {
    pub section: UiStateSectionName,
    /// The section revision the caller's value was derived from.
    pub expected_revision: u32,
    #[specta(type = specta_typescript::Unknown)]
    pub value: Value,
}

/// Result of a migration attempt: the store afterwards and the sections that were not accepted.
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct MigrateUiStateResponse {
    pub snapshot: UiStateSnapshot,
    pub skipped: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct MigrateUiStateRequest {
    #[serde(default)]
    #[specta(type = Option<specta_typescript::Unknown>)]
    pub preferences: Option<Value>,
    #[serde(default)]
    #[specta(type = Option<specta_typescript::Unknown>)]
    pub themes: Option<Value>,
    #[serde(default)]
    #[specta(type = Option<specta_typescript::Unknown>)]
    pub launcher_order: Option<Value>,
    #[serde(default)]
    #[specta(type = Option<specta_typescript::Unknown>)]
    pub control_order: Option<Value>,
    #[serde(default)]
    #[specta(type = Option<specta_typescript::Unknown>)]
    pub search_usage: Option<Value>,
    #[serde(default)]
    #[specta(type = Option<specta_typescript::Unknown>)]
    pub search_panel: Option<Value>,
    #[serde(default)]
    #[specta(type = Option<specta_typescript::Unknown>)]
    pub weather: Option<Value>,
    #[serde(default)]
    #[specta(type = Option<specta_typescript::Unknown>)]
    pub news: Option<Value>,
}

struct Inner {
    loaded: bool,
    document: Document,
    read_only: Option<String>,
}

/// The persistent store. One instance owns one file; the mutex is the write lock.
pub struct UiStateStore {
    path: PathBuf,
    inner: Mutex<Inner>,
    /// Last committed (or loaded) snapshot, behind its own short lock so `cached_snapshot` never waits
    /// for a flush that holds `inner`. Replaced only while `inner` is held, after the write succeeded.
    cache: Mutex<Option<UiStateSnapshot>>,
}

impl UiStateStore {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            inner: Mutex::new(Inner {
                loaded: false,
                document: Document::default(),
                read_only: None,
            }),
            cache: Mutex::new(None),
        }
    }

    fn publish_cache(&self, inner: &Inner) {
        let snapshot = snapshot_of(inner);
        if let Ok(mut cache) = self.cache.lock() {
            *cache = Some(snapshot);
        }
    }

    fn lock(&self) -> Result<std::sync::MutexGuard<'_, Inner>, IpcError> {
        // `loaded` is only set after the document is fully read, so a recovered guard reloads or is consistent.
        let mut inner = self.inner.lock_or_recover();
        if !inner.loaded {
            let (document, read_only) = read_document(&self.path)?;
            inner.document = document;
            inner.read_only = read_only;
            inner.loaded = true;
            self.publish_cache(&inner);
        }
        Ok(inner)
    }

    pub fn snapshot(&self) -> Result<UiStateSnapshot, IpcError> {
        Ok(snapshot_of(&*self.lock()?))
    }

    /// The revision alone: no value is cloned, so it is cheap on every search.
    pub fn section_revision(&self, name: UiStateSectionName) -> Result<u32, IpcError> {
        Ok(self.lock()?.document.section(name).revision)
    }

    /// One section only: cheaper than the whole snapshot.
    pub fn section(&self, name: UiStateSectionName) -> Result<UiStateSection, IpcError> {
        Ok(self.lock()?.document.section(name).clone())
    }

    /// The snapshot only if the file was already loaded (by any earlier load or save): never reads
    /// the disk, so it is safe on the UI thread.
    pub fn cached_snapshot(&self) -> Option<UiStateSnapshot> {
        self.cache.lock().ok()?.clone()
    }

    /// Compare-and-swap one section. A stale `expected_revision` changes nothing.
    pub fn save(&self, request: SaveUiStateRequest) -> Result<UiStateSnapshot, IpcError> {
        let mut inner = self.lock()?;
        refuse_when_read_only(&inner)?;
        validate_section(request.section, &request.value)?;
        let current = inner.document.section(request.section).revision;
        if current != request.expected_revision {
            return Err(IpcError::stale(format!(
                "Saved {} changed in another window; reload and retry",
                request.section.label()
            )));
        }
        // Saving what is already stored changes nothing: no revision bump, no write, no notification. A writer
        // that reacts to the change frame of its own value therefore ends after one round.
        if inner.document.section(request.section).value.as_ref() == Some(&request.value) {
            return Ok(snapshot_of(&inner));
        }
        let mut next = inner.document.clone();
        commit_section(&mut next, request.section, request.value)?;
        self.persist(&mut inner, next)?;
        Ok(snapshot_of(&inner))
    }

    /// Seed absent sections from a renderer's local copy, one section at a time.
    /// Sections that already have a revision are left alone (first writer wins, a
    /// repeat is a no-op); an invalid section is skipped and reported, never
    /// blocking the valid ones. Returns the snapshot, whether anything was written
    /// and the names of the skipped sections.
    pub fn migrate_if_absent(
        &self,
        request: MigrateUiStateRequest,
    ) -> Result<(UiStateSnapshot, bool, Vec<String>), IpcError> {
        let mut inner = self.lock()?;
        refuse_when_read_only(&inner)?;
        let mut next = inner.document.clone();
        let mut changed = false;
        let mut skipped = Vec::new();
        for (name, value) in [
            (UiStateSectionName::Preferences, request.preferences),
            (UiStateSectionName::Themes, request.themes),
            (UiStateSectionName::LauncherOrder, request.launcher_order),
            (UiStateSectionName::ControlOrder, request.control_order),
            (UiStateSectionName::SearchUsage, request.search_usage),
            (UiStateSectionName::SearchPanel, request.search_panel),
            (UiStateSectionName::Weather, request.weather),
            (UiStateSectionName::News, request.news),
        ] {
            let Some(value) = value else { continue };
            if next.section(name).revision != 0 {
                continue;
            }
            if validate_section(name, &value).is_err() {
                skipped.push(name.label().to_string());
                continue;
            }
            commit_section(&mut next, name, value)?;
            changed = true;
        }
        if changed {
            self.persist(&mut inner, next)?;
        }
        Ok((snapshot_of(&inner), changed, skipped))
    }

    fn persist(&self, inner: &mut Inner, mut next: Document) -> Result<(), IpcError> {
        next.version = UI_STATE_VERSION;
        next.revision = next
            .revision
            .checked_add(1)
            .ok_or_else(|| IpcError::internal("UI state revision overflow"))?;
        let bytes = serde_json::to_vec_pretty(&next).map_err(|error| {
            IpcError::internal(format!("failed to serialize UI state: {error}"))
        })?;
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent).map_err(|error| {
                IpcError::io(format!("failed to create UI state directory: {error}"))
            })?;
        }
        crate::atomic_file::write_atomic(&self.path, &bytes)
            .map_err(|error| IpcError::io(format!("failed to write UI state: {error}")))?;
        inner.document = next;
        self.publish_cache(inner);
        Ok(())
    }
}

fn refuse_when_read_only(inner: &Inner) -> Result<(), IpcError> {
    match &inner.read_only {
        Some(reason) => Err(IpcError::new(IpcErrorCode::Unavailable, reason.clone())),
        None => Ok(()),
    }
}

fn snapshot_of(inner: &Inner) -> UiStateSnapshot {
    let document = &inner.document;
    UiStateSnapshot {
        revision: document.revision,
        read_only: inner.read_only.is_some(),
        error: inner.read_only.clone(),
        initial: document.revision == 0 && inner.read_only.is_none(),
        preferences: document.preferences.clone(),
        themes: document.themes.clone(),
        launcher_order: document.launcher_order.clone(),
        control_order: document.control_order.clone(),
        search_usage: document.search_usage.clone(),
        search_panel: document.search_panel.clone(),
        weather: document.weather.clone(),
        island_panel: document.island_panel.clone(),
        panel_geometry: document.panel_geometry.clone(),
        news: document.news.clone(),
    }
}

fn commit_section(
    document: &mut Document,
    name: UiStateSectionName,
    value: Value,
) -> Result<(), IpcError> {
    let section = document.section_mut(name);
    section.revision = section
        .revision
        .checked_add(1)
        .ok_or_else(|| IpcError::internal("UI state section revision overflow"))?;
    section.value = Some(value);
    Ok(())
}

fn serialized_len(value: &Value) -> usize {
    serde_json::to_vec(value)
        .map(|bytes| bytes.len())
        .unwrap_or(usize::MAX)
}

fn validate_string_list(
    value: &Value,
    label: &str,
    max_entries: usize,
    max_chars: usize,
) -> Result<(), IpcError> {
    let Some(items) = value.as_array() else {
        return Err(IpcError::invalid(format!("{label} must be a list")));
    };
    if items.len() > max_entries {
        return Err(IpcError::invalid(format!(
            "{label} holds at most {max_entries} entries"
        )));
    }
    for item in items {
        match item.as_str() {
            Some(text) if !text.is_empty() && text.chars().count() <= max_chars => {}
            _ => {
                return Err(IpcError::invalid(format!(
                    "{label} entries must be non-empty strings of at most {max_chars} characters"
                )))
            }
        }
    }
    Ok(())
}

fn validate_themes(value: &Value) -> Result<(), IpcError> {
    let Some(object) = value.as_object() else {
        return Err(IpcError::invalid("Saved themes must be an object"));
    };
    if object.get("version").and_then(Value::as_u64) != Some(1) {
        return Err(IpcError::invalid("Unsupported theme schema"));
    }
    if serialized_len(value) > MAX_THEMES_BYTES {
        return Err(IpcError::invalid("Saved themes exceed 1MiB"));
    }
    match object.get("selectedId").and_then(Value::as_str) {
        Some(id) if !id.is_empty() && id.chars().count() <= MAX_THEME_ID_CHARS => {}
        _ => return Err(IpcError::invalid("Saved themes need a selected theme id")),
    }
    let Some(themes) = object.get("customThemes").and_then(Value::as_array) else {
        return Err(IpcError::invalid("Saved themes need a customThemes list"));
    };
    if themes.len() > MAX_CUSTOM_THEMES {
        return Err(IpcError::invalid("At most 100 custom themes are supported"));
    }
    let mut seen = std::collections::HashSet::new();
    for theme in themes {
        let id = theme.get("id").and_then(Value::as_str).unwrap_or_default();
        if id.is_empty() || id.chars().count() > MAX_THEME_ID_CHARS {
            return Err(IpcError::invalid("Custom themes need an id"));
        }
        if !seen.insert(id) {
            return Err(IpcError::invalid("Duplicate custom theme IDs"));
        }
    }
    Ok(())
}

fn validate_search_usage(value: &Value) -> Result<(), IpcError> {
    let Some(object) = value.as_object() else {
        return Err(IpcError::invalid("Search usage must be an object"));
    };
    if object.len() != 2 || object.get("version").and_then(Value::as_u64) != Some(1) {
        return Err(IpcError::invalid("Unsupported search usage schema"));
    }
    let Some(counts) = object.get("counts").and_then(Value::as_object) else {
        return Err(IpcError::invalid("Search usage needs a counts object"));
    };
    if counts.len() > MAX_SEARCH_USAGE_ENTRIES {
        return Err(IpcError::invalid(format!(
            "Search usage holds at most {MAX_SEARCH_USAGE_ENTRIES} entries"
        )));
    }
    for (key, count) in counts {
        let key_chars = key.chars().count();
        if key_chars == 0 || key_chars > MAX_SEARCH_USAGE_KEY_CHARS {
            return Err(IpcError::invalid(
                "Search usage keys must be 1 to 256 characters",
            ));
        }
        // `{"n": count, "d": last-used day}`, or a bare legacy count.
        let count_value = match count.as_object() {
            Some(entry) => {
                let day_ok = entry
                    .get("d")
                    .and_then(Value::as_u64)
                    .is_some_and(|day| day <= u64::from(u32::MAX));
                if entry.len() != 2 || !day_ok {
                    return Err(IpcError::invalid(
                        "Search usage entries need a count and a last-used day",
                    ));
                }
                entry.get("n").and_then(Value::as_u64)
            }
            None => count.as_u64(),
        };
        match count_value {
            Some(count) if (1..=MAX_SEARCH_USAGE_COUNT).contains(&count) => {}
            _ => {
                return Err(IpcError::invalid(
                    "Search usage counts must be whole numbers from 1 to 1000000",
                ))
            }
        }
    }
    if serialized_len(value) > MAX_SEARCH_USAGE_BYTES {
        return Err(IpcError::invalid("Search usage exceeds 256KiB"));
    }
    Ok(())
}

fn validate_search_panel(value: &Value) -> Result<(), IpcError> {
    let Some(object) = value.as_object() else {
        return Err(IpcError::invalid("Search panel size must be an object"));
    };
    if object.len() != 3 || object.get("version").and_then(Value::as_u64) != Some(1) {
        return Err(IpcError::invalid("Unsupported search panel schema"));
    }
    let within = |key: &str, min: u64, max: u64| {
        object
            .get(key)
            .and_then(Value::as_u64)
            .is_some_and(|size| (min..=max).contains(&size))
    };
    if !within("width", SEARCH_PANEL_MIN_WIDTH, SEARCH_PANEL_MAX_WIDTH)
        || !within("height", SEARCH_PANEL_MIN_HEIGHT, SEARCH_PANEL_MAX_HEIGHT)
    {
        return Err(IpcError::invalid(
            "Search panel size is outside the supported range",
        ));
    }
    Ok(())
}

fn validate_island_panel(value: &Value) -> Result<(), IpcError> {
    let Some(object) = value.as_object() else {
        return Err(IpcError::invalid("Island panel size must be an object"));
    };
    if object.len() != 3 || object.get("version").and_then(Value::as_u64) != Some(1) {
        return Err(IpcError::invalid("Unsupported island panel schema"));
    }
    let within = |key: &str, min: u64, max: u64| {
        object
            .get(key)
            .and_then(Value::as_u64)
            .is_some_and(|size| (min..=max).contains(&size))
    };
    if !within("width", ISLAND_PANEL_MIN_WIDTH, ISLAND_PANEL_MAX_WIDTH)
        || !within("height", ISLAND_PANEL_MIN_HEIGHT, ISLAND_PANEL_MAX_HEIGHT)
    {
        return Err(IpcError::invalid(
            "Island panel size is outside the supported range",
        ));
    }
    Ok(())
}

/// The saved centered-search size (logical px) of earlier versions, or `None` when absent or not a valid shape.
/// Read only by the `panel_geometry` migration.
pub(crate) fn saved_search_panel_size(snapshot: &UiStateSnapshot) -> Option<(u32, u32)> {
    let value = snapshot.search_panel.value.as_ref()?;
    validate_search_panel(value).ok()?;
    let width = u32::try_from(value.get("width")?.as_u64()?).ok()?;
    let height = u32::try_from(value.get("height")?.as_u64()?).ok()?;
    Some((width, height))
}

/// The saved island panel size (logical px) of earlier versions, or `None` when absent or not a valid shape (never
/// clamped). Read only by the `panel_geometry` migration.
pub(crate) fn saved_island_panel_size(snapshot: &UiStateSnapshot) -> Option<(u32, u32)> {
    let value = snapshot.island_panel.value.as_ref()?;
    validate_island_panel(value).ok()?;
    let width = u32::try_from(value.get("width")?.as_u64()?).ok()?;
    let height = u32::try_from(value.get("height")?.as_u64()?).ok()?;
    Some((width, height))
}

/// Text of a saved city: at most 100 characters, no control characters.
fn weather_text(value: &Value) -> Option<&str> {
    value.as_str().filter(|text| {
        text.chars().count() <= MAX_WEATHER_TEXT_CHARS && !text.chars().any(char::is_control)
    })
}

fn validate_weather_city(city: &Value) -> Result<&str, IpcError> {
    let bad = || IpcError::invalid("Saved weather cities must have the documented shape");
    let object = city.as_object().filter(|o| o.len() == 8).ok_or_else(bad)?;
    let id = object
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| {
            id.strip_prefix("om:").is_some_and(|digits| {
                !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
            }) && id.len() <= MAX_WEATHER_TEXT_CHARS
        })
        .ok_or_else(bad)?;
    let name_ok = object
        .get("name")
        .and_then(weather_text)
        .is_some_and(|name| !name.trim().is_empty());
    let admin1_ok = object
        .get("admin1")
        .is_some_and(|admin1| admin1.is_null() || weather_text(admin1).is_some());
    let text_ok = ["country", "countryCode", "timezone"]
        .iter()
        .all(|key| object.get(*key).and_then(weather_text).is_some());
    let in_range = |key: &str, limit: f64| {
        object
            .get(key)
            .filter(|v| v.is_number())
            .and_then(Value::as_f64)
            .is_some_and(|n| n.is_finite() && (-limit..=limit).contains(&n))
    };
    if name_ok && admin1_ok && text_ok && in_range("latitude", 90.0) && in_range("longitude", 180.0)
    {
        Ok(id)
    } else {
        Err(bad())
    }
}

fn validate_weather(value: &Value) -> Result<(), IpcError> {
    let bad = |message: &str| IpcError::invalid(message.to_string());
    if serialized_len(value) > MAX_WEATHER_BYTES {
        return Err(bad("Weather settings exceed 16KiB"));
    }
    // Six required keys, plus the optional `radarSplit` (the graph's share of the radar/graph room).
    let object = value
        .as_object()
        .filter(|o| {
            o.len() == 6 + usize::from(o.contains_key("radarSplit"))
                && o.get("version").and_then(Value::as_u64) == Some(1)
        })
        .ok_or_else(|| bad("Unsupported weather settings schema"))?;
    match object.get("radarSplit") {
        None | Some(Value::Null) => {}
        Some(share) => {
            let in_range = share
                .as_f64()
                .is_some_and(|n| n.is_finite() && n > 0.0 && n < 1.0);
            if !in_range {
                return Err(bad("Weather radar split must be null or between 0 and 1"));
            }
        }
    }
    let cities = object
        .get("cities")
        .and_then(Value::as_array)
        .ok_or_else(|| bad("Weather cities must be a list"))?;
    if cities.len() > MAX_WEATHER_CITIES {
        return Err(IpcError::invalid(format!(
            "Weather holds at most {MAX_WEATHER_CITIES} cities"
        )));
    }
    let mut ids = std::collections::HashSet::new();
    for city in cities {
        if !ids.insert(validate_weather_city(city)?) {
            return Err(bad("Duplicate weather city"));
        }
    }
    for key in ["defaultCityId", "activeCityId"] {
        match object.get(key) {
            Some(Value::Null) => {}
            Some(Value::String(id)) if ids.contains(id.as_str()) => {}
            _ => return Err(bad("Weather city selection must be null or a saved city")),
        }
    }
    let units_ok = matches!(
        object.get("units").and_then(Value::as_str),
        Some("auto" | "metric" | "imperial")
    );
    let tab_ok = matches!(
        object.get("lastTab").and_then(Value::as_str),
        Some("media" | "weather" | "news")
    );
    if units_ok && tab_ok {
        Ok(())
    } else {
        Err(bad("Weather units or tab are not supported"))
    }
}

fn news_now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX))
}

/// A saved epoch-ms time: an integer, not negative and at most a day ahead of the clock.
fn news_time(value: Option<&Value>) -> bool {
    value
        .and_then(Value::as_i64)
        .is_some_and(|at| at >= 0 && at <= news_now_ms().saturating_add(NEWS_MAX_FUTURE_MS))
}

/// The ids of the `customOutlets` list (absent is empty): at most 5 entries of exactly `{id, name, feedUrl}`, the URL a
/// normalised https feed URL of at most 512 characters, the id `u` + 8 hex of `sha256(feedUrl)`, a name of 1 to 40
/// characters without control characters, no duplicate id or URL. Rejects, never repairs.
fn news_custom_outlets(value: Option<&Value>) -> Result<Vec<String>, IpcError> {
    use crate::news::custom::{entry_valid, MAX_CUSTOM_OUTLETS};
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    let list = value
        .as_array()
        .ok_or_else(|| IpcError::invalid("News custom outlets must be a list"))?;
    if list.len() > MAX_CUSTOM_OUTLETS {
        return Err(IpcError::invalid("News holds at most 5 custom outlets"));
    }
    let mut ids: Vec<String> = Vec::with_capacity(list.len());
    let mut urls = std::collections::HashSet::new();
    for entry in list {
        let object = entry
            .as_object()
            .filter(|o| news_exact_keys(o, &["id", "name", "feedUrl"]))
            .ok_or_else(|| IpcError::invalid("News custom outlets need id, name and feedUrl"))?;
        let text = |key: &str| object.get(key).and_then(Value::as_str).map(str::to_owned);
        let (Some(id), Some(name), Some(feed_url)) = (text("id"), text("name"), text("feedUrl"))
        else {
            return Err(IpcError::invalid("News custom outlets need text fields"));
        };
        let parsed = crate::news::NewsCustomOutlet { id, name, feed_url };
        if !entry_valid(&parsed) {
            return Err(IpcError::invalid(
                "News custom outlets need an https feed address, its matching id and a name of up to 40 characters",
            ));
        }
        if ids.contains(&parsed.id) || !urls.insert(parsed.feed_url.clone()) {
            return Err(IpcError::invalid("News holds a duplicate custom outlet"));
        }
        ids.push(parsed.id);
    }
    Ok(ids)
}

/// Exactly the `keys`, no more and no fewer.
fn news_exact_keys(object: &serde_json::Map<String, Value>, keys: &[&str]) -> bool {
    object.len() == keys.len() && keys.iter().all(|key| object.contains_key(*key))
}

/// A list of unique ids, each accepted by `known`, at most `cap` long.
fn news_id_list<'a>(
    value: Option<&'a Value>,
    label: &str,
    cap: usize,
    known: impl Fn(&str) -> bool,
) -> Result<Vec<&'a str>, IpcError> {
    let list = value
        .and_then(Value::as_array)
        .ok_or_else(|| IpcError::invalid(format!("News {label} must be a list")))?;
    if list.len() > cap {
        return Err(IpcError::invalid(format!(
            "News {label} holds at most {cap} entries"
        )));
    }
    let mut seen = std::collections::HashSet::new();
    let mut ids = Vec::with_capacity(list.len());
    for entry in list {
        let id = entry
            .as_str()
            .filter(|id| known(id))
            .ok_or_else(|| IpcError::invalid(format!("News {label} holds an unknown id")))?;
        if !seen.insert(id) {
            return Err(IpcError::invalid(format!("News {label} holds a duplicate")));
        }
        ids.push(id);
    }
    Ok(ids)
}

/// A map of `{ w, at }` weights keyed by known ids: `w` finite in -1..=1, `at` a valid time.
fn news_weights(
    value: Option<&Value>,
    label: &str,
    cap: usize,
    known: impl Fn(&str) -> bool,
) -> Result<(), IpcError> {
    let map = value
        .and_then(Value::as_object)
        .ok_or_else(|| IpcError::invalid(format!("News {label} must be an object")))?;
    if map.len() > cap {
        return Err(IpcError::invalid(format!(
            "News {label} holds at most {cap} entries"
        )));
    }
    for (id, weight) in map {
        if !known(id) {
            return Err(IpcError::invalid(format!("News {label} holds an unknown id")));
        }
        let object = weight
            .as_object()
            .filter(|o| news_exact_keys(o, &["w", "at"]))
            .ok_or_else(|| IpcError::invalid(format!("News {label} weights need w and at")))?;
        let w_ok = object
            .get("w")
            .filter(|w| w.is_number())
            .and_then(Value::as_f64)
            .is_some_and(|w| w.is_finite() && (-1.0..=1.0).contains(&w));
        if !w_ok {
            return Err(IpcError::invalid(format!(
                "News {label} weights must be between -1 and 1"
            )));
        }
        if !news_time(object.get("at")) {
            return Err(IpcError::invalid(format!(
                "News {label} times must not be negative or in the future"
            )));
        }
    }
    Ok(())
}

/// The `news` section: exact shape, ids from the fixed topic and outlet lists, caps, 16 KiB. Rejects; never clamps.
fn validate_news(value: &Value) -> Result<(), IpcError> {
    use crate::news::outlets::{is_builtin_outlet_id, NewsTopic};
    let bad = |message: &str| IpcError::invalid(message.to_string());
    if serialized_len(value) > MAX_NEWS_BYTES {
        return Err(bad("News settings exceed 16KiB"));
    }
    let object = value
        .as_object()
        .filter(|o| {
            // `customOutlets` is optional: sections written before user-added outlets lack it.
            let mut keys = vec![
                "version",
                "learning",
                "topics",
                "outlets",
                "followed",
                "muted",
                "hiddenOutlets",
                "dismissed",
                "read",
                "reader",
            ];
            if o.contains_key("customOutlets") {
                keys.push("customOutlets");
            }
            news_exact_keys(o, &keys) && o.get("version").and_then(Value::as_u64) == Some(1)
        })
        .ok_or_else(|| bad("Unsupported news settings schema"))?;
    if !object.get("learning").is_some_and(Value::is_boolean) {
        return Err(bad("News learning must be true or false"));
    }
    let topic = |id: &str| NewsTopic::from_id(id).is_some();
    let custom_ids = news_custom_outlets(object.get("customOutlets"))?;
    // Fixed ids, or the id of a custom outlet saved in this same value.
    let is_outlet_id = |id: &str| is_builtin_outlet_id(id) || custom_ids.iter().any(|known| known == id);
    news_weights(object.get("topics"), "topic weights", MAX_NEWS_TOPICS, topic)?;
    news_weights(object.get("outlets"), "outlet weights", MAX_NEWS_OUTLETS, is_outlet_id)?;
    let followed = news_id_list(object.get("followed"), "followed topics", MAX_NEWS_TOPICS, topic)?;
    let muted = news_id_list(object.get("muted"), "muted topics", MAX_NEWS_TOPICS, topic)?;
    if muted.iter().any(|id| followed.contains(id)) {
        return Err(bad("A news topic cannot be both followed and muted"));
    }
    news_id_list(
        object.get("hiddenOutlets"),
        "hidden outlets",
        MAX_NEWS_OUTLETS,
        is_outlet_id,
    )?;
    let dismissed = object
        .get("dismissed")
        .and_then(Value::as_array)
        .ok_or_else(|| bad("News dismissed suggestions must be a list"))?;
    if dismissed.len() > MAX_NEWS_DISMISSED {
        return Err(bad("News holds at most 16 dismissed suggestions"));
    }
    let mut seen = std::collections::HashSet::new();
    for entry in dismissed {
        let entry = entry
            .as_object()
            .filter(|o| news_exact_keys(o, &["topic", "at"]))
            .ok_or_else(|| bad("News dismissed suggestions need topic and at"))?;
        let id = entry
            .get("topic")
            .and_then(Value::as_str)
            .filter(|id| topic(id))
            .ok_or_else(|| bad("News dismissed suggestions name an unknown topic"))?;
        if !seen.insert(id) {
            return Err(bad("News holds a duplicate dismissed suggestion"));
        }
        if !news_time(entry.get("at")) {
            return Err(bad("News dismissed times must not be negative or in the future"));
        }
    }
    let read = object
        .get("read")
        .and_then(Value::as_array)
        .ok_or_else(|| bad("News read history must be a list"))?;
    if read.len() > MAX_NEWS_READ {
        return Err(bad("News holds at most 200 read stories"));
    }
    let mut seen = std::collections::HashSet::new();
    for entry in read {
        let entry = entry
            .as_object()
            .filter(|o| news_exact_keys(o, &["id", "at"]))
            .ok_or_else(|| bad("News read entries need id and at"))?;
        let id = entry
            .get("id")
            .and_then(Value::as_str)
            .filter(|id| {
                id.len() == 16 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
            })
            .ok_or_else(|| bad("News read ids are 16 lowercase hex characters"))?;
        if !seen.insert(id) {
            return Err(bad("News holds a duplicate read story"));
        }
        if !news_time(entry.get("at")) {
            return Err(bad("News read times must not be negative or in the future"));
        }
    }
    let reader = object
        .get("reader")
        .and_then(Value::as_object)
        .filter(|o| news_exact_keys(o, &["size", "width"]))
        .ok_or_else(|| bad("News reader options need size and width"))?;
    let size_ok = matches!(
        reader.get("size").and_then(Value::as_str),
        Some("s" | "m" | "l" | "xl")
    );
    let width_ok = matches!(
        reader.get("width").and_then(Value::as_str),
        Some("narrow" | "normal" | "wide")
    );
    if size_ok && width_ok {
        Ok(())
    } else {
        Err(bad("News reader size or width is not supported"))
    }
}

/// Read-modify-write of one section with compare-and-swap. `next` sees the freshly read section and
/// returns the replacement, or `None` when nothing needs writing. A lost race is retried against
/// the newer revision.
pub(crate) fn update_section_with_retry(
    app_handle: &tauri::AppHandle,
    name: UiStateSectionName,
    mut next: impl FnMut(&UiStateSection) -> Option<Value>,
) -> Result<(), IpcError> {
    let store = store_for_app(app_handle)?;
    for _ in 0..3 {
        let current = store.section(name)?;
        let Some(value) = next(&current) else {
            return Ok(());
        };
        let request = SaveUiStateRequest {
            section: name,
            expected_revision: current.revision,
            value,
        };
        match store.save(request) {
            Ok(_) => {
                if store.section_revision(name)? != current.revision {
                    notify_changed(app_handle);
                }
                return Ok(());
            }
            Err(error) if error.code == IpcErrorCode::Stale => continue,
            Err(error) => return Err(error),
        }
    }
    Err(IpcError::stale(format!(
        "Saved {} changed repeatedly; try again",
        name.label()
    )))
}

fn validate_section(name: UiStateSectionName, value: &Value) -> Result<(), IpcError> {
    match name {
        UiStateSectionName::SearchUsage => validate_search_usage(value),
        UiStateSectionName::SearchPanel => validate_search_panel(value),
        UiStateSectionName::Weather => validate_weather(value),
        UiStateSectionName::News => validate_news(value),
        UiStateSectionName::IslandPanel => validate_island_panel(value),
        UiStateSectionName::PanelGeometry => crate::panel_geometry::store::validate(value),
        UiStateSectionName::Preferences => {
            if !value.is_object() {
                return Err(IpcError::invalid("UI preferences must be an object"));
            }
            if serialized_len(value) > MAX_PREFERENCES_BYTES {
                return Err(IpcError::invalid("UI preferences exceed 64KiB"));
            }
            Ok(())
        }
        UiStateSectionName::Themes => validate_themes(value),
        UiStateSectionName::LauncherOrder => validate_string_list(
            value,
            "Launcher order",
            MAX_LAUNCHER_ORDER_ENTRIES,
            MAX_LAUNCHER_KEY_CHARS,
        ),
        UiStateSectionName::ControlOrder => validate_string_list(
            value,
            "Control order",
            MAX_CONTROL_ORDER_ENTRIES,
            MAX_CONTROL_KEY_CHARS,
        ),
    }
}

/// Reads the file. `Ok((document, Some(reason)))` means read-only (newer schema).
fn read_document(path: &Path) -> Result<(Document, Option<String>), IpcError> {
    let raw = match fs::read(path) {
        Ok(raw) => raw,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok((Document::default(), None))
        }
        Err(error) => {
            return Err(IpcError::io(format!("failed to read UI state: {error}")));
        }
    };
    let parsed = serde_json::from_slice::<Value>(&raw);
    if let Ok(value) = &parsed {
        let version = value.get("version").and_then(Value::as_u64).unwrap_or(0);
        if version > u64::from(UI_STATE_VERSION) {
            return Ok((
                Document::default(),
                Some(
                    "UI state was saved by a newer version; existing data is protected".to_string(),
                ),
            ));
        }
    }
    let document = parsed
        .ok()
        .and_then(|value| serde_json::from_value::<Document>(value).ok())
        .filter(|document| document.version == UI_STATE_VERSION);
    match document {
        Some(document) => Ok((document, None)),
        None => {
            backup_corrupt(path).map_err(|error| {
                IpcError::io(format!("failed to back up corrupt UI state: {error}"))
            })?;
            Ok((Document::default(), None))
        }
    }
}

fn backup_corrupt(path: &Path) -> io::Result<PathBuf> {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or_default();
    let backup = path.with_extension(format!("corrupt-{secs}.bak"));
    fs::rename(path, &backup)?;
    Ok(backup)
}

/// The process-wide store for the app's local data directory.
pub fn store_for_app(app_handle: &tauri::AppHandle) -> Result<&'static UiStateStore, IpcError> {
    use tauri::Manager;
    static STORE: OnceLock<UiStateStore> = OnceLock::new();
    if let Some(store) = STORE.get() {
        return Ok(store);
    }
    let dir = app_handle
        .path()
        .app_local_data_dir()
        .map_err(|error| IpcError::io(format!("failed to resolve UI state directory: {error}")))?;
    Ok(STORE.get_or_init(|| UiStateStore::new(dir.join(UI_STATE_FILE))))
}

/// Built-in themes whose surfaces are light (everything else is dark).
const LIGHT_BUILTIN_THEMES: &[&str] = &[
    "base-light",
    "atom-one-light",
    "solarized-light",
    "github-light",
    "gruvbox-light",
];
const DARK_SURFACE: [u8; 3] = [0x0d, 0x11, 0x1b];
const LIGHT_SURFACE: [u8; 3] = [0xf4, 0xf6, 0xfb];

/// The mode of the saved selected theme: a custom theme inherits its built-in base.
pub(crate) fn selected_theme_is_light(themes: &Value) -> bool {
    let Some(selected) = themes.get("selectedId").and_then(Value::as_str) else {
        return false;
    };
    let base = themes
        .get("customThemes")
        .and_then(Value::as_array)
        .and_then(|custom| {
            custom
                .iter()
                .find(|theme| theme.get("id").and_then(Value::as_str) == Some(selected))
        })
        .and_then(|theme| theme.get("baseBuiltinId").and_then(Value::as_str))
        .unwrap_or(selected);
    LIGHT_BUILTIN_THEMES.contains(&base)
}

/// The surface color of a theme mode: what a window falls back to when no theme is saved.
pub(crate) fn mode_surface_color(light: bool) -> [u8; 3] {
    if light {
        LIGHT_SURFACE
    } else {
        DARK_SURFACE
    }
}

/// Initial background of a window that is about to be created: the surface color of the saved
/// theme's mode, so a first frame before the page paints is never WebView2's default white.
/// `None` when the state is not loaded yet or nothing is saved (the renderer's first-paint cache
/// then still applies, only the unpainted frame is white as before). Never reads the disk.
pub fn initial_surface_color(app_handle: &tauri::AppHandle) -> Option<[u8; 3]> {
    let snapshot = store_for_app(app_handle).ok()?.cached_snapshot()?;
    let themes = snapshot.themes.value?;
    Some(if selected_theme_is_light(&themes) {
        LIGHT_SURFACE
    } else {
        DARK_SURFACE
    })
}

/// Every shell surface renders themes and preferences, so every subscriber of the `ui-state` feed hears a
/// commit. The commit is already durable; the feed reads the store at send time (latest wins), so a
/// subscriber that is slow or absent reconciles on its next snapshot.
pub(crate) fn notify_changed(app_handle: &tauri::AppHandle) {
    crate::state_feed::notify(app_handle, crate::state_feed::StateTopic::UiState);
    // The panel backdrop follows the saved preference and the theme mode: re-evaluated off this thread.
    crate::backdrop::preferences_changed();
    // The island pill page and units mirror the weather section: its refresher re-checks it.
    crate::island_glance::ui_state_changed(app_handle);
}

/// Sections only Rust writes (`update_section_with_retry`, the panel geometry commit and migration): a renderer
/// holding the generic save grant is refused for them. `migrate_if_absent` cannot name them (no request field).
pub(crate) fn refuse_rust_owned_section(section: UiStateSectionName) -> Result<(), IpcError> {
    match section {
        UiStateSectionName::PanelGeometry => Err(IpcError::unauthorized(
            "Panel geometry is written by the shell only",
        )),
        // The news section holds user-added feed URLs: only `save_news_state` (which keeps the saved list) and
        // `news_add_outlet` / `news_remove_outlet` (which probe first) may write it.
        UiStateSectionName::News => Err(IpcError::unauthorized(
            "News settings are written by the news commands only",
        )),
        _ => Ok(()),
    }
}

#[tauri::command]
#[specta::specta]
pub async fn save_ui_state(
    window: tauri::WebviewWindow,
    app_handle: tauri::AppHandle,
    request: SaveUiStateRequest,
) -> Result<UiStateSnapshot, IpcError> {
    crate::ipc::policy::authorize(&window, "save_ui_state")?;
    refuse_rust_owned_section(request.section)?;
    let admission = crate::graceful_exit::admit_mutation(&app_handle)?;
    let notifier = app_handle.clone();
    let (snapshot, changed) = crate::ipc::blocking::run_blocking_ipc("save_ui_state", move || {
        let _admission = admission;
        let store = store_for_app(&app_handle)?;
        let section = request.section;
        let before = store.section_revision(section)?;
        let snapshot = store.save(request)?;
        Ok((snapshot, store.section_revision(section)? != before))
    })
    .await?;
    if changed {
        notify_changed(&notifier);
    }
    Ok(snapshot)
}

#[tauri::command]
#[specta::specta]
pub async fn migrate_ui_state_if_absent(
    window: tauri::WebviewWindow,
    app_handle: tauri::AppHandle,
    mut request: MigrateUiStateRequest,
) -> Result<MigrateUiStateResponse, IpcError> {
    crate::ipc::policy::authorize(&window, "migrate_ui_state_if_absent")?;
    // The news section is Rust-owned (it can carry custom outlet URLs that only `news_add_outlet` may add): a renderer
    // cannot seed it, whatever the request says.
    request.news = None;
    let admission = crate::graceful_exit::admit_mutation(&app_handle)?;
    let notifier = app_handle.clone();
    let (snapshot, changed, skipped) =
        crate::ipc::blocking::run_blocking_ipc("migrate_ui_state_if_absent", move || {
            let _admission = admission;
            store_for_app(&app_handle)?.migrate_if_absent(request)
        })
        .await?;
    if changed {
        notify_changed(&notifier);
    }
    Ok(MigrateUiStateResponse { snapshot, skipped })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::Arc;

    /// `LIGHT_BUILTIN_THEMES` is the set of generated built-in palettes whose `--js-color-bg` is
    /// light, so a new or changed built-in theme cannot silently get the wrong initial background.
    #[test]
    fn light_builtin_theme_list_matches_the_generated_palettes() {
        let generated = include_str!("../../src/lib/builtinThemePalettes.generated.ts");
        let mut light = Vec::new();
        let mut current: Option<&str> = None;
        let mut seen = 0;
        for line in generated.lines() {
            let line = line.trim_end();
            if let Some(id) = line
                .strip_prefix("  \"")
                .and_then(|rest| rest.strip_suffix("\": {"))
            {
                current = Some(id);
            } else if let (Some(id), Some(value)) =
                (current, line.trim().strip_prefix("\"--js-color-bg\": \"#"))
            {
                let hex = value.trim_end_matches("\",");
                assert_eq!(hex.len(), 6, "{id} background is a #rrggbb color");
                let channel = |at: usize| u32::from_str_radix(&hex[at..at + 2], 16).expect("hex");
                let luminance = (channel(0) * 299 + channel(2) * 587 + channel(4) * 114) / 1000;
                seen += 1;
                if luminance > 127 {
                    light.push(id);
                }
                current = None;
            }
        }
        assert!(seen >= 20, "parsed every built-in palette ({seen})");
        light.sort_unstable();
        let mut listed = LIGHT_BUILTIN_THEMES.to_vec();
        listed.sort_unstable();
        assert_eq!(listed, light);
    }

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let dir = std::env::temp_dir().join(format!(
                "jasonshell-ui-state-{name}-{}-{nanos}",
                std::process::id()
            ));
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn file(&self) -> PathBuf {
            self.0.join(UI_STATE_FILE)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn themes(selected: &str, custom: &[&str]) -> Value {
        json!({
            "version": 1,
            "revision": "ignored",
            "selectedId": selected,
            "customThemes": custom.iter().map(|id| json!({ "id": id })).collect::<Vec<_>>()
        })
    }

    fn save(name: UiStateSectionName, expected: u32, value: Value) -> SaveUiStateRequest {
        SaveUiStateRequest {
            section: name,
            expected_revision: expected,
            value,
        }
    }

    #[test]
    fn empty_store_is_initial_and_writable() {
        let dir = TempDir::new("initial");
        let store = UiStateStore::new(dir.file());
        let snapshot = store.snapshot().unwrap();
        assert!(snapshot.initial && !snapshot.read_only);
        assert_eq!(snapshot.revision, 0);
        assert_eq!(snapshot.themes.value, None);
        assert!(!dir.file().exists(), "reading never creates the file");
    }

    #[test]
    fn save_bumps_section_and_document_revisions_and_survives_restart() {
        let dir = TempDir::new("save");
        let store = UiStateStore::new(dir.file());
        let first = store
            .save(save(UiStateSectionName::Themes, 0, themes("nord", &[])))
            .unwrap();
        assert_eq!((first.revision, first.themes.revision), (1, 1));
        let second = store
            .save(save(
                UiStateSectionName::LauncherOrder,
                0,
                json!(["a.lnk", "b.lnk"]),
            ))
            .unwrap();
        assert_eq!((second.revision, second.launcher_order.revision), (2, 1));
        assert_eq!(
            second.themes.revision, 1,
            "other sections keep their revision"
        );

        let reopened = UiStateStore::new(dir.file()).snapshot().unwrap();
        assert_eq!(reopened.themes.value, Some(themes("nord", &[])));
        assert_eq!(
            reopened.launcher_order.value,
            Some(json!(["a.lnk", "b.lnk"]))
        );
        assert!(!reopened.initial);
    }

    #[test]
    fn stale_expected_revision_is_rejected_and_changes_nothing() {
        let dir = TempDir::new("cas");
        let store = UiStateStore::new(dir.file());
        store
            .save(save(UiStateSectionName::Themes, 0, themes("nord", &[])))
            .unwrap();
        let error = store
            .save(save(UiStateSectionName::Themes, 0, themes("dracula", &[])))
            .unwrap_err();
        assert_eq!(error.code, IpcErrorCode::Stale);
        let snapshot = store.snapshot().unwrap();
        assert_eq!(snapshot.themes.value, Some(themes("nord", &[])));
        assert_eq!(snapshot.revision, 1);
    }

    #[test]
    fn saving_the_stored_value_again_changes_no_revision() {
        let dir = TempDir::new("identical");
        let store = UiStateStore::new(dir.file());
        let first = store
            .save(save(UiStateSectionName::Themes, 0, themes("nord", &[])))
            .unwrap();
        assert_eq!(first.revision, 1);
        let again = store
            .save(save(UiStateSectionName::Themes, 1, themes("nord", &[])))
            .unwrap();
        assert_eq!(again.revision, 1, "an identical save is a no-op");
        assert_eq!(again.themes.revision, 1);
        let stale = store
            .save(save(UiStateSectionName::Themes, 0, themes("nord", &[])))
            .unwrap_err();
        assert_eq!(
            stale.code,
            IpcErrorCode::Stale,
            "CAS still rejects a stale revision first"
        );
    }

    #[test]
    fn sections_do_not_conflict_with_each_other() {
        let dir = TempDir::new("independent");
        let store = UiStateStore::new(dir.file());
        store
            .save(save(UiStateSectionName::Preferences, 0, json!({ "a": 1 })))
            .unwrap();
        // A theme save made against revision 0 is unaffected by the preference write.
        store
            .save(save(UiStateSectionName::Themes, 0, themes("nord", &[])))
            .unwrap();
    }

    #[test]
    fn concurrent_writers_with_the_same_expected_revision_have_one_winner() {
        let dir = TempDir::new("concurrent");
        let store = Arc::new(UiStateStore::new(dir.file()));
        let handles = (0..8)
            .map(|index| {
                let store = Arc::clone(&store);
                std::thread::spawn(move || {
                    store.save(save(
                        UiStateSectionName::ControlOrder,
                        0,
                        json!([format!("control-{index}")]),
                    ))
                })
            })
            .collect::<Vec<_>>();
        let results = handles
            .into_iter()
            .map(|handle| handle.join().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
        assert!(results
            .iter()
            .filter_map(|result| result.as_ref().err())
            .all(|error| error.code == IpcErrorCode::Stale));
        assert_eq!(store.snapshot().unwrap().control_order.revision, 1);
    }

    #[test]
    fn migration_is_idempotent_and_first_writer_wins() {
        let dir = TempDir::new("migrate");
        let store = UiStateStore::new(dir.file());
        let first = MigrateUiStateRequest {
            preferences: Some(json!({ "fontId": "inter" })),
            themes: Some(themes("monokai", &[])),
            ..Default::default()
        };
        let (snapshot, changed, _) = store.migrate_if_absent(first.clone()).unwrap();
        assert!(changed);
        assert_eq!(snapshot.revision, 1, "one document revision per migration");
        assert_eq!(snapshot.preferences.revision, 1);

        let (again, changed, _) = store.migrate_if_absent(first).unwrap();
        assert!(!changed);
        assert_eq!(again, snapshot);

        let rival = MigrateUiStateRequest {
            preferences: Some(json!({ "fontId": "aptos" })),
            launcher_order: Some(json!(["x.lnk"])),
            ..Default::default()
        };
        let (after, changed, _) = store.migrate_if_absent(rival).unwrap();
        assert!(changed, "the still-absent launcher order is seeded");
        assert_eq!(after.preferences.value, Some(json!({ "fontId": "inter" })));
        assert_eq!(after.launcher_order.value, Some(json!(["x.lnk"])));
    }

    #[test]
    fn migration_skips_an_invalid_section_and_still_commits_the_valid_ones() {
        let dir = TempDir::new("migrate-invalid");
        let store = UiStateStore::new(dir.file());
        let request = MigrateUiStateRequest {
            preferences: Some(json!({ "fontId": "inter" })),
            themes: Some(json!({ "version": 2 })),
            launcher_order: Some(json!(["x".repeat(MAX_LAUNCHER_KEY_CHARS + 1)])),
            control_order: Some(json!(["terminal"])),
            ..Default::default()
        };
        let (snapshot, changed, skipped) = store.migrate_if_absent(request).unwrap();
        assert!(changed);
        assert_eq!(
            skipped,
            vec!["themes".to_string(), "launcher order".to_string()]
        );
        assert_eq!(
            snapshot.preferences.value,
            Some(json!({ "fontId": "inter" }))
        );
        assert_eq!(snapshot.control_order.value, Some(json!(["terminal"])));
        assert_eq!(
            snapshot.themes.revision, 0,
            "the rejected section stays absent and can migrate later"
        );
        let (again, changed, skipped) = store
            .migrate_if_absent(MigrateUiStateRequest {
                themes: Some(themes("nord", &[])),
                ..Default::default()
            })
            .unwrap();
        assert!(changed && skipped.is_empty());
        assert_eq!(again.themes.value, Some(themes("nord", &[])));
    }

    #[test]
    fn migration_with_only_invalid_sections_writes_nothing() {
        let dir = TempDir::new("migrate-none");
        let store = UiStateStore::new(dir.file());
        let (snapshot, changed, skipped) = store
            .migrate_if_absent(MigrateUiStateRequest {
                themes: Some(json!({ "version": 2 })),
                ..Default::default()
            })
            .unwrap();
        assert!(!changed && snapshot.initial && !dir.file().exists());
        assert_eq!(skipped, vec!["themes".to_string()]);
    }

    #[test]
    fn corrupt_file_is_backed_up_and_replaced_by_an_empty_store() {
        let dir = TempDir::new("corrupt");
        fs::write(dir.file(), b"{ not json").unwrap();
        let store = UiStateStore::new(dir.file());
        let snapshot = store.snapshot().unwrap();
        assert!(snapshot.initial && !snapshot.read_only);
        assert!(!dir.file().exists());
        let backups = fs::read_dir(&dir.0)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().contains(".corrupt-"))
            .count();
        assert_eq!(backups, 1);
        store
            .save(save(UiStateSectionName::ControlOrder, 0, json!(["a"])))
            .unwrap();
    }

    #[test]
    fn wrong_shape_counts_as_corrupt_too() {
        let dir = TempDir::new("shape");
        fs::write(dir.file(), br#"{"version":1,"revision":"x"}"#).unwrap();
        let store = UiStateStore::new(dir.file());
        assert!(store.snapshot().unwrap().initial);
    }

    #[test]
    fn newer_schema_is_read_only_and_left_untouched() {
        let dir = TempDir::new("future");
        let future = br#"{"version":2,"revision":9,"themes":{"revision":3,"value":{"x":1}}}"#;
        fs::write(dir.file(), future).unwrap();
        let store = UiStateStore::new(dir.file());
        let snapshot = store.snapshot().unwrap();
        assert!(snapshot.read_only && !snapshot.initial);
        assert!(snapshot.error.as_deref().unwrap().contains("newer version"));
        assert_eq!(snapshot.themes.value, None);

        let error = store
            .save(save(UiStateSectionName::ControlOrder, 0, json!(["a"])))
            .unwrap_err();
        assert_eq!(error.code, IpcErrorCode::Unavailable);
        assert_eq!(
            store
                .migrate_if_absent(MigrateUiStateRequest {
                    control_order: Some(json!(["a"])),
                    ..Default::default()
                })
                .unwrap_err()
                .code,
            IpcErrorCode::Unavailable
        );
        assert_eq!(fs::read(dir.file()).unwrap(), future.to_vec());
    }

    #[test]
    fn theme_caps_and_shape_are_enforced_in_rust() {
        let dir = TempDir::new("caps");
        let store = UiStateStore::new(dir.file());
        let too_many = (0..101)
            .map(|index| format!("custom-{index}"))
            .collect::<Vec<_>>();
        let refs = too_many.iter().map(String::as_str).collect::<Vec<_>>();
        let rejected = |value: Value| {
            let error = store
                .save(save(UiStateSectionName::Themes, 0, value))
                .unwrap_err();
            assert_eq!(error.code, IpcErrorCode::Invalid, "{}", error.message);
        };
        rejected(themes("nord", &refs));
        rejected(themes("nord", &["dup", "dup"]));
        rejected(json!({ "version": 2, "selectedId": "nord", "customThemes": [] }));
        rejected(json!({ "version": 1, "selectedId": "", "customThemes": [] }));
        rejected(json!({ "version": 1, "selectedId": "nord" }));
        let mut huge = themes("nord", &["a"]);
        huge["customThemes"][0]["palette"] = json!("x".repeat(MAX_THEMES_BYTES));
        rejected(huge);
        let hundred = refs[..100].to_vec();
        store
            .save(save(
                UiStateSectionName::Themes,
                0,
                themes("nord", &hundred),
            ))
            .expect("exactly 100 custom themes are allowed");
    }

    #[test]
    fn themes_section_accepts_roughly_700_kib_and_rejects_more_than_1_mib() {
        let dir = TempDir::new("themes-1mib");
        let store = UiStateStore::new(dir.file());
        let mut roomy = themes("nord", &["a"]);
        roomy["customThemes"][0]["palette"] = json!("x".repeat(700 * 1024));
        let snapshot = store
            .save(save(UiStateSectionName::Themes, 0, roomy))
            .expect("a ~700 KiB themes section fits the 1 MiB cap");
        let mut huge = themes("nord", &["a"]);
        huge["customThemes"][0]["palette"] = json!("x".repeat(1024 * 1024 + 1));
        let error = store
            .save(save(
                UiStateSectionName::Themes,
                snapshot.themes.revision,
                huge,
            ))
            .unwrap_err();
        assert_eq!(error.code, IpcErrorCode::Invalid);
        assert!(error.message.contains("1MiB"), "{}", error.message);
    }

    #[test]
    fn preference_and_order_shapes_are_enforced() {
        let dir = TempDir::new("shapes");
        let store = UiStateStore::new(dir.file());
        let bad = |name, value: Value| {
            assert_eq!(
                store.save(save(name, 0, value)).unwrap_err().code,
                IpcErrorCode::Invalid
            );
        };
        bad(UiStateSectionName::Preferences, json!([1]));
        bad(
            UiStateSectionName::Preferences,
            json!({ "blob": "x".repeat(MAX_PREFERENCES_BYTES) }),
        );
        bad(UiStateSectionName::LauncherOrder, json!({ "a": 1 }));
        bad(UiStateSectionName::LauncherOrder, json!([""]));
        bad(UiStateSectionName::LauncherOrder, json!([1]));
        bad(
            UiStateSectionName::ControlOrder,
            json!((0..65).map(|index| format!("c{index}")).collect::<Vec<_>>()),
        );
        bad(
            UiStateSectionName::ControlOrder,
            json!(["x".repeat(MAX_CONTROL_KEY_CHARS + 1)]),
        );
    }
}

#[cfg(test)]
#[path = "ui_state_search_tier3_tests.rs"]
mod search_tier3_tests;

#[cfg(test)]
#[path = "ui_state_atomic_tests.rs"]
mod atomic_tests;

#[cfg(test)]
#[path = "ui_state_weather_tests.rs"]
mod weather_tests;

#[cfg(test)]
#[path = "ui_state_news_tests.rs"]
mod news_tests;

#[cfg(test)]
#[path = "ui_state_island_panel_tests.rs"]
mod island_panel_tests;
