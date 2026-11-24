//! Rust-owned UI state (FE-41, FE-42): themes, UI preferences, the taskbar
//! launcher order and the top-bar control order.
//!
//! These used to live only in each WebView's `localStorage`, reconciled by a
//! BroadcastChannel + `storage` + CustomEvent triple broadcast. They now live in
//! one file beside the shell settings (`jasonshell-ui-state-v1.json`):
//!
//! * every section has its own revision; a save names the revision it was made
//!   against and loses with [`IpcErrorCode::Stale`] if another window won;
//! * one document revision orders `ui-state:changed` events, which are sent to
//!   every shell surface after the commit, so listeners drop anything older than
//!   what they already hold;
//! * writes are atomic (temp file + rename), a corrupt file is moved aside to a
//!   `.corrupt-<secs>.bak` and replaced by an empty store, and a file written by a
//!   newer schema is never touched: the store reads as empty and refuses writes;
//! * [`UiStateStore::migrate_if_absent`] seeds sections from a renderer's
//!   `localStorage` exactly once (first writer wins, later calls change nothing).
//!
//! The renderer validates and normalizes section contents (it owns the palette
//! and font models); Rust enforces shape, uniqueness and the size caps.

use crate::ipc::{IpcError, IpcErrorCode};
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
const MAX_THEMES_BYTES: usize = 512 * 1024;
const MAX_PREFERENCES_BYTES: usize = 64 * 1024;
const MAX_LAUNCHER_ORDER_ENTRIES: usize = 512;
const MAX_LAUNCHER_KEY_CHARS: usize = 1024;
const MAX_CONTROL_ORDER_ENTRIES: usize = 64;
const MAX_CONTROL_KEY_CHARS: usize = 64;
const MAX_THEME_ID_CHARS: usize = 160;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum UiStateSectionName {
    Preferences,
    Themes,
    LauncherOrder,
    ControlOrder,
}

impl UiStateSectionName {
    fn label(self) -> &'static str {
        match self {
            Self::Preferences => "preferences",
            Self::Themes => "themes",
            Self::LauncherOrder => "launcher order",
            Self::ControlOrder => "control order",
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
}

impl Document {
    fn section(&self, name: UiStateSectionName) -> &UiStateSection {
        match name {
            UiStateSectionName::Preferences => &self.preferences,
            UiStateSectionName::Themes => &self.themes,
            UiStateSectionName::LauncherOrder => &self.launcher_order,
            UiStateSectionName::ControlOrder => &self.control_order,
        }
    }

    fn section_mut(&mut self, name: UiStateSectionName) -> &mut UiStateSection {
        match name {
            UiStateSectionName::Preferences => &mut self.preferences,
            UiStateSectionName::Themes => &mut self.themes,
            UiStateSectionName::LauncherOrder => &mut self.launcher_order,
            UiStateSectionName::ControlOrder => &mut self.control_order,
        }
    }
}

/// What every renderer sees: the sections plus how trustworthy they are.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct UiStateSnapshot {
    /// Orders `ui-state:changed` events; bumps on every committed change.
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
        }
    }

    fn lock(&self) -> Result<std::sync::MutexGuard<'_, Inner>, IpcError> {
        let mut inner = self
            .inner
            .lock()
            .map_err(|_| IpcError::internal("UI state lock is poisoned"))?;
        if !inner.loaded {
            let (document, read_only) = read_document(&self.path)?;
            inner.document = document;
            inner.read_only = read_only;
            inner.loaded = true;
        }
        Ok(inner)
    }

    pub fn snapshot(&self) -> Result<UiStateSnapshot, IpcError> {
        Ok(snapshot_of(&*self.lock()?))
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
        write_file_atomic(&self.path, &bytes)
            .map_err(|error| IpcError::io(format!("failed to write UI state: {error}")))?;
        inner.document = next;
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
        return Err(IpcError::invalid("Saved themes exceed 512KiB"));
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

fn validate_section(name: UiStateSectionName, value: &Value) -> Result<(), IpcError> {
    match name {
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

fn write_file_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let temp_path = path.with_extension("json.tmp");
    fs::write(&temp_path, bytes)?;
    fs::rename(&temp_path, path)
}

/// Every shell surface renders themes and preferences, so every one hears changes.
pub fn change_listener_labels() -> &'static [&'static str] {
    crate::contracts::surfaces::ALL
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

fn emit_changed(app_handle: &tauri::AppHandle, snapshot: &UiStateSnapshot) {
    // The commit is already durable; a listener that is gone just misses the push
    // and reconciles on its next load.
    if let Err(error) = crate::ipc::emit::to_labels(
        app_handle,
        change_listener_labels(),
        crate::contracts::events::UI_STATE_CHANGED,
        snapshot.clone(),
    ) {
        tracing::debug!(%error, "ui-state:changed delivery failed for a surface");
    }
}

#[tauri::command]
#[specta::specta]
pub async fn load_ui_state(
    window: tauri::WebviewWindow,
    app_handle: tauri::AppHandle,
) -> Result<UiStateSnapshot, IpcError> {
    crate::ipc::policy::authorize(&window, "load_ui_state")?;
    crate::ipc::blocking::run_blocking_ipc("load_ui_state", move || {
        store_for_app(&app_handle)?.snapshot()
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn save_ui_state(
    window: tauri::WebviewWindow,
    app_handle: tauri::AppHandle,
    request: SaveUiStateRequest,
) -> Result<UiStateSnapshot, IpcError> {
    crate::ipc::policy::authorize(&window, "save_ui_state")?;
    let admission = crate::graceful_exit::admit_mutation(&app_handle)?;
    let emitter = app_handle.clone();
    let snapshot = crate::ipc::blocking::run_blocking_ipc("save_ui_state", move || {
        let _admission = admission;
        store_for_app(&app_handle)?.save(request)
    })
    .await?;
    emit_changed(&emitter, &snapshot);
    Ok(snapshot)
}

#[tauri::command]
#[specta::specta]
pub async fn migrate_ui_state_if_absent(
    window: tauri::WebviewWindow,
    app_handle: tauri::AppHandle,
    request: MigrateUiStateRequest,
) -> Result<MigrateUiStateResponse, IpcError> {
    crate::ipc::policy::authorize(&window, "migrate_ui_state_if_absent")?;
    let admission = crate::graceful_exit::admit_mutation(&app_handle)?;
    let emitter = app_handle.clone();
    let (snapshot, changed, skipped) =
        crate::ipc::blocking::run_blocking_ipc("migrate_ui_state_if_absent", move || {
            let _admission = admission;
            store_for_app(&app_handle)?.migrate_if_absent(request)
        })
        .await?;
    if changed {
        emit_changed(&emitter, &snapshot);
    }
    Ok(MigrateUiStateResponse { snapshot, skipped })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::Arc;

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
