use crate::custom_hotkeys::CustomHotkey;
use crate::ipc::IpcError;
use crate::sync_ext::LockExt;
use crate::workspaces::{normalize_workspace, WorkspaceProfile};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Manager, WebviewWindow};

const SETTINGS_SCHEMA: &str = "jasonshell.settings";
const SETTINGS_VERSION: u32 = 1;
pub const QUICK_COMMAND_ORDER_VERSION: u32 = 1;
const SETTINGS_FILE: &str = "jasonshell-settings-v1.json";
static SETTINGS_WRITE_LOCK: Mutex<()> = Mutex::new(());

/// FIFO lane shared by every command that writes the settings file, so the last
/// invocation is the last write (see ipc::lane).
pub(crate) static SETTINGS_LANE: std::sync::LazyLock<crate::ipc::lane::KeyedLane> =
    std::sync::LazyLock::new(crate::ipc::lane::KeyedLane::new);
pub(crate) const SETTINGS_LANE_KEY: &str = "settings";

/// Validated settings cache (IPC-07 / RS-44), managed state.
///
/// A reader gets the shared Arc while the file stamp (mtime + length) is
/// unchanged, so repeated loads stop re-reading, re-parsing and re-validating the
/// file. Every successful save replaces the entry; an external edit changes the
/// stamp and forces a reload on the next fresh load. Migration, malformed-file
/// backup and the missing_hotkeys provenance stay inside load_settings_from_path,
/// which is the only loader. Locks: the entry lock is held only for a pointer
/// swap, never across I/O or a window call.
///
/// Coherence rules (the entry must never pair old settings with a newer stamp):
/// * every writer records its result with [`SettingsStore::note_persisted`]
///   while it still holds `SETTINGS_WRITE_LOCK` (see `locked_write`);
/// * [`SettingsStore::load_fresh`] publishes what it read only if no entry was
///   stored meanwhile (the revision is unchanged) and the file stamp before and
///   after the read are equal;
/// * [`SettingsStore::cached`] is read-only. A read-modify-write must reload from
///   disk under the write lock (`update_shell_settings_for_app`), never start
///   from a cached value.
#[derive(Default)]
pub struct SettingsStore {
    entry: RwLock<Option<StoreEntry>>,
    revision: std::sync::atomic::AtomicU64,
}

struct StoreEntry {
    path: PathBuf,
    stamp: Option<(SystemTime, u64)>,
    settings: Arc<ShellSettings>,
}

fn stat_settings_file(path: &Path) -> Option<Option<(SystemTime, u64)>> {
    match fs::metadata(path) {
        Ok(metadata) => Some(Some((metadata.modified().ok()?, metadata.len()))),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Some(None),
        Err(_) => None,
    }
}

impl SettingsStore {
    /// Monotonic count of cache replacements; changes whenever settings may have changed.
    fn revision(&self) -> u64 {
        self.revision.load(std::sync::atomic::Ordering::Acquire)
    }

    fn matching(
        &self,
        path: &Path,
        stamp: &Option<(SystemTime, u64)>,
    ) -> Option<Arc<ShellSettings>> {
        let entry = self
            .entry
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        entry
            .as_ref()
            .filter(|entry| entry.path == path && &entry.stamp == stamp)
            .map(|entry| entry.settings.clone())
    }

    fn store(&self, path: &Path, stamp: Option<(SystemTime, u64)>, settings: Arc<ShellSettings>) {
        self.store_if(None, path, stamp, settings);
    }

    /// Replaces the entry. With `expected_revision`, only when no other entry was
    /// stored since that revision was read (the check and the swap are atomic
    /// under the entry lock).
    fn store_if(
        &self,
        expected_revision: Option<u64>,
        path: &Path,
        stamp: Option<(SystemTime, u64)>,
        settings: Arc<ShellSettings>,
    ) -> bool {
        let mut entry = self
            .entry
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if expected_revision.is_some_and(|expected| expected != self.revision()) {
            return false;
        }
        let show_all_desktops = settings.taskbar.show_all_desktops;
        let monitor_keys = settings.ui.secondary_monitor_bars;
        *entry = Some(StoreEntry {
            path: path.to_path_buf(),
            stamp,
            settings,
        });
        self.revision
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        // Every published value (a save, a startup load, a reload after an outside edit) feeds the taskbar scan's
        // mirror of this switch, so the scan never reads a stale one.
        crate::task_windows::note_show_all_desktops(show_all_desktops);
        // Taskbar snapshots carry a monitor key only while the secondary strips are on (empty otherwise).
        crate::task_windows::note_monitor_keys(monitor_keys);
        true
    }

    /// Cached settings when the file is unchanged, otherwise loads and caches.
    /// Does file I/O (a stat, plus a read on change): call off the UI thread.
    pub(crate) fn load_fresh(&self, path: &Path) -> Result<Arc<ShellSettings>, String> {
        self.load_fresh_inner(path, || {})
    }

    /// `after_read` runs between the file read and the publish step; tests use it
    /// to interleave a writer exactly where the race window is.
    fn load_fresh_inner(
        &self,
        path: &Path,
        after_read: impl FnOnce(),
    ) -> Result<Arc<ShellSettings>, String> {
        let revision = self.revision();
        let stamp = stat_settings_file(path);
        if let Some(stamp) = stamp.as_ref() {
            if let Some(hit) = self.matching(path, stamp) {
                return Ok(hit);
            }
        }
        let settings = Arc::new(load_settings_from_path(path)?);
        after_read();
        // Publish only a read that provably matches its stamp: nothing was stored
        // while we read (a writer's `note_persisted` bumps the revision) and the
        // file did not change underneath the read. Otherwise return the value to
        // this caller but leave the cache for the next load to fill.
        if let Some(stamp) = stamp {
            if stat_settings_file(path).as_ref() == Some(&stamp) {
                self.store_if(Some(revision), path, stamp, settings.clone());
            }
        }
        Ok(settings)
    }

    /// Records a successful save/load so readers do not re-read what was just written.
    /// Call while still holding `SETTINGS_WRITE_LOCK` so the stamp belongs to the
    /// settings being recorded.
    pub(crate) fn note_persisted(&self, path: &Path, settings: &ShellSettings) {
        if let Some(stamp) = stat_settings_file(path) {
            self.store(path, stamp, Arc::new(settings.clone()));
        }
    }

    /// Last cached settings without any I/O, for main-thread callers. Read-only:
    /// never derive a write from this value.
    pub(crate) fn cached(&self) -> Option<Arc<ShellSettings>> {
        self.entry
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref()
            .map(|entry| entry.settings.clone())
    }
}

/// Settings from the in-memory cache without file I/O (UI-thread safe). The cache
/// is primed at startup and refreshed by every save.
pub(crate) fn cached_shell_settings(app_handle: &AppHandle) -> Result<Arc<ShellSettings>, String> {
    app_handle
        .try_state::<SettingsStore>()
        .and_then(|store| store.cached())
        .ok_or_else(|| "shell settings are not loaded yet".to_string())
}

fn note_cached(app_handle: &AppHandle, path: &Path, settings: &ShellSettings) {
    if let Some(store) = app_handle.try_state::<SettingsStore>() {
        store.note_persisted(path, settings);
    }
}

fn note_saved(app_handle: &AppHandle, path: &Path, saved: &ShellSettings) {
    note_cached(app_handle, path, saved);
    // Clipboard history starts and stops with its setting; the worker never blocks this write lock.
    crate::clipboard_history::request_setting(app_handle, saved.search.clipboard_history);
    // The notification-center snapshot carries Do Not Disturb; it republishes only when that value changed.
    crate::notification_center::note_settings_saved(app_handle, saved.notifications.do_not_disturb);
    // Called while the write lock is still held, so the feed's version order is the commit order. The
    // `settings` topic reads the cached settings at send time and projects them per window
    // (`settings_for_caller`): the Settings window gets custom shortcut targets, the bars get none.
    crate::state_feed::notify(app_handle, crate::state_feed::StateTopic::Settings);
    // A committed save may have toggled `ui.secondaryMonitorBars` or the bottom height the strips match: ask the
    // lifecycle worker for a reconcile (posts only; zero OS work while the setting is off and no strip exists).
    #[cfg(windows)]
    crate::shell_lifecycle::request_secondary_reconcile();
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ShellSettings {
    pub schema: String,
    pub version: u32,
    #[serde(default)]
    pub ui: ShellUiSettings,
    #[serde(default)]
    pub search: SearchSettings,
    #[serde(default)]
    pub stack_browser: StackBrowserSettings,
    #[serde(default)]
    pub workspaces: Vec<WorkspaceProfile>,
    #[serde(default)]
    #[specta(type = Vec<specta_typescript::Unknown>)]
    pub task_history: Vec<Value>,
    #[serde(default)]
    pub quick_commands: QuickCommandsSettings,
    #[serde(default = "default_standard_hotkeys")]
    pub hotkeys: StandardHotkeySettings,
    /// Edited only by the Settings window; every other writer preserves it from disk.
    #[serde(default)]
    pub automation: AutomationSettings,
    /// Bottom-bar window list options. A settings file from before this key loads with the defaults.
    #[serde(default)]
    pub taskbar: TaskbarSettings,
    /// Do Not Disturb and Focus Assist handling for JasonShell's own banners. A file from before this key loads the defaults.
    #[serde(default)]
    pub notifications: NotificationSettings,
    /// Written only by the hotkey transaction. Entries that fail to parse are dropped at load.
    #[serde(default, deserialize_with = "deserialize_lenient_custom_hotkeys")]
    #[specta(type = Vec<CustomHotkey>)]
    pub custom_hotkeys: Vec<CustomHotkey>,
}

/// Window list options for the bars. `show_all_desktops` (off by default) lists windows from every virtual desktop.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct TaskbarSettings {
    #[serde(default)]
    pub show_all_desktops: bool,
}

/// JasonShell's own notification handling. `do_not_disturb` drops JasonShell banners and chimes (they are still listed in
/// the notification center); `follow_focus_assist` (on by default) also drops them while Windows is in a quiet state.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct NotificationSettings {
    #[serde(default)]
    pub do_not_disturb: bool,
    #[serde(default = "default_true")]
    pub follow_focus_assist: bool,
}

impl Default for NotificationSettings {
    fn default() -> Self {
        Self {
            do_not_disturb: false,
            follow_focus_assist: true,
        }
    }
}

/// The persisted automation switches (both off by default). No automation verb, hotkey or voice phrase can write
/// them: only the Settings window can, through `save_shell_settings`.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq, specta::Type)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct AutomationSettings {
    pub allow_mutations: bool,
    pub allow_voice_mutations: bool,
}

impl AutomationSettings {
    pub fn policy(self) -> crate::shell_action::AutomationPolicy {
        crate::shell_action::AutomationPolicy {
            allow_mutations: self.allow_mutations,
            allow_voice_mutations: self.allow_voice_mutations,
        }
    }
}

/// A downgraded or hand-edited file may hold entries this build cannot parse (an unknown future action, an extra
/// field): they are dropped one by one instead of failing the whole settings load.
fn deserialize_lenient_custom_hotkeys<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<CustomHotkey>, D::Error> {
    Ok(match Value::deserialize(deserializer)? {
        Value::Array(items) => items
            .into_iter()
            .filter_map(|item| serde_json::from_value(item).ok())
            .collect(),
        _ => Vec::new(),
    })
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq, Hash, specta::Type)]
#[serde(transparent)]
pub struct CanonicalHotkeyBinding(pub String);

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StandardHotkeySettings {
    pub search: CanonicalHotkeyBinding,
    pub terminal: CanonicalHotkeyBinding,
    pub stack_browser: CanonicalHotkeyBinding,
    #[serde(default = "default_speech_transcription_hotkey")]
    pub speech_transcription: CanonicalHotkeyBinding,
    #[serde(default = "default_snipping_hotkey")]
    pub snipping: CanonicalHotkeyBinding,
    #[serde(default = "default_process_manager_hotkey")]
    pub process_manager: CanonicalHotkeyBinding,
    #[serde(default = "default_settings_hotkey")]
    pub settings: CanonicalHotkeyBinding,
    #[serde(default = "default_quick_commands_hotkey")]
    pub quick_commands: CanonicalHotkeyBinding,
}
fn default_quick_commands_hotkey() -> CanonicalHotkeyBinding {
    CanonicalHotkeyBinding("Alt+Q".into())
}
fn default_process_manager_hotkey() -> CanonicalHotkeyBinding {
    CanonicalHotkeyBinding("Alt+P".into())
}
fn default_settings_hotkey() -> CanonicalHotkeyBinding {
    CanonicalHotkeyBinding("Alt+O".into())
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct MissingHotkeys {
    pub snipping: bool,
    pub process_manager: bool,
    pub settings: bool,
    pub quick_commands: bool,
}
impl MissingHotkeys {
    fn from_value(value: &Value) -> Self {
        let absent = |key| {
            value
                .get("hotkeys")
                .and_then(|hotkeys| hotkeys.get(key))
                .is_none()
        };
        Self {
            snipping: absent("snipping"),
            process_manager: absent("processManager"),
            settings: absent("settings"),
            quick_commands: absent("quickCommands"),
        }
    }
}
fn missing_hotkeys_at(path: &Path) -> MissingHotkeys {
    fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
        .map(|value| MissingHotkeys::from_value(&value))
        .unwrap_or_default()
}
fn default_snipping_hotkey() -> CanonicalHotkeyBinding {
    CanonicalHotkeyBinding("Alt+S".into())
}

fn default_speech_transcription_hotkey() -> CanonicalHotkeyBinding {
    CanonicalHotkeyBinding("Ctrl+D".to_string())
}

fn default_standard_hotkeys() -> StandardHotkeySettings {
    StandardHotkeySettings {
        search: CanonicalHotkeyBinding("Ctrl+Space".to_string()),
        terminal: CanonicalHotkeyBinding("Alt+Backquote".to_string()),
        stack_browser: CanonicalHotkeyBinding("Alt+1".to_string()),
        speech_transcription: default_speech_transcription_hotkey(),
        snipping: default_snipping_hotkey(),
        process_manager: default_process_manager_hotkey(),
        settings: default_settings_hotkey(),
        quick_commands: default_quick_commands_hotkey(),
    }
}

impl Default for StandardHotkeySettings {
    fn default() -> Self {
        default_standard_hotkeys()
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ShellUiSettings {
    pub active_workspace_id: Option<String>,
    pub enable_diagnostics_export: bool,
    #[serde(default)]
    pub search_mode: SearchMode,
    #[serde(default = "default_true")]
    pub lock_top_bar_height: bool,
    #[serde(default = "default_true")]
    pub lock_bottom_bar_height: bool,
    #[serde(default = "default_top_bar_height_logical")]
    pub top_bar_height_logical: f64,
    #[serde(default = "default_bottom_bar_height_logical")]
    pub bottom_bar_height_logical: f64,
    /// Deprecated: the command panel's size now lives in the `panelGeometry` UI-state section. Kept only so older
    /// files still load; read once by the `panel_geometry::store` migration and never written by the panel again.
    #[serde(default = "default_command_panel_width_logical")]
    pub command_panel_width_logical: f64,
    /// Deprecated: see `command_panel_width_logical`.
    #[serde(default = "default_command_panel_height_logical")]
    pub command_panel_height_logical: f64,
    /// Opt-in bottom task strips on every non-primary monitor (PRD-25 / WIN-23). Off by default; files written
    /// before the field existed load as off.
    #[serde(default)]
    pub secondary_monitor_bars: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SearchSettings {
    #[serde(default = "default_search_result_limit")]
    #[specta(type = specta_typescript::Number)]
    pub result_limit: usize,
    #[serde(default)]
    pub everything: EverythingSearchSettings,
    #[serde(default)]
    pub web_engine: WebSearchEngine,
    /// Text-only, memory-only clipboard history for the `clip ` search. Off by default.
    #[serde(default)]
    pub clipboard_history: bool,
    /// Ids of search plugins the user switched on. Plugins are off until listed here.
    #[serde(default)]
    pub enabled_plugins: Vec<String>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq, specta::Type)]
#[serde(rename_all = "lowercase")]
pub enum WebSearchEngine {
    #[default]
    Google,
    DuckDuckGo,
    Bing,
    Brave,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StackBrowserSettings {
    #[serde(default)]
    pub terminal_profile: TerminalProfile,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum TerminalProfile {
    #[default]
    WindowsTerminal,
    GitBash,
    #[serde(rename = "powershell")]
    PowerShell,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct EverythingSearchSettings {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub install_mode: EverythingInstallMode,
    #[serde(default)]
    pub sdk_source: EverythingSdkSource,
    #[serde(default = "default_everything_max_results")]
    #[specta(type = specta_typescript::Number)]
    pub max_results: usize,
    #[serde(default = "default_true")]
    pub full_path_search: bool,
    #[serde(default)]
    pub sort: EverythingSortMode,
    #[serde(default)]
    pub content_search_enabled: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct QuickCommandsSettings {
    #[serde(default = "default_quick_commands_order_version")]
    pub order_version: u32,
    #[serde(default)]
    pub entries: Vec<QuickCommandEntry>,
    #[serde(default)]
    pub history: Vec<QuickCommandRunHistoryEntry>,
    #[serde(default = "default_quick_commands_list_width")]
    pub list_width: u32,
    /// Completion chime id (see `completion_sound`). Unknown or malformed values load as the default.
    #[serde(
        default = "default_completion_sound",
        deserialize_with = "lenient_completion_sound"
    )]
    #[specta(type = String)]
    pub completion_sound: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct QuickCommandRunHistoryEntry {
    #[serde(default)]
    pub run_id: String,
    pub command_id: String,
    #[specta(type = specta_typescript::Number)]
    pub started_at_epoch_ms: u64,
    #[serde(default)]
    /// Process identity, read only by native code. It exceeds 2^53 but stays a JSON number:
    /// this struct is persisted, and earlier builds reject a string here.
    #[specta(type = specta_typescript::Number)]
    pub started_at_filetime_100ns: u64,
    #[specta(type = specta_typescript::Number)]
    pub finished_at_epoch_ms: u64,
    pub process_id: u32,
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    #[serde(default)]
    pub transcript: Vec<QuickCommandTranscriptEntry>,
    pub stdout_truncated: bool,
    pub stderr_truncated: bool,
    #[serde(default)]
    pub running: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct QuickCommandTranscriptEntry {
    pub kind: String,
    pub body: String,
    pub request_id: Option<String>,
    pub prompt: Option<String>,
    pub secret: bool,
    #[serde(default)]
    #[specta(type = Option<specta_typescript::Number>)]
    pub max_length: Option<usize>,
    #[serde(default)]
    pub redacted: bool,
    #[serde(default)]
    #[specta(type = specta_typescript::Number)]
    pub sequence: u64,
    #[serde(default)]
    #[specta(type = specta_typescript::Number)]
    pub at_epoch_ms: u64,
    #[serde(default)]
    pub pending: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct QuickCommandEntry {
    pub id: String,
    pub label: String,
    pub mode: QuickCommandMode,
    pub target_path: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub commands: Vec<String>,
    pub cwd: Option<String>,
    #[serde(default)]
    pub artifact_location: Option<String>,
    /// Declared console inputs. Older builds ignore the field; empty lists are never written.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inputs: Vec<QuickCommandInput>,
}

/// A declared Quick Command input. `deny_unknown_fields` keeps a hand-edited secret `default` from being
/// saved: it fails the load instead.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq, specta::Type)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum QuickCommandInput {
    Text {
        name: String,
        label: String,
        required: bool,
        max_length: Option<u32>,
        default: Option<String>,
    },
    Secret {
        name: String,
        label: String,
        required: bool,
        max_length: Option<u32>,
        env: Option<String>,
    },
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum QuickCommandMode {
    #[default]
    Direct,
    CommandBlock,
    PowershellFile,
    CmdFile,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum SearchMode {
    TopRight,
    #[default]
    CenteredHotkey,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum EverythingInstallMode {
    #[default]
    Ask,
    Disabled,
    Managed,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum EverythingSdkSource {
    Bundled,
    #[default]
    System,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum EverythingSortMode {
    #[default]
    NameAsc,
    PathAsc,
    DateModifiedDesc,
    RunCountDesc,
}

impl Default for ShellSettings {
    fn default() -> Self {
        Self {
            schema: SETTINGS_SCHEMA.to_string(),
            version: SETTINGS_VERSION,
            ui: ShellUiSettings::default(),
            search: SearchSettings::default(),
            stack_browser: StackBrowserSettings::default(),
            workspaces: Vec::new(),
            task_history: Vec::new(),
            quick_commands: QuickCommandsSettings::default(),
            hotkeys: default_standard_hotkeys(),
            automation: AutomationSettings::default(),
            taskbar: TaskbarSettings::default(),
            notifications: NotificationSettings::default(),
            custom_hotkeys: Vec::new(),
        }
    }
}

impl Default for ShellUiSettings {
    fn default() -> Self {
        Self {
            active_workspace_id: None,
            enable_diagnostics_export: false,
            search_mode: SearchMode::CenteredHotkey,
            lock_top_bar_height: true,
            lock_bottom_bar_height: true,
            top_bar_height_logical: default_top_bar_height_logical(),
            bottom_bar_height_logical: default_bottom_bar_height_logical(),
            command_panel_width_logical: default_command_panel_width_logical(),
            command_panel_height_logical: default_command_panel_height_logical(),
            secondary_monitor_bars: false,
        }
    }
}

impl Default for SearchSettings {
    fn default() -> Self {
        Self {
            result_limit: default_search_result_limit(),
            everything: EverythingSearchSettings::default(),
            web_engine: WebSearchEngine::default(),
            clipboard_history: false,
            enabled_plugins: Vec::new(),
        }
    }
}

impl Default for EverythingSearchSettings {
    fn default() -> Self {
        Self {
            enabled: default_true(),
            install_mode: EverythingInstallMode::Ask,
            sdk_source: EverythingSdkSource::System,
            max_results: default_everything_max_results(),
            full_path_search: default_true(),
            sort: EverythingSortMode::NameAsc,
            content_search_enabled: false,
        }
    }
}

impl Default for QuickCommandsSettings {
    fn default() -> Self {
        Self {
            order_version: QUICK_COMMAND_ORDER_VERSION,
            entries: Vec::new(),
            history: Vec::new(),
            list_width: default_quick_commands_list_width(),
            completion_sound: default_completion_sound(),
        }
    }
}

fn default_completion_sound() -> String {
    crate::completion_sound::DEFAULT_COMPLETION_SOUND.to_string()
}

fn lenient_completion_sound<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<String, D::Error> {
    let value = Value::deserialize(deserializer)?;
    Ok(match value.as_str() {
        Some(id) if crate::completion_sound::is_known_completion_sound(id) => id.to_string(),
        _ => default_completion_sound(),
    })
}

fn default_search_result_limit() -> usize {
    50
}

fn default_everything_max_results() -> usize {
    100
}

fn default_quick_commands_list_width() -> u32 {
    180
}

fn default_quick_commands_order_version() -> u32 {
    0
}

fn default_true() -> bool {
    true
}

fn default_top_bar_height_logical() -> f64 {
    crate::shell_windows::TOP_BAR_HEIGHT_LOGICAL
}

fn default_bottom_bar_height_logical() -> f64 {
    crate::shell_windows::BOTTOM_BAR_HEIGHT_LOGICAL
}

fn default_command_panel_width_logical() -> f64 {
    crate::shell_windows::COMMAND_PANEL_WIDTH_LOGICAL
}

fn default_command_panel_height_logical() -> f64 {
    crate::shell_windows::COMMAND_PANEL_HEIGHT_LOGICAL
}

#[tauri::command]
#[specta::specta]
pub async fn load_shell_settings(
    window: WebviewWindow,
    app_handle: AppHandle,
) -> Result<ShellSettings, IpcError> {
    crate::ipc::policy::authorize(&window, "load_shell_settings")?;
    let label = window.label().to_owned();
    (crate::ipc::blocking::run_blocking("load_shell_settings", move || {
        let settings = load_shell_settings_for_app(&app_handle)?;
        Ok(settings_for_caller(settings, &label))
    })
    .await)
        .map_err(IpcError::from)
}

#[tauri::command]
#[specta::specta]
pub async fn save_shell_settings(
    window: WebviewWindow,
    app_handle: AppHandle,
    settings: ShellSettings,
) -> Result<ShellSettings, IpcError> {
    crate::ipc::policy::authorize(&window, "save_shell_settings")?;
    let admission = crate::graceful_exit::admit_mutation(&app_handle)?;
    let label = window.label().to_owned();
    (SETTINGS_LANE
        .run(SETTINGS_LANE_KEY, "save_shell_settings", move || {
            let _admission = admission;
            if label == crate::contracts::surfaces::COMMAND_PANEL {
                save_shell_settings_for_app(&app_handle, settings)
                    .map(|saved| settings_for_caller(saved, &label))
            } else if label == crate::contracts::surfaces::SETTINGS_PANEL {
                // Only this branch may change the automation switches. The owner-only data is read and
                // merged under the same write lock as native hotkey registration and persistence; never
                // return it here.
                save_settings_panel_for_app(&app_handle, settings)
                    .map(|saved| settings_for_caller(saved, &label))
            } else {
                Err("this window cannot save shell settings".to_string())
            }
        })
        .await)
        .map_err(IpcError::from)
}

/// The `settings` feed payload for one window: the committed settings projected like every other settings
/// answer (no Quick Commands, no custom shortcut targets except for the Settings window). Reads the cache
/// (a stat, and a read after an outside change): call it off the UI thread.
pub(crate) fn settings_feed_snapshot(
    app_handle: &AppHandle,
    label: &str,
) -> Result<ShellSettings, String> {
    load_shell_settings_for_app(app_handle).map(|settings| settings_for_caller(settings, label))
}

fn settings_for_caller(mut settings: ShellSettings, caller: &str) -> ShellSettings {
    if caller != crate::contracts::surfaces::COMMAND_PANEL {
        settings.quick_commands = QuickCommandsSettings::default();
    }
    if caller != crate::contracts::surfaces::SETTINGS_PANEL {
        // Only the Settings window edits custom shortcut targets (folders, ids): nobody else receives them.
        for hotkey in &mut settings.custom_hotkeys {
            hotkey.target = None;
        }
    }
    settings
}

// Wire-compatible shell-bar response; never serializes stored Quick Command data.
#[derive(Serialize, specta::Type)]
#[serde(transparent)]
pub struct ShellBarSettingsResponse(ShellSettings);

#[derive(Clone, Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SaveShellBarHeightRequest {
    pub edge: crate::appbar::ShellBarResizeEdge,
    pub height_logical: f64,
}

#[derive(Clone, Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SaveShellBarLockRequest {
    pub edge: crate::appbar::ShellBarResizeEdge,
    pub locked: bool,
}

#[tauri::command]
#[specta::specta]
pub async fn save_shell_bar_height(
    window: WebviewWindow,
    app_handle: AppHandle,
    request: SaveShellBarHeightRequest,
) -> Result<ShellBarSettingsResponse, IpcError> {
    crate::ipc::policy::authorize(&window, "save_shell_bar_height")?;
    let admission = crate::graceful_exit::admit_mutation(&app_handle)?;
    (SETTINGS_LANE
        .run(SETTINGS_LANE_KEY, "save_shell_bar_height", move || {
            let _admission = admission;
            save_shell_bar_height_for_app(&app_handle, request)
                .map(|settings| ShellBarSettingsResponse(settings_for_caller(settings, "")))
        })
        .await)
        .map_err(IpcError::from)
}

#[tauri::command]
#[specta::specta]
pub async fn save_shell_bar_lock(
    window: WebviewWindow,
    app_handle: AppHandle,
    request: SaveShellBarLockRequest,
) -> Result<ShellBarSettingsResponse, IpcError> {
    crate::ipc::policy::authorize(&window, "save_shell_bar_lock")?;
    let admission = crate::graceful_exit::admit_mutation(&app_handle)?;
    (SETTINGS_LANE
        .run(SETTINGS_LANE_KEY, "save_shell_bar_lock", move || {
            let _admission = admission;
            save_shell_bar_lock_for_app(&app_handle, request)
                .map(|settings| ShellBarSettingsResponse(settings_for_caller(settings, "")))
        })
        .await)
        .map_err(IpcError::from)
}

/// Loads the validated settings, served from the SettingsStore while the file is
/// unchanged. Does a file stat (and a read on change): call off the UI thread.
pub(crate) fn load_shell_settings_for_app(app_handle: &AppHandle) -> Result<ShellSettings, String> {
    let path = settings_path(app_handle)?;
    match app_handle.try_state::<SettingsStore>() {
        Some(store) => store.load_fresh(&path).map(|settings| (*settings).clone()),
        None => load_settings_from_path(&path),
    }
}
/// The automation switches as they are on disk right now (the validated cache while the file is unchanged),
/// without cloning the settings. Read for every automation request so turning a switch off takes effect at once.
/// Does a file stat: call off the UI thread.
pub(crate) fn automation_settings_for_app(
    app_handle: &AppHandle,
) -> Result<AutomationSettings, String> {
    let path = settings_path(app_handle)?;
    match app_handle.try_state::<SettingsStore>() {
        Some(store) => store.load_fresh(&path).map(|settings| settings.automation),
        None => load_settings_from_path(&path).map(|settings| settings.automation),
    }
}
/// Identity of one settings-file revision. Equal stamps mean an unchanged file (including absent).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SettingsFileStamp {
    path: PathBuf,
    revision: Option<(SystemTime, u64)>,
}
pub(crate) fn settings_file_stamp(app_handle: &AppHandle) -> Option<SettingsFileStamp> {
    let path = settings_path(app_handle).ok()?;
    let revision = match fs::metadata(&path) {
        Ok(metadata) => Some((metadata.modified().ok()?, metadata.len())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(_) => return None,
    };
    Some(SettingsFileStamp { path, revision })
}
pub(crate) fn load_hotkey_startup_settings(
    app_handle: &AppHandle,
) -> Result<(ShellSettings, MissingHotkeys), String> {
    let _guard = SETTINGS_WRITE_LOCK.lock_or_recover();
    let path = settings_path(app_handle)?;
    let missing = missing_hotkeys_at(&path);
    let settings = load_settings_from_path(&path)?;
    // A load only primes the cache; it is not a change, so nothing is announced.
    note_cached(app_handle, &path, &settings);
    Ok((settings, missing))
}
#[derive(Clone, Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SaveStandardHotkeysRequest {
    #[serde(deserialize_with = "deserialize_explicit_hotkeys")]
    #[specta(type = StandardHotkeySettings)]
    pub hotkeys: StandardHotkeySettings,
    /// Explicit and required: an old-shaped request must not silently delete the user's bindings.
    pub custom_hotkeys: Vec<CustomHotkey>,
    #[specta(type = specta_typescript::Number)]
    pub revision: u64,
}
fn deserialize_explicit_hotkeys<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<StandardHotkeySettings, D::Error> {
    let value = Value::deserialize(deserializer)?;
    let object = value
        .as_object()
        .ok_or_else(|| serde::de::Error::custom("Expected eight shortcut bindings"))?;
    let keys = [
        "search",
        "terminal",
        "stackBrowser",
        "speechTranscription",
        "snipping",
        "processManager",
        "settings",
        "quickCommands",
    ];
    if object.len() != keys.len() || keys.iter().any(|key| !object.contains_key(*key)) {
        return Err(serde::de::Error::custom(
            "Explicit Save requires all eight shortcut bindings",
        ));
    }
    serde_json::from_value(value).map_err(serde::de::Error::custom)
}
#[derive(Clone, Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BeginStandardHotkeyCaptureRequest {
    #[specta(type = specta_typescript::Number)]
    pub revision: u64,
}
#[derive(Clone, Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StandardHotkeyCaptureRequest {
    pub lease_id: String,
    #[specta(type = specta_typescript::Number)]
    pub revision: u64,
}

/// Choices for the custom-hotkey target pickers. Settings never receives Quick Command bodies, so ids and labels
/// come from here; built-in themes and snap layouts come from Rust so the renderer holds no duplicate list.
#[derive(Clone, Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct HotkeyActionTargets {
    pub quick_commands: Vec<crate::shell_action::ListEntry>,
    pub themes: Vec<crate::shell_action::ThemeEntry>,
    pub snap_actions: Vec<crate::shell_action::ListEntry>,
}

#[tauri::command]
#[specta::specta]
pub async fn list_hotkey_action_targets(
    window: WebviewWindow,
    app_handle: AppHandle,
) -> Result<HotkeyActionTargets, IpcError> {
    crate::ipc::policy::authorize(&window, "list_hotkey_action_targets")?;
    (crate::ipc::blocking::run_blocking("list_hotkey_action_targets", move || {
        crate::shell_executor::hotkey_action_targets(&app_handle)
    })
    .await)
        .map_err(IpcError::from)
}

#[cfg(windows)]
async fn settings_hotkey_worker<T: Send + 'static>(
    window: WebviewWindow,
    app: AppHandle,
    work: impl FnOnce(AppHandle, crate::snipping::coordinator::Caller) -> Result<T, String>
        + Send
        + 'static,
) -> Result<T, IpcError> {
    tauri::async_runtime::spawn_blocking(move || {
        let caller = crate::windows_key_hook::authorize_settings_instance(&window, &app)
            .map_err(IpcError::unauthorized)?;
        work(app, caller).map_err(IpcError::from)
    })
    .await
    .map_err(|_| IpcError::internal("Shortcut operation failed"))?
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum HotkeyBindingState {
    Active,
    Inactive,
    CapturePaused,
}

#[derive(Clone, Debug, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct HotkeyBindingStatus {
    pub action: String,
    pub id: i32,
    pub binding: String,
    pub active: bool,
    pub reason: Option<String>,
    pub state: HotkeyBindingState,
}

/// Runtime registration status of the standard hotkeys.
#[derive(Clone, Debug, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StandardHotkeyStatus {
    /// Settings revision counter: a safe integer, so it travels as a JS number.
    #[specta(type = f64)]
    pub revision: u64,
    pub bindings: Vec<HotkeyBindingStatus>,
}

/// Acknowledgement of a hotkey capture lease.
#[derive(Clone, Debug, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct HotkeyCaptureLease {
    pub lease_id: String,
    #[specta(type = f64)]
    pub revision: u64,
    #[specta(type = f64)]
    pub sequence: u64,
    #[specta(type = f64)]
    pub expires_in_ms: u64,
    pub registered_bindings: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SaveStandardHotkeysResponse {
    pub committed: bool,
    pub settings: ShellSettings,
    pub status: Option<StandardHotkeyStatus>,
    pub status_error: Option<String>,
}

/// The native hotkey owner answers in JSON; this is the one typed boundary.
fn typed_native<T: serde::de::DeserializeOwned>(value: Value) -> Result<T, IpcError> {
    serde_json::from_value(value)
        .map_err(|_| IpcError::internal("Malformed shortcut response from the native owner"))
}

#[cfg(windows)]
#[tauri::command]
#[specta::specta]
pub async fn get_standard_hotkey_status(
    window: WebviewWindow,
    app_handle: AppHandle,
) -> Result<StandardHotkeyStatus, IpcError> {
    settings_hotkey_worker(window, app_handle, move |_, caller| {
        crate::windows_key_hook::standard_hotkey_status(caller)
    })
    .await
    .and_then(typed_native)
}

#[cfg(windows)]
#[tauri::command]
#[specta::specta]
pub async fn save_standard_hotkeys(
    window: WebviewWindow,
    app_handle: AppHandle,
    request: SaveStandardHotkeysRequest,
) -> Result<SaveStandardHotkeysResponse, IpcError> {
    settings_hotkey_worker(window, app_handle, move |app, caller| {
        let _admission = crate::graceful_exit::admit_mutation(&app)?;
        let path = settings_path(&app)?;
        standard_hotkey_save_response(
            || {
                save_hotkey_settings_transaction(
                    &path,
                    request.hotkeys,
                    request.custom_hotkeys,
                    |hotkeys, custom| {
                        crate::windows_key_hook::register_standard_hotkeys(
                            caller.clone(),
                            hotkeys.clone(),
                            custom.to_vec(),
                            request.revision,
                        )
                    },
                    |path, settings| {
                        let saved =
                            persist_settings_to_path(path, settings, MissingHotkeys::default())?;
                        note_saved(&app, path, &saved);
                        Ok(saved)
                    },
                    crate::windows_key_hook::restore_standard_hotkey_snapshot,
                )
            },
            crate::windows_key_hook::committed_standard_hotkey_status,
        )
    })
    .await
    .and_then(typed_native)
}

// Production response-phase seam. Only transaction failures mean failed Save.
// Runtime observation is deliberately separate from the durable result: an
// unavailable native channel cannot undo publication or prove active bindings.
fn standard_hotkey_save_response(
    save: impl FnOnce() -> Result<ShellSettings, String>,
    observe_status: impl FnOnce() -> Result<Value, String>,
) -> Result<Value, String> {
    let settings = save()?;
    let (status, status_error) = match observe_status() {
        Ok(status) => (Some(status), None),
        Err(_) => (
            None,
            Some("Shortcuts saved; runtime status unavailable. Refresh shortcut status."),
        ),
    };
    Ok(serde_json::json!({
        "committed": true,
        "settings": settings_for_caller(settings, crate::contracts::surfaces::SETTINGS_PANEL),
        "status": status,
        "statusError": status_error,
    }))
}

// The explicit shortcut Save path: the eight standard bindings and up to sixteen custom ones, all or
// nothing. Its snapshot is supplied by the native owner and may contain vacant upgrade slots; disk
// settings are not rollback authority. The lock serializes all settings owners through publication.
// Both lists are validated before anything is registered; only `hotkeys` and `custom_hotkeys` are
// replaced, so the automation switches always come from the fresh file.
fn save_hotkey_settings_transaction<Snapshot>(
    path: &Path,
    hotkeys: StandardHotkeySettings,
    custom: Vec<CustomHotkey>,
    register: impl FnOnce(&StandardHotkeySettings, &[CustomHotkey]) -> Result<Snapshot, String>,
    persist: impl FnOnce(&Path, ShellSettings) -> Result<ShellSettings, String>,
    restore: impl FnOnce(Snapshot) -> Result<(), String>,
) -> Result<ShellSettings, String> {
    let _guard = SETTINGS_WRITE_LOCK.lock_or_recover();
    let hotkeys = validate_standard_hotkey_settings(hotkeys)?;
    let custom = crate::custom_hotkeys::validate_custom_hotkeys(custom, &hotkeys)
        .map_err(|error| error.to_string())?;
    let mut settings = load_settings_from_path(path)?;
    settings.hotkeys = hotkeys;
    settings.custom_hotkeys = custom;
    let previous = register(&settings.hotkeys, &settings.custom_hotkeys)?;
    match persist(path, settings) {
        Ok(saved) => Ok(saved),
        Err(error) => match restore(previous) {
            Ok(()) => Err(error),
            Err(restore) => Err(format!("{error}; {restore}; refresh shortcut status")),
        },
    }
}

#[cfg(windows)]
#[tauri::command]
#[specta::specta]
pub async fn begin_standard_hotkey_capture(
    window: WebviewWindow,
    app_handle: AppHandle,
    request: BeginStandardHotkeyCaptureRequest,
) -> Result<HotkeyCaptureLease, IpcError> {
    settings_hotkey_worker(window, app_handle, move |app, caller| {
        let _admission = crate::graceful_exit::admit_mutation(&app)?;
        crate::windows_key_hook::capture_command(caller, "begin", request.revision, None)
    })
    .await
    .and_then(typed_native)
}
#[cfg(windows)]
#[tauri::command]
#[specta::specta]
pub async fn renew_standard_hotkey_capture(
    window: WebviewWindow,
    app_handle: AppHandle,
    request: StandardHotkeyCaptureRequest,
) -> Result<HotkeyCaptureLease, IpcError> {
    settings_hotkey_worker(window, app_handle, move |_, caller| {
        crate::windows_key_hook::capture_command(
            caller,
            "renew",
            request.revision,
            Some(request.lease_id),
        )
    })
    .await
    .and_then(typed_native)
}
#[cfg(windows)]
#[tauri::command]
#[specta::specta]
pub async fn end_standard_hotkey_capture(
    window: WebviewWindow,
    app_handle: AppHandle,
    request: StandardHotkeyCaptureRequest,
) -> Result<(), IpcError> {
    settings_hotkey_worker(window, app_handle, move |_, caller| {
        crate::windows_key_hook::capture_command(
            caller,
            "end",
            request.revision,
            Some(request.lease_id),
        )
    })
    .await
    .map(|_| ())
}

/// The one persist helper for ordinary settings writers: takes the process-wide
/// write lock, runs `body` (which reloads from disk and writes), and records the
/// result in the cache **before** the lock is released, so the cache entry is
/// always the newest write paired with its own stamp.
fn locked_write(
    app_handle: &AppHandle,
    body: impl FnOnce(&Path) -> Result<ShellSettings, String>,
) -> Result<ShellSettings, String> {
    let path = settings_path(app_handle)?;
    locked_write_at(&path, body, |path, saved| {
        note_saved(app_handle, path, saved)
    })
}

/// `locked_write` over an explicit path and cache hook (the production body of
/// every ordinary writer; tests drive it with a store of their own). `note` runs
/// while the write lock is still held.
fn locked_write_at(
    path: &Path,
    body: impl FnOnce(&Path) -> Result<ShellSettings, String>,
    note: impl FnOnce(&Path, &ShellSettings),
) -> Result<ShellSettings, String> {
    let _guard = SETTINGS_WRITE_LOCK.lock_or_recover();
    let saved = body(path)?;
    note(path, &saved);
    Ok(saved)
}

pub(crate) fn save_shell_settings_for_app(
    app_handle: &AppHandle,
    settings: ShellSettings,
) -> Result<ShellSettings, String> {
    locked_write(app_handle, |path| {
        save_unrelated_settings_locked(path, settings, false)
    })
}

fn save_settings_panel_for_app(
    app_handle: &AppHandle,
    settings: ShellSettings,
) -> Result<ShellSettings, String> {
    locked_write(app_handle, |path| {
        save_unrelated_settings_locked(path, settings, true)
    })
}

/// Path-level seam for the acceptance fixtures: the same transaction as the
/// production writers, with the lock taken here.
#[cfg(test)]
fn save_unrelated_settings(
    path: &Path,
    settings: ShellSettings,
    panel: bool,
) -> Result<ShellSettings, String> {
    let _guard = SETTINGS_WRITE_LOCK.lock_or_recover();
    save_unrelated_settings_locked(path, settings, panel)
}

/// Caller holds `SETTINGS_WRITE_LOCK`.
fn save_unrelated_settings_locked(
    path: &Path,
    mut settings: ShellSettings,
    panel: bool,
) -> Result<ShellSettings, String> {
    let previous = load_settings_from_path(path)?;
    settings.hotkeys = previous.hotkeys;
    // Custom shortcuts are only ever written by the hotkey transaction.
    settings.custom_hotkeys = previous.custom_hotkeys;
    if panel {
        settings.quick_commands = previous.quick_commands;
    } else {
        // Only the Settings window can change the automation switches.
        settings.automation = previous.automation;
    }
    save_settings_to_path(path, settings)
}

// OS-free seam for exercising owner merge, registration failure and disk-write
// rollback with injected callbacks. The lock covers the entire read/merge/
// register/write transaction so Quick Commands cannot be overwritten by a
// concurrent owner update.
#[cfg(test)]
fn save_settings_transaction(
    path: &Path,
    settings: ShellSettings,
    merge: impl FnOnce(ShellSettings, &ShellSettings) -> ShellSettings,
    mut configure: impl FnMut(&StandardHotkeySettings) -> Result<(), String>,
    persist: impl FnOnce(&Path, ShellSettings) -> Result<ShellSettings, String>,
) -> Result<ShellSettings, String> {
    let _guard = SETTINGS_WRITE_LOCK.lock_or_recover();
    let previous = load_settings_from_path(path)?;
    let mut settings = merge(settings, &previous);
    settings.schema = SETTINGS_SCHEMA.to_string();
    settings.version = SETTINGS_VERSION;
    let settings = validate_settings(settings)?;
    reject_secret_setting_keys(
        &serde_json::to_value(&settings)
            .map_err(|error| format!("failed to inspect shell settings: {error}"))?,
        &[],
    )?;
    configure(&settings.hotkeys)?;
    if let Err(error) = persist(path, settings.clone()) {
        return match configure(&previous.hotkeys) {
            Ok(()) => Err(error),
            Err(restore_error) => Err(format!(
                "{error}; failed to restore previous hotkeys: {restore_error}"
            )),
        };
    }
    Ok(settings)
}

pub(crate) fn update_shell_settings_for_app(
    app_handle: &AppHandle,
    update: impl FnOnce(&mut ShellSettings),
) -> Result<ShellSettings, String> {
    locked_write(app_handle, |path| update_settings_to_path(path, update))
}

/// Caller holds `SETTINGS_WRITE_LOCK`; always starts from the file, never the cache.
fn update_settings_to_path(
    path: &Path,
    update: impl FnOnce(&mut ShellSettings),
) -> Result<ShellSettings, String> {
    try_update_settings_to_path(path, |settings| {
        update(settings);
        Ok(())
    })
    .map(|(saved, ())| saved)
}

/// Fallible read-modify-write from the file: when `update` fails nothing is
/// written. Caller holds `SETTINGS_WRITE_LOCK`.
fn try_update_settings_to_path<T>(
    path: &Path,
    update: impl FnOnce(&mut ShellSettings) -> Result<T, String>,
) -> Result<(ShellSettings, T), String> {
    let mut settings = load_settings_from_path(path)?;
    let previous_quick_commands = settings.quick_commands.clone();
    let previous_hotkeys = settings.hotkeys.clone();
    let previous_custom = settings.custom_hotkeys.clone();
    let previous_automation = settings.automation;
    let output = update(&mut settings)?;
    settings.hotkeys = previous_hotkeys;
    settings.custom_hotkeys = previous_custom;
    settings.automation = previous_automation;
    if settings.quick_commands.entries != previous_quick_commands.entries
        || settings.quick_commands.list_width != previous_quick_commands.list_width
    {
        settings.quick_commands.order_version = QUICK_COMMAND_ORDER_VERSION;
    }
    Ok((save_settings_to_path(path, settings)?, output))
}

/// Read-modify-write with validation: `update` sees the settings as they are on
/// disk right now (under the write lock, never a cached or earlier-loaded copy)
/// and may reject the change; a rejection writes nothing. The saved settings are
/// recorded in the cache before the lock is released.
pub(crate) fn try_update_shell_settings_for_app<T>(
    app_handle: &AppHandle,
    update: impl FnOnce(&mut ShellSettings) -> Result<T, String>,
) -> Result<(ShellSettings, T), String> {
    let mut output = None;
    let saved = locked_write(app_handle, |path| {
        let (saved, value) = try_update_settings_to_path(path, update)?;
        output = Some(value);
        Ok(saved)
    })?;
    let output = output.ok_or_else(|| "settings update produced no result".to_string())?;
    Ok((saved, output))
}

pub(crate) fn save_shell_bar_height_for_app(
    app_handle: &AppHandle,
    request: SaveShellBarHeightRequest,
) -> Result<ShellSettings, String> {
    locked_write(app_handle, |path| {
        save_shell_bar_height_locked(path, request)
    })
}

/// Persists Do Not Disturb through the same locked, atomic write as every other settings writer; the cache and the
/// `settings` topic follow.
pub(crate) fn set_do_not_disturb_for_app(
    app_handle: &AppHandle,
    enabled: bool,
) -> Result<ShellSettings, String> {
    locked_write(app_handle, |path| {
        update_settings_to_path(path, |settings| {
            settings.notifications.do_not_disturb = enabled;
        })
    })
}

pub(crate) fn save_shell_bar_lock_for_app(
    app_handle: &AppHandle,
    request: SaveShellBarLockRequest,
) -> Result<ShellSettings, String> {
    locked_write(app_handle, |path| save_shell_bar_lock_locked(path, request))
}

#[cfg(test)]
fn save_shell_bar_height_to_path(
    path: &Path,
    request: SaveShellBarHeightRequest,
) -> Result<ShellSettings, String> {
    let _guard = SETTINGS_WRITE_LOCK.lock_or_recover();
    save_shell_bar_height_locked(path, request)
}

#[cfg(test)]
fn save_shell_bar_lock_to_path(
    path: &Path,
    request: SaveShellBarLockRequest,
) -> Result<ShellSettings, String> {
    let _guard = SETTINGS_WRITE_LOCK.lock_or_recover();
    save_shell_bar_lock_locked(path, request)
}

/// Caller holds `SETTINGS_WRITE_LOCK`.
fn save_shell_bar_height_locked(
    path: &Path,
    request: SaveShellBarHeightRequest,
) -> Result<ShellSettings, String> {
    let mut settings = load_settings_from_path(&path)?;
    match request.edge {
        crate::appbar::ShellBarResizeEdge::Top => {
            settings.ui.top_bar_height_logical = request.height_logical;
        }
        crate::appbar::ShellBarResizeEdge::Bottom => {
            settings.ui.bottom_bar_height_logical = request.height_logical;
        }
    }
    save_settings_to_path(&path, settings)
}

/// Caller holds `SETTINGS_WRITE_LOCK`.
fn save_shell_bar_lock_locked(
    path: &Path,
    request: SaveShellBarLockRequest,
) -> Result<ShellSettings, String> {
    let mut settings = load_settings_from_path(&path)?;
    match request.edge {
        crate::appbar::ShellBarResizeEdge::Top => {
            settings.ui.lock_top_bar_height = request.locked;
        }
        crate::appbar::ShellBarResizeEdge::Bottom => {
            settings.ui.lock_bottom_bar_height = request.locked;
        }
    }
    save_settings_to_path(&path, settings)
}

fn settings_path(app_handle: &AppHandle) -> Result<PathBuf, String> {
    #[cfg(all(test, windows))]
    if let Some(path) = shutdown_test_probe::override_path(app_handle) {
        return Ok(path);
    }
    app_handle
        .path()
        .app_local_data_dir()
        .map(|dir| dir.join(SETTINGS_FILE))
        .map_err(|error| format!("failed to resolve settings directory: {error}"))
}

#[tracing::instrument(level = "debug", name = "settings_load", skip_all)]
fn load_settings_from_path(path: &Path) -> Result<ShellSettings, String> {
    if !path.exists() {
        return Ok(ShellSettings::default());
    }

    let raw = fs::read_to_string(path)
        .map_err(|error| format!("failed to read shell settings: {error}"))?;
    let value = match serde_json::from_str::<Value>(&raw) {
        Ok(value) => value,
        Err(error) => {
            backup_corrupt_settings(path).map_err(|backup_error| {
                format!("failed to back up corrupt settings: {backup_error}")
            })?;
            let _ = error;
            return Ok(ShellSettings::default());
        }
    };
    let mut value = value;
    drop_unreadable_automation(&mut value);
    let missing = MissingHotkeys::from_value(&value);
    let settings = migrate_settings_value(value)?;
    reject_secret_setting_keys(
        &serde_json::to_value(&settings)
            .map_err(|error| format!("failed to inspect shell settings: {error}"))?,
        &[],
    )?;
    let mut settings = validate_settings_with_missing(settings, missing)?;
    settings.custom_hotkeys = crate::custom_hotkeys::sanitize_loaded(
        std::mem::take(&mut settings.custom_hotkeys),
        &settings.hotkeys,
    );
    Ok(settings)
}

/// A damaged or hand-edited `automation` section must never stop the file from loading, and must never turn a
/// switch on: any error means both switches off. Requests stay strict (`ShellSettings` itself still rejects it).
fn drop_unreadable_automation(value: &mut Value) {
    let Some(object) = value.as_object_mut() else {
        return;
    };
    // A JSON array would also deserialize into the struct (as a sequence), so only an object is readable.
    let unreadable = object.get("automation").is_some_and(|section| {
        !section.is_object()
            || serde_json::from_value::<AutomationSettings>(section.clone()).is_err()
    });
    if unreadable {
        object.remove("automation");
        tracing::warn!("the saved automation section was unreadable; both switches are off");
    }
}

fn save_settings_to_path(path: &Path, settings: ShellSettings) -> Result<ShellSettings, String> {
    persist_settings_to_path(path, settings, missing_hotkeys_at(path))
}

#[tracing::instrument(level = "debug", name = "settings_save", skip_all)]
fn persist_settings_to_path(
    path: &Path,
    mut settings: ShellSettings,
    missing: MissingHotkeys,
) -> Result<ShellSettings, String> {
    settings.schema = SETTINGS_SCHEMA.to_string();
    settings.version = SETTINGS_VERSION;
    settings = validate_settings_with_missing(settings, missing)?;
    reject_secret_setting_keys(
        &serde_json::to_value(&settings)
            .map_err(|error| format!("failed to inspect shell settings: {error}"))?,
        &[],
    )?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("failed to create settings directory: {error}"))?;
    }
    let mut value = serde_json::to_value(&settings)
        .map_err(|error| format!("failed to serialize shell settings: {error}"))?;
    if let Some(hotkeys) = value.get_mut("hotkeys").and_then(Value::as_object_mut) {
        for (key, omitted) in [
            ("snipping", missing.snipping),
            ("processManager", missing.process_manager),
            ("settings", missing.settings),
            ("quickCommands", missing.quick_commands),
        ] {
            if omitted {
                hotkeys.remove(key);
            }
        }
    }
    let bytes = serde_json::to_vec_pretty(&value)
        .map_err(|error| format!("failed to serialize shell settings: {error}"))?;
    crate::atomic_file::write_atomic(path, &bytes)
        .map_err(|error| format!("failed to write shell settings: {error}"))?;
    Ok(settings)
}

fn validate_settings(settings: ShellSettings) -> Result<ShellSettings, String> {
    validate_loaded_settings(settings, false)
}
fn validate_loaded_settings(
    settings: ShellSettings,
    missing_snipping: bool,
) -> Result<ShellSettings, String> {
    validate_settings_with_missing(
        settings,
        MissingHotkeys {
            snipping: missing_snipping,
            ..Default::default()
        },
    )
}
fn validate_settings_with_missing(
    mut settings: ShellSettings,
    missing: MissingHotkeys,
) -> Result<ShellSettings, String> {
    settings.search.result_limit = settings.search.result_limit.clamp(1, 100);
    settings.search.everything.max_results = settings.search.everything.max_results.clamp(1, 200);
    settings.ui.top_bar_height_logical = clamp_shell_bar_height_logical(
        settings.ui.top_bar_height_logical,
        crate::shell_windows::MIN_TOP_BAR_HEIGHT_LOGICAL,
    );
    settings.ui.bottom_bar_height_logical = clamp_shell_bar_height_logical(
        settings.ui.bottom_bar_height_logical,
        crate::shell_windows::MIN_BOTTOM_BAR_HEIGHT_LOGICAL,
    );
    if settings.search.everything.content_search_enabled {
        settings.search.everything.content_search_enabled = false;
    }
    settings.search.enabled_plugins =
        validate_enabled_plugin_ids(std::mem::take(&mut settings.search.enabled_plugins))?;

    let mut workspaces = Vec::with_capacity(settings.workspaces.len());
    for workspace in settings.workspaces {
        workspaces.push(normalize_workspace(workspace)?);
    }
    settings.workspaces = workspaces;
    settings.quick_commands = validate_quick_commands_settings(settings.quick_commands)?;
    settings.hotkeys = validate_hotkeys_with_missing(settings.hotkeys, missing)?;
    Ok(settings)
}

/// Duplicates collapse keeping first order; a malformed id or too many plugins is refused so the
/// stored list can never name a path-like or unbounded value.
fn validate_enabled_plugin_ids(ids: Vec<String>) -> Result<Vec<String>, String> {
    let mut seen = std::collections::HashSet::new();
    let mut unique = Vec::with_capacity(ids.len());
    for id in ids {
        if !crate::search_plugins::is_valid_plugin_id(&id) {
            return Err("search plugin ids use lowercase letters, digits, '.', '_' and '-'".into());
        }
        if seen.insert(id.clone()) {
            unique.push(id);
        }
    }
    if unique.len() > crate::search_plugins::MAX_ENABLED_PLUGINS {
        return Err(format!(
            "at most {} search plugins can be enabled",
            crate::search_plugins::MAX_ENABLED_PLUGINS
        ));
    }
    Ok(unique)
}

const MAX_HOTKEY_BINDING_LENGTH: usize = 32;

// Security acceptance coverage: rejects_empty_hotkey_binding,
// rejects_control_char_hotkey_binding, rejects_unknown_hotkey_key,
// rejects_unknown_hotkey_modifier, rejects_bare_hotkey_key,
// rejects_ctrl_alt_altgr_conflict, rejects_duplicate_standard_hotkeys,
// canonicalizes_hotkey_bindings_before_persisting.

pub(crate) fn validate_standard_hotkey_settings(
    hotkeys: StandardHotkeySettings,
) -> Result<StandardHotkeySettings, String> {
    validate_loaded_hotkeys(hotkeys, false)
}
pub(crate) fn validate_loaded_hotkeys(
    hotkeys: StandardHotkeySettings,
    missing_snipping: bool,
) -> Result<StandardHotkeySettings, String> {
    validate_hotkeys_with_missing(
        hotkeys,
        MissingHotkeys {
            snipping: missing_snipping,
            ..Default::default()
        },
    )
}
pub(crate) fn validate_hotkeys_with_missing(
    hotkeys: StandardHotkeySettings,
    missing: MissingHotkeys,
) -> Result<StandardHotkeySettings, String> {
    let normalized = StandardHotkeySettings {
        search: canonicalize_hotkey_binding(&hotkeys.search.0)?,
        terminal: canonicalize_hotkey_binding(&hotkeys.terminal.0)?,
        stack_browser: canonicalize_hotkey_binding(&hotkeys.stack_browser.0)?,
        speech_transcription: canonicalize_hotkey_binding(&hotkeys.speech_transcription.0)?,
        snipping: canonicalize_hotkey_binding(&hotkeys.snipping.0)?,
        process_manager: canonicalize_hotkey_binding(&hotkeys.process_manager.0)?,
        settings: canonicalize_hotkey_binding(&hotkeys.settings.0)?,
        quick_commands: canonicalize_hotkey_binding(&hotkeys.quick_commands.0)?,
    };
    let mut unique = HashSet::new();
    for binding in [
        &normalized.search,
        &normalized.terminal,
        &normalized.stack_browser,
        &normalized.speech_transcription,
    ] {
        if !unique.insert(binding.0.as_str()) {
            return Err("standard hotkey bindings must be unique".to_string());
        }
    }
    // Explicit fields own their chords before inferred additions, regardless of
    // slot order. The snipping exception remains independently provenance-bound.
    for (binding, inferred, default) in [
        (&normalized.snipping, missing.snipping, "Alt+S"),
        (
            &normalized.process_manager,
            missing.process_manager,
            "Alt+P",
        ),
        (&normalized.settings, missing.settings, "Alt+O"),
        (&normalized.quick_commands, missing.quick_commands, "Alt+Q"),
    ] {
        if !inferred && !unique.insert(binding.0.as_str()) {
            return Err("standard hotkey bindings must be unique".into());
        }
        if inferred && binding.0 != default {
            return Err("invalid inferred hotkey default".into());
        }
    }
    Ok(normalized)
}

#[cfg(test)]
include!("../tests/fixtures/snipping_settings_acceptance.rs");

pub(crate) fn canonicalize_hotkey_binding(value: &str) -> Result<CanonicalHotkeyBinding, String> {
    if value.chars().any(char::is_control) {
        return Err("hotkey binding contains control characters".to_string());
    }
    let value = value.trim();
    if value.is_empty() {
        return Err("hotkey binding must not be empty".to_string());
    }
    if value.len() > MAX_HOTKEY_BINDING_LENGTH {
        return Err("hotkey binding is too long".to_string());
    }
    let parts = value.split('+').map(str::trim).collect::<Vec<_>>();
    if parts.len() < 2 {
        return Err("hotkey binding must include a modifier".to_string());
    }
    if parts.len() != 2 {
        return Err("Ctrl+Alt hotkeys conflict with AltGr".to_string());
    }
    let modifier = match parts[0].to_ascii_lowercase().as_str() {
        "ctrl" | "control" => "Ctrl",
        "alt" => "Alt",
        _ => return Err("unknown hotkey modifier".to_string()),
    };
    let lowered = parts[1].to_ascii_lowercase();
    let key = match lowered.as_str() {
        "space" => "Space".to_string(),
        "backquote" | "`" => "Backquote".to_string(),
        _ if parts[1].len() == 1 && parts[1].bytes().all(|b| b.is_ascii_alphanumeric()) => {
            parts[1].to_ascii_uppercase()
        }
        _ => return Err("unknown hotkey key".to_string()),
    };
    Ok(CanonicalHotkeyBinding(format!("{modifier}+{key}")))
}

pub(crate) fn clamp_shell_bar_height_logical(value: f64, minimum: f64) -> f64 {
    if !value.is_finite() {
        return minimum;
    }
    value.clamp(minimum, 120.0)
}

fn validate_quick_commands_settings(
    mut quick_commands: QuickCommandsSettings,
) -> Result<QuickCommandsSettings, String> {
    if quick_commands.order_version > QUICK_COMMAND_ORDER_VERSION {
        return Err(format!(
            "unsupported quick command order version: {}",
            quick_commands.order_version
        ));
    }
    quick_commands.list_width = quick_commands.list_width.clamp(128, 420);
    let mut seen_ids = HashSet::new();
    let mut normalized = Vec::with_capacity(quick_commands.entries.len());
    for entry in quick_commands.entries {
        let entry = validate_quick_command_entry(&entry)?;
        if !seen_ids.insert(entry.id.clone()) {
            return Err(format!("quick command id must be unique: {}", entry.id));
        }
        normalized.push(entry);
    }
    quick_commands.entries = normalized;
    // Pre-runId history cannot be safely addressed by stop/input IPC.
    quick_commands
        .history
        .retain(|entry| !entry.run_id.trim().is_empty() && !entry.command_id.trim().is_empty());
    Ok(quick_commands)
}

pub(crate) fn validate_quick_command_entry(
    entry: &QuickCommandEntry,
) -> Result<QuickCommandEntry, String> {
    let id = entry.id.trim();
    if !is_slug_safe_id(id) {
        return Err(format!(
            "quick command id must be slug-safe lowercase text: {}",
            entry.id
        ));
    }

    let label = entry.label.trim();
    if label.is_empty() {
        return Err("quick command label must not be empty".to_string());
    }

    let target_path = entry.target_path.trim();
    let target_is_absolute = Path::new(target_path).is_absolute();
    let (mode, commands) = match entry.mode {
        QuickCommandMode::Direct => {
            if target_path.is_empty() {
                return Err(format!(
                    "quick command '{}' target path must not be empty",
                    id
                ));
            }
            if !target_is_absolute && !is_safe_command_token(target_path) {
                return Err(format!(
                    "quick command '{}' direct mode target must be an absolute path or safe command token",
                    id
                ));
            }
            (QuickCommandMode::Direct, Vec::new())
        }
        QuickCommandMode::CommandBlock => {
            let commands = validate_quick_command_commands(&entry.commands, id)?;
            (QuickCommandMode::CommandBlock, commands)
        }
        QuickCommandMode::PowershellFile => (
            QuickCommandMode::CommandBlock,
            vec![legacy_powershell_file_command(target_path, &entry.args)],
        ),
        QuickCommandMode::CmdFile => (
            QuickCommandMode::CommandBlock,
            vec![legacy_cmd_file_command(target_path, &entry.args)],
        ),
    };

    let args = validate_quick_command_args(&entry.args, id)?;
    let cwd = normalize_optional_absolute_dir(entry.cwd.as_deref(), id)?;
    let artifact_location =
        normalize_optional_absolute_windows_path(entry.artifact_location.as_deref(), id)?;
    let inputs = crate::quick_commands::inputs::validate_quick_command_inputs(id, &entry.inputs)?;
    crate::quick_commands::inputs::validate_quick_command_placeholders(
        id,
        &inputs,
        mode,
        target_path,
        &args,
        &commands,
    )?;
    Ok(QuickCommandEntry {
        id: id.to_string(),
        label: label.to_string(),
        mode,
        target_path: if mode == QuickCommandMode::Direct {
            target_path.to_string()
        } else {
            String::new()
        },
        args: if mode == QuickCommandMode::Direct {
            args
        } else {
            Vec::new()
        },
        commands,
        cwd,
        artifact_location,
        inputs,
    })
}

pub(crate) fn normalize_optional_absolute_windows_path(
    value: Option<&str>,
    command_id: &str,
) -> Result<Option<String>, String> {
    let Some(value) = value else { return Ok(None) };
    let value = value.trim();
    if value.is_empty() {
        return Ok(None);
    }
    if value.chars().any(char::is_control) || !is_lexical_absolute_windows_path(value) {
        return Err(format!(
            "quick command '{}' artifact location must be an absolute Windows path",
            command_id
        ));
    }
    Ok(Some(value.to_string()))
}

fn is_lexical_absolute_windows_path(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/')
    {
        return valid_windows_path_tail(&value[3..]);
    }
    let Some(remainder) = value.strip_prefix("\\\\") else {
        return false;
    };
    let mut parts = remainder.split(['\\', '/']);
    let valid_segment = |segment: &str| {
        !segment.is_empty()
            && !segment
                .chars()
                .any(|ch| matches!(ch, '<' | '>' | ':' | '"' | '|' | '?' | '*'))
    };
    let (Some(server), Some(share)) = (parts.next(), parts.next()) else {
        return false;
    };
    valid_segment(server)
        && valid_segment(share)
        && valid_windows_path_parts(parts.collect::<Vec<_>>().as_slice())
}

fn valid_windows_path_tail(value: &str) -> bool {
    let parts = value.split(['\\', '/']).collect::<Vec<_>>();
    valid_windows_path_parts(&parts)
}

fn valid_windows_path_parts(parts: &[&str]) -> bool {
    parts.iter().enumerate().all(|(index, part)| {
        if part.is_empty() {
            return parts.len() == 1 || index == parts.len() - 1;
        }
        *part != "."
            && *part != ".."
            && !part.ends_with(['.', ' '])
            && !part
                .chars()
                .any(|ch| matches!(ch, '<' | '>' | ':' | '"' | '|' | '?' | '*'))
    })
}

pub(crate) fn validate_quick_command_args(
    args: &[String],
    command_id: &str,
) -> Result<Vec<String>, String> {
    let mut normalized = Vec::with_capacity(args.len());
    for arg in args {
        let arg = arg.trim();
        if arg.is_empty() {
            return Err(format!(
                "quick command '{}' argument must not be empty",
                command_id
            ));
        }
        reject_control_chars(arg, command_id)?;
        if contains_secret_like_arg(arg) {
            return Err(format!(
                "quick command '{}' contains secret-like argument content",
                command_id
            ));
        }
        normalized.push(arg.to_string());
    }
    Ok(normalized)
}

pub(crate) fn validate_quick_command_commands(
    commands: &[String],
    command_id: &str,
) -> Result<Vec<String>, String> {
    let mut normalized = Vec::with_capacity(commands.len());
    for command in commands {
        let command = command.trim();
        if command.is_empty() {
            return Err(format!(
                "quick command '{}' command block must not include empty commands",
                command_id
            ));
        }
        reject_control_chars(command, command_id)?;
        if contains_secret_like_arg(command) {
            return Err(format!(
                "quick command '{}' contains secret-like command content",
                command_id
            ));
        }
        normalized.push(command.to_string());
    }
    if normalized.is_empty() {
        return Err(format!(
            "quick command '{}' command block must include at least one command",
            command_id
        ));
    }
    Ok(normalized)
}

fn legacy_powershell_file_command(target_path: &str, args: &[String]) -> String {
    format!(
        "pwsh.exe -NoLogo -NoProfile -File {}{}",
        quote_command_part(target_path),
        format_inline_args(args)
    )
}

fn legacy_cmd_file_command(target_path: &str, args: &[String]) -> String {
    format!(
        "cmd.exe /C {}{}",
        quote_command_part(target_path),
        format_inline_args(args)
    )
}

fn format_inline_args(args: &[String]) -> String {
    if args.is_empty() {
        String::new()
    } else {
        format!(
            " {}",
            args.iter()
                .map(|arg| quote_command_part(arg))
                .collect::<Vec<_>>()
                .join(" ")
        )
    }
}

fn quote_command_part(value: &str) -> String {
    if value
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-' | ':' | '/' | '\\'))
    {
        value.to_string()
    } else {
        format!("\"{}\"", value.replace('"', "\\\""))
    }
}

fn normalize_optional_absolute_dir(
    value: Option<&str>,
    command_id: &str,
) -> Result<Option<String>, String> {
    let Some(value) = value else {
        return Ok(None);
    };
    let value = value.trim();
    if value.is_empty() {
        return Ok(None);
    }
    if !Path::new(value).is_absolute() {
        return Err(format!(
            "quick command '{}' cwd must be an absolute path when present",
            command_id
        ));
    }
    Ok(Some(value.to_string()))
}

pub(crate) fn is_slug_safe_id(value: &str) -> bool {
    if value.is_empty() {
        return false;
    }
    let bytes = value.as_bytes();
    if !bytes[0].is_ascii_lowercase() && !bytes[0].is_ascii_digit() {
        return false;
    }
    if matches!(bytes.last(), Some(b'-' | b'_')) {
        return false;
    }
    let mut previous_was_separator = false;
    for ch in bytes {
        let is_separator = matches!(*ch, b'-' | b'_');
        let is_allowed = ch.is_ascii_lowercase() || ch.is_ascii_digit() || is_separator;
        if !is_allowed {
            return false;
        }
        if is_separator && previous_was_separator {
            return false;
        }
        previous_was_separator = is_separator;
    }
    true
}

pub(crate) fn is_safe_command_token(value: &str) -> bool {
    if value.is_empty() || value.contains(['\\', '/', ':']) {
        return false;
    }
    value
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-'))
}

fn reject_control_chars(value: &str, command_id: &str) -> Result<(), String> {
    if value.chars().any(|ch| ch.is_control()) {
        return Err(format!(
            "quick command '{}' contains control characters in argument text",
            command_id
        ));
    }
    Ok(())
}

pub(crate) fn contains_secret_like_arg(value: &str) -> bool {
    let lowered = value.to_ascii_lowercase();
    if lowered.contains("bearer ") {
        return true;
    }
    if lowered.starts_with("sk-")
        || lowered.starts_with("ghp_")
        || lowered.starts_with("gho_")
        || lowered.starts_with("github_pat_")
        || lowered.starts_with("xoxb-")
        || lowered.starts_with("akia")
    {
        return true;
    }
    if let Some((left, _)) = lowered.split_once('=') {
        let key = left.trim().trim_start_matches('-');
        if is_secret_key(key) {
            return true;
        }
    }
    if lowered.starts_with("--") {
        let flag = lowered
            .trim_start_matches('-')
            .split_whitespace()
            .next()
            .unwrap_or_default();
        if is_secret_key(flag) {
            return true;
        }
    }
    false
}

fn migrate_settings_value(value: Value) -> Result<ShellSettings, String> {
    let version = value.get("version").and_then(Value::as_u64);
    match version {
        Some(1) => serde_json::from_value(value)
            .map_err(|error| format!("failed to parse shell settings v1: {error}")),
        None | Some(0) => migrate_legacy_settings(value),
        Some(other) => Err(format!("unsupported shell settings version: {other}")),
    }
}

fn migrate_legacy_settings(value: Value) -> Result<ShellSettings, String> {
    let mut settings = ShellSettings::default();
    if let Some(active_workspace_id) = value
        .get("ui")
        .and_then(|ui| ui.get("activeWorkspaceId"))
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
    {
        settings.ui.active_workspace_id = Some(active_workspace_id.to_string());
    }
    Ok(settings)
}

fn reject_secret_setting_keys(value: &Value, path: &[String]) -> Result<(), String> {
    match value {
        Value::Object(map) => {
            for (key, child) in map {
                let mut next_path = path.to_vec();
                next_path.push(key.clone());
                if is_secret_key(key) && !allow_secret_setting_key(&next_path) {
                    return Err(format!(
                        "shell settings must not store secret-like key: {}",
                        next_path.join(".")
                    ));
                }
                reject_secret_setting_keys(child, &next_path)?;
            }
            Ok(())
        }
        Value::Array(items) => {
            for (index, child) in items.iter().enumerate() {
                let mut next_path = path.to_vec();
                next_path.push(index.to_string());
                reject_secret_setting_keys(child, &next_path)?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

fn allow_secret_setting_key(path: &[String]) -> bool {
    matches!(
        path,
        [section, history, entry, transcript, transcript_index, field]
            if section == "quickCommands"
                && history == "history"
                && entry.parse::<usize>().is_ok()
                && transcript == "transcript"
                && transcript_index.parse::<usize>().is_ok()
                && field == "secret"
    )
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

fn backup_corrupt_settings(path: &Path) -> io::Result<PathBuf> {
    let backup = path.with_extension(format!("corrupt-{}.bak", current_epoch_secs()));
    fs::rename(path, &backup)?;
    Ok(backup)
}

fn current_epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::env;

    #[test]
    fn every_non_command_settings_reader_loses_definitions_history_and_transcripts() {
        let mut settings = ShellSettings::default();
        settings.quick_commands.entries.push(QuickCommandEntry {
            id: "private".into(),
            label: "private".into(),
            mode: QuickCommandMode::Direct,
            target_path: "secret-command.exe".into(),
            args: vec![],
            commands: vec![],
            cwd: None,
            artifact_location: None,
            inputs: vec![],
        });
        settings
            .quick_commands
            .history
            .push(QuickCommandRunHistoryEntry {
                run_id: "private-run".into(),
                command_id: "private".into(),
                started_at_epoch_ms: 1,
                started_at_filetime_100ns: 0,
                finished_at_epoch_ms: 2,
                process_id: 1,
                exit_code: None,
                stdout: "private-output".into(),
                stderr: String::new(),
                transcript: vec![QuickCommandTranscriptEntry {
                    kind: "stdout".into(),
                    body: "private-transcript".into(),
                    request_id: None,
                    prompt: None,
                    secret: true,
                    max_length: None,
                    redacted: false,
                    sequence: 1,
                    at_epoch_ms: 1,
                    pending: false,
                }],
                stdout_truncated: false,
                stderr_truncated: false,
                running: false,
            });
        assert_eq!(
            settings_for_caller(settings.clone(), crate::contracts::surfaces::COMMAND_PANEL)
                .quick_commands,
            settings.quick_commands
        );
        for caller in [
            crate::contracts::surfaces::SETTINGS_PANEL,
            crate::contracts::surfaces::TOP_BAR,
            crate::contracts::surfaces::BOTTOM_BAR,
            crate::contracts::surfaces::STACK_POPUP,
        ] {
            let response = settings_for_caller(settings.clone(), caller);
            assert!(
                response.quick_commands.entries.is_empty(),
                "{caller} sees definitions"
            );
            assert!(
                response.quick_commands.history.is_empty(),
                "{caller} sees history/transcripts"
            );
        }
        let bar_wire =
            serde_json::to_string(&ShellBarSettingsResponse(settings_for_caller(settings, "")))
                .unwrap();
        for secret in ["secret-command.exe", "private-output", "private-transcript"] {
            assert!(
                !bar_wire.contains(secret),
                "bar response disclosed {secret}"
            );
        }
    }
    fn test_dir(name: &str) -> PathBuf {
        let dir = env::temp_dir().join(format!(
            "jasonshell-settings-{name}-{}",
            current_epoch_secs()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    // Uses the same owner merge passed by save_settings_panel_for_app; the
    // integration contract pins that command's wiring to this transaction.
    fn panel_transaction(
        path: &Path,
        submitted: ShellSettings,
        configure: impl FnMut(&StandardHotkeySettings) -> Result<(), String>,
        persist: impl FnOnce(&Path, ShellSettings) -> Result<ShellSettings, String>,
    ) -> Result<ShellSettings, String> {
        save_settings_transaction(
            path,
            submitted,
            |mut submitted, previous| {
                submitted.quick_commands = previous.quick_commands.clone();
                submitted
            },
            configure,
            persist,
        )
    }

    #[test]
    fn panel_save_registers_custom_chord_persists_it_and_keeps_private_commands() {
        let path = test_dir("panel-custom-chord").join(SETTINGS_FILE);
        let mut previous = ShellSettings::default();
        previous.quick_commands.entries.push(QuickCommandEntry {
            id: "private".into(),
            label: "private".into(),
            mode: QuickCommandMode::Direct,
            target_path: "private-command.exe".into(),
            args: vec![],
            commands: vec![],
            cwd: None,
            artifact_location: None,
            inputs: vec![],
        });
        save_settings_to_path(&path, previous.clone()).unwrap();
        let mut submitted =
            settings_for_caller(previous.clone(), crate::contracts::surfaces::SETTINGS_PANEL);
        submitted.hotkeys.search = CanonicalHotkeyBinding("control+k".into());
        submitted.ui.enable_diagnostics_export = true;
        let mut registrations = vec![];
        let saved = panel_transaction(
            &path,
            submitted,
            |binding| {
                registrations.push(binding.clone());
                Ok(())
            },
            save_settings_to_path,
        )
        .unwrap();
        assert_eq!(registrations, vec![saved.hotkeys.clone()]);
        assert_eq!(saved.hotkeys.search.0, "Ctrl+K");
        assert!(saved.ui.enable_diagnostics_export);
        assert_eq!(saved.quick_commands, previous.quick_commands);
        assert_eq!(load_settings_from_path(&path).unwrap(), saved);
        let response = settings_for_caller(saved, crate::contracts::surfaces::SETTINGS_PANEL);
        assert!(response.quick_commands.entries.is_empty());
        assert_eq!(response.hotkeys.search.0, "Ctrl+K");
    }

    #[test]
    fn panel_hotkey_reset_registers_and_persists_defaults() {
        let path = test_dir("panel-reset-chord").join(SETTINGS_FILE);
        let mut previous = ShellSettings::default();
        previous.hotkeys.search = CanonicalHotkeyBinding("Ctrl+K".into());
        save_settings_to_path(&path, previous.clone()).unwrap();
        let mut submitted =
            settings_for_caller(previous, crate::contracts::surfaces::SETTINGS_PANEL);
        submitted.hotkeys = StandardHotkeySettings::default();
        let mut registrations = vec![];
        let saved = panel_transaction(
            &path,
            submitted,
            |binding| {
                registrations.push(binding.clone());
                Ok(())
            },
            save_settings_to_path,
        )
        .unwrap();
        assert_eq!(registrations, vec![StandardHotkeySettings::default()]);
        assert_eq!(saved.hotkeys, StandardHotkeySettings::default());
        assert_eq!(
            load_settings_from_path(&path).unwrap().hotkeys,
            saved.hotkeys
        );
    }

    #[test]
    fn occupied_chord_rejects_panel_save_without_touching_disk_or_restoring() {
        let path = test_dir("panel-occupied-chord").join(SETTINGS_FILE);
        let previous = ShellSettings::default();
        save_settings_to_path(&path, previous.clone()).unwrap();
        let before = fs::read(&path).unwrap();
        let mut submitted = previous.clone();
        submitted.hotkeys.search = CanonicalHotkeyBinding("Ctrl+K".into());
        let mut calls = vec![];
        let error = panel_transaction(
            &path,
            submitted,
            |binding| {
                calls.push(binding.clone());
                Err("chord occupied".into())
            },
            |_path, _settings| panic!("registration failure must not write"),
        )
        .unwrap_err();
        assert!(error.contains("chord occupied"));
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].search.0, "Ctrl+K");
        assert_eq!(fs::read(&path).unwrap(), before);
        assert_eq!(load_settings_from_path(&path).unwrap(), previous);
    }

    #[test]
    fn disk_failure_restores_previous_registration_and_settings() {
        let path = test_dir("panel-disk-failure").join(SETTINGS_FILE);
        let previous = ShellSettings::default();
        save_settings_to_path(&path, previous.clone()).unwrap();
        let before = fs::read(&path).unwrap();
        let mut submitted = previous.clone();
        submitted.hotkeys.search = CanonicalHotkeyBinding("Ctrl+K".into());
        let mut calls = vec![];
        let error = panel_transaction(
            &path,
            submitted,
            |binding| {
                calls.push(binding.clone());
                Ok(())
            },
            |_path, _settings| Err("disk full".into()),
        )
        .unwrap_err();
        assert!(error.contains("disk full"));
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0].search.0, "Ctrl+K");
        assert_eq!(calls[1], previous.hotkeys);
        assert_eq!(fs::read(&path).unwrap(), before);
        assert_eq!(load_settings_from_path(&path).unwrap(), previous);
    }

    #[test]
    fn failed_registration_restore_reports_both_disk_and_rollback_errors() {
        let path = test_dir("panel-rollback-failure").join(SETTINGS_FILE);
        save_settings_to_path(&path, ShellSettings::default()).unwrap();
        let mut submitted = ShellSettings::default();
        submitted.hotkeys.search = CanonicalHotkeyBinding("Ctrl+K".into());
        let mut calls = 0;
        let error = panel_transaction(
            &path,
            submitted,
            |_| {
                calls += 1;
                if calls == 2 {
                    Err("restore occupied".into())
                } else {
                    Ok(())
                }
            },
            |_path, _settings| Err("disk full".into()),
        )
        .unwrap_err();
        assert_eq!(calls, 2);
        assert!(error.contains("disk full") && error.contains("restore occupied"));
        assert_eq!(
            load_settings_from_path(&path).unwrap(),
            ShellSettings::default()
        );
    }

    #[test]
    fn loads_default_settings_when_file_is_missing() {
        let path = test_dir("missing").join(SETTINGS_FILE);

        assert_eq!(
            load_settings_from_path(&path).unwrap(),
            ShellSettings::default()
        );
    }

    #[test]
    fn saves_and_loads_versioned_settings() {
        let path = test_dir("roundtrip").join(SETTINGS_FILE);
        let mut settings = ShellSettings::default();
        settings.ui.enable_diagnostics_export = true;

        save_settings_to_path(&path, settings.clone()).unwrap();

        assert_eq!(load_settings_from_path(&path).unwrap(), settings);
    }

    #[test]
    fn migrates_unversioned_settings_to_v1_defaults() {
        let path = test_dir("legacy").join(SETTINGS_FILE);
        fs::write(
            &path,
            json!({ "ui": { "activeWorkspaceId": "workspace-a" } }).to_string(),
        )
        .unwrap();

        let settings = load_settings_from_path(&path).unwrap();

        assert_eq!(settings.version, SETTINGS_VERSION);
        assert_eq!(
            settings.ui.active_workspace_id.as_deref(),
            Some("workspace-a")
        );
        assert!(settings.workspaces.is_empty());
        assert!(settings.task_history.is_empty());
        assert!(settings.quick_commands.entries.is_empty());
        assert_eq!(settings.ui.search_mode, SearchMode::CenteredHotkey);
        assert_eq!(settings.search, SearchSettings::default());
        assert_eq!(settings.stack_browser, StackBrowserSettings::default());
    }

    #[test]
    fn default_settings_include_search_settings_without_bumping_v1() {
        let value = serde_json::to_value(ShellSettings::default()).unwrap();

        assert_eq!(value["version"], SETTINGS_VERSION);
        assert_eq!(value["ui"]["searchMode"], "centeredHotkey");
        assert_eq!(value["ui"]["lockTopBarHeight"], true);
        assert_eq!(value["ui"]["lockBottomBarHeight"], true);
        assert_eq!(value["ui"]["topBarHeightLogical"], 23.4);
        assert_eq!(value["ui"]["bottomBarHeightLogical"], 32.4);
        assert_eq!(value["search"]["resultLimit"], 50);
        assert_eq!(value["search"]["everything"]["enabled"], true);
        assert_eq!(value["search"]["everything"]["installMode"], "ask");
        assert_eq!(value["search"]["everything"]["sdkSource"], "system");
        assert_eq!(value["search"]["everything"]["contentSearchEnabled"], false);
        assert_eq!(value["stackBrowser"]["terminalProfile"], "windowsTerminal");
        assert!(value.get("terminal").is_none());
        assert_eq!(
            value["quickCommands"]["orderVersion"],
            QUICK_COMMAND_ORDER_VERSION
        );
        assert_eq!(value["quickCommands"]["entries"], json!([]));
        assert!(value.get("quickIcons").is_none());
    }

    fn hotkeys(search: &str, terminal: &str, stack_browser: &str) -> StandardHotkeySettings {
        StandardHotkeySettings {
            search: CanonicalHotkeyBinding(search.to_string()),
            terminal: CanonicalHotkeyBinding(terminal.to_string()),
            stack_browser: CanonicalHotkeyBinding(stack_browser.to_string()),
            speech_transcription: default_speech_transcription_hotkey(),
            snipping: default_snipping_hotkey(),
            process_manager: default_process_manager_hotkey(),
            settings: default_settings_hotkey(),
            quick_commands: default_quick_commands_hotkey(),
        }
    }

    #[test]
    fn standard_hotkey_defaults_match_native_only_actions() {
        let defaults = StandardHotkeySettings::default();

        assert_eq!(defaults.search.0, "Ctrl+Space");
        assert_eq!(defaults.terminal.0, "Alt+Backquote");
        assert_eq!(defaults.stack_browser.0, "Alt+1");
        assert_eq!(defaults.speech_transcription.0, "Ctrl+D");
        assert_eq!(defaults.snipping.0, "Alt+S");
    }

    #[test]
    fn legacy_standard_hotkeys_default_speech_and_reject_speech_conflicts() {
        let legacy =
            json!({"search": "Ctrl+Space", "terminal": "Alt+Backquote", "stackBrowser": "Alt+1"});
        let parsed: StandardHotkeySettings = serde_json::from_value(legacy).unwrap();
        assert_eq!(parsed.speech_transcription.0, "Ctrl+D");
        assert_eq!(
            serde_json::to_value(&parsed).unwrap()["speechTranscription"],
            "Ctrl+D"
        );
        let mut duplicate = parsed;
        duplicate.speech_transcription = CanonicalHotkeyBinding("ctrl+space".into());
        assert!(validate_standard_hotkey_settings(duplicate).is_err());
    }

    #[test]
    fn canonicalizes_hotkey_bindings_before_persisting() {
        let path = test_dir("hotkey-canonical").join(SETTINGS_FILE);
        let mut settings = ShellSettings::default();
        settings.hotkeys = hotkeys(" control + space ", " alt + ` ", " alt + a ");

        let saved = save_settings_to_path(&path, settings).unwrap();
        let persisted: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();

        assert_eq!(saved.hotkeys.search.0, "Ctrl+Space");
        assert_eq!(saved.hotkeys.terminal.0, "Alt+Backquote");
        assert_eq!(saved.hotkeys.stack_browser.0, "Alt+A");
        assert_eq!(persisted["hotkeys"]["search"], json!("Ctrl+Space"));
        assert_eq!(persisted["hotkeys"]["terminal"], json!("Alt+Backquote"));
        assert_eq!(persisted["hotkeys"]["stackBrowser"], json!("Alt+A"));
    }

    #[test]
    fn rejects_unsafe_hotkey_bindings_before_persisting() {
        let cases = [
            ("", "hotkey binding must not be empty"),
            ("Ctrl+Spa\nce", "hotkey binding contains control characters"),
            ("Shift+Space", "unknown hotkey modifier"),
            ("Space", "hotkey binding must include a modifier"),
            ("Ctrl+Escape", "unknown hotkey key"),
            ("Ctrl+Alt+1", "Ctrl+Alt hotkeys conflict with AltGr"),
            ("Ctrl+F1", "unknown hotkey key"),
            ("Alt+ForwardSlash", "unknown hotkey key"),
            (
                "Ctrl+Space++++++++++++++++++++++++++++++++",
                "hotkey binding is too long",
            ),
        ];

        for (binding, expected_error) in cases {
            let mut settings = ShellSettings::default();
            settings.hotkeys.search = CanonicalHotkeyBinding(binding.to_string());

            let error = validate_settings(settings).unwrap_err();

            assert!(
                error.contains(expected_error),
                "{binding:?} returned {error:?}, expected {expected_error:?}"
            );
        }
    }

    #[test]
    fn rejects_duplicate_standard_hotkeys() {
        let mut settings = ShellSettings::default();
        settings.hotkeys = hotkeys("ctrl+space", "Alt+Backquote", "CONTROL+SPACE");

        let error = validate_settings(settings).unwrap_err();

        assert!(error.contains("standard hotkey bindings must be unique"));
    }

    #[test]
    fn clamps_search_result_limits_and_forces_content_search_off() {
        let mut settings = ShellSettings::default();
        settings.search.result_limit = 10_000;
        settings.search.everything.max_results = 10_000;
        settings.search.everything.content_search_enabled = true;

        let settings = validate_settings(settings).unwrap();

        assert_eq!(settings.search.result_limit, 100);
        assert_eq!(settings.search.everything.max_results, 200);
        assert!(!settings.search.everything.content_search_enabled);
    }

    #[test]
    fn clamps_shell_bar_heights_while_locks_default_on() {
        let mut settings = ShellSettings::default();
        settings.ui.lock_top_bar_height = false;
        settings.ui.lock_bottom_bar_height = false;
        settings.ui.top_bar_height_logical = 500.0;
        settings.ui.bottom_bar_height_logical = f64::NAN;

        let settings = validate_settings(settings).unwrap();

        assert_eq!(settings.ui.lock_top_bar_height, false);
        assert_eq!(settings.ui.lock_bottom_bar_height, false);
        assert_eq!(settings.ui.top_bar_height_logical, 120.0);
        assert_eq!(settings.ui.bottom_bar_height_logical, 24.0);
    }

    #[test]
    fn shell_bar_height_save_preserves_unrelated_settings() {
        let path = test_dir("height-merge").join(SETTINGS_FILE);
        let mut settings = ShellSettings::default();
        settings.ui.lock_top_bar_height = false;
        settings.ui.lock_bottom_bar_height = false;
        settings.ui.search_mode = SearchMode::TopRight;
        settings.ui.top_bar_height_logical = 44.0;
        settings.ui.bottom_bar_height_logical = 55.0;
        settings.search.result_limit = 77;
        save_settings_to_path(&path, settings).unwrap();

        let saved = save_shell_bar_height_to_path(
            &path,
            SaveShellBarHeightRequest {
                edge: crate::appbar::ShellBarResizeEdge::Bottom,
                height_logical: 66.0,
            },
        )
        .unwrap();

        assert_eq!(saved.ui.top_bar_height_logical, 44.0);
        assert_eq!(saved.ui.bottom_bar_height_logical, 66.0);
        assert_eq!(saved.ui.search_mode, SearchMode::TopRight);
        assert_eq!(saved.search.result_limit, 77);
        assert_eq!(load_settings_from_path(&path).unwrap(), saved);
    }

    #[test]
    fn shell_bar_lock_save_preserves_current_heights() {
        let path = test_dir("lock-merge").join(SETTINGS_FILE);
        let mut settings = ShellSettings::default();
        settings.ui.lock_top_bar_height = false;
        settings.ui.lock_bottom_bar_height = false;
        settings.ui.top_bar_height_logical = 44.0;
        settings.ui.bottom_bar_height_logical = 55.0;
        save_settings_to_path(&path, settings).unwrap();

        let saved = save_shell_bar_lock_to_path(
            &path,
            SaveShellBarLockRequest {
                edge: crate::appbar::ShellBarResizeEdge::Top,
                locked: true,
            },
        )
        .unwrap();

        assert_eq!(saved.ui.lock_top_bar_height, true);
        assert_eq!(saved.ui.lock_bottom_bar_height, false);
        assert_eq!(saved.ui.top_bar_height_logical, 44.0);
        assert_eq!(saved.ui.bottom_bar_height_logical, 55.0);
        assert_eq!(load_settings_from_path(&path).unwrap(), saved);
    }

    #[test]
    fn partial_nested_search_settings_default_missing_fields() {
        let path = test_dir("partial-search").join(SETTINGS_FILE);
        fs::write(
            &path,
            json!({
                "schema": SETTINGS_SCHEMA,
                "version": SETTINGS_VERSION,
                "ui": { "activeWorkspaceId": null, "enableDiagnosticsExport": false },
                "search": { "everything": { "enabled": false } },
                "workspaces": [],
                "taskHistory": []
            })
            .to_string(),
        )
        .unwrap();

        let settings = load_settings_from_path(&path).unwrap();

        assert_eq!(settings.search.result_limit, 50);
        assert!(!settings.search.everything.enabled);
        assert_eq!(settings.search.everything.max_results, 100);
        assert!(settings.search.everything.full_path_search);
    }

    #[test]
    fn backs_up_corrupt_settings_and_recovers_defaults() {
        let dir = test_dir("corrupt");
        let path = dir.join(SETTINGS_FILE);
        fs::write(&path, b"not-json").unwrap();

        let settings = load_settings_from_path(&path).unwrap();

        assert_eq!(settings, ShellSettings::default());
        assert!(!path.exists());
        assert!(fs::read_dir(&dir)
            .unwrap()
            .filter_map(Result::ok)
            .any(|entry| entry.file_name().to_string_lossy().contains("corrupt")));
    }

    #[test]
    fn rejects_secret_like_settings_keys() {
        let value = json!({ "workspaces": [{ "apiToken": "abc" }] });

        let error = reject_secret_setting_keys(&value, &[]).unwrap_err();

        assert!(error.contains("workspaces.0.apiToken"));
    }

    #[test]
    fn allows_quick_command_transcript_secret_field() {
        let value = json!({
            "schema": "jasonshell.settings",
            "version": 1,
            "quickCommands": {
                "history": [{
                    "runId": "run-1",
                    "commandId": "cmd",
                    "startedAtEpochMs": 1,
                    "startedAtFiletime100ns": 2,
                    "finishedAtEpochMs": 3,
                    "processId": 4,
                    "exitCode": null,
                    "stdout": "",
                    "stderr": "",
                    "transcript": [{"kind":"text","body":"x","requestId":null,"prompt":null,"secret":true}],
                    "stdoutTruncated": false,
                    "stderrTruncated": false,
                    "running": false
                }]
            }
        });

        let settings: ShellSettings = serde_json::from_value(value).unwrap();
        assert!(settings.quick_commands.history[0].transcript[0].secret);
    }

    #[test]
    fn validates_quick_command_entries_and_rejects_secret_like_args() {
        let mut settings = ShellSettings::default();
        settings.quick_commands.entries = vec![QuickCommandEntry {
            id: "git-status".to_string(),
            label: "Git Status".to_string(),
            mode: QuickCommandMode::Direct,
            target_path: "git.exe".to_string(),
            args: vec!["status".to_string()],
            commands: Vec::new(),
            cwd: Some("C:\\dev\\jasonshell".to_string()),
            artifact_location: Some("C:\\dev\\jasonshell\\target".to_string()),
            inputs: vec![],
        }];

        let validated = validate_settings(settings).unwrap();
        assert_eq!(validated.quick_commands.entries.len(), 1);
        assert_eq!(validated.quick_commands.entries[0].id, "git-status");
        assert_eq!(
            validated.quick_commands.entries[0]
                .artifact_location
                .as_deref(),
            Some("C:\\dev\\jasonshell\\target")
        );

        let mut invalid = ShellSettings::default();
        invalid.quick_commands.entries = vec![QuickCommandEntry {
            id: "secret".to_string(),
            label: "Bad".to_string(),
            mode: QuickCommandMode::Direct,
            target_path: "git.exe".to_string(),
            args: vec!["--token".to_string(), "abc".to_string()],
            commands: Vec::new(),
            cwd: None,
            artifact_location: None,
            inputs: vec![],
        }];
        assert!(validate_settings(invalid)
            .unwrap_err()
            .contains("secret-like"));
    }

    #[test]
    fn quick_command_artifact_location_defaults_and_lexical_windows_validation_match_contract() {
        let legacy: QuickCommandEntry = serde_json::from_value(json!({
            "id": "legacy", "label": "Legacy", "mode": "direct", "targetPath": "git.exe",
            "args": [], "commands": [], "cwd": null
        }))
        .unwrap();
        assert_eq!(legacy.artifact_location, None);

        for value in ["C:\\artifacts", "C:/artifacts", "\\\\server\\share\\drop"] {
            assert_eq!(
                normalize_optional_absolute_windows_path(Some(value), "test")
                    .unwrap()
                    .as_deref(),
                Some(value)
            );
        }
        for value in [
            "relative\\drop",
            "C:drop",
            "\\root-relative",
            "C:\\bad\npath",
            "C:\\bad\u{0085}path",
            "C:\\bad<name",
            "C:\\bad\\\\path",
            "\\\\server",
        ] {
            assert!(
                normalize_optional_absolute_windows_path(Some(value), "test").is_err(),
                "accepted {value:?}"
            );
        }
    }

    #[test]
    fn validates_quick_command_unique_ids_and_command_blocks() {
        let mut settings = ShellSettings::default();
        settings.quick_commands.entries = vec![
            QuickCommandEntry {
                id: "dup".to_string(),
                label: "One".to_string(),
                mode: QuickCommandMode::Direct,
                target_path: "git.exe".to_string(),
                args: vec!["status".to_string()],
                commands: Vec::new(),
                cwd: None,
                artifact_location: None,
                inputs: vec![],
            },
            QuickCommandEntry {
                id: "dup".to_string(),
                label: "Two".to_string(),
                mode: QuickCommandMode::Direct,
                target_path: "git.exe".to_string(),
                args: vec!["status".to_string()],
                commands: Vec::new(),
                cwd: None,
                artifact_location: None,
                inputs: vec![],
            },
        ];
        assert!(validate_settings(settings).unwrap_err().contains("unique"));

        let mut block = ShellSettings::default();
        block.quick_commands.entries = vec![QuickCommandEntry {
            id: "block".to_string(),
            label: "Block".to_string(),
            mode: QuickCommandMode::CommandBlock,
            target_path: String::new(),
            args: Vec::new(),
            commands: vec![
                "cd C:\\dev\\jasonshell".to_string(),
                "python app.py".to_string(),
            ],
            cwd: None,
            artifact_location: None,
            inputs: vec![],
        }];
        let validated = validate_settings(block).unwrap();
        assert_eq!(
            validated.quick_commands.entries[0].commands,
            vec!["cd C:\\dev\\jasonshell", "python app.py"]
        );
    }

    #[test]
    fn generic_settings_save_preserves_legacy_quick_command_order_and_history() {
        let path = test_dir("quick-command-order").join(SETTINGS_FILE);
        let mut settings = ShellSettings::default();
        settings.quick_commands.order_version = 0;
        settings.quick_commands.entries = vec![
            QuickCommandEntry {
                id: "second".to_string(),
                label: "Second".to_string(),
                mode: QuickCommandMode::Direct,
                target_path: "git.exe".to_string(),
                args: vec!["status".to_string()],
                commands: Vec::new(),
                cwd: None,
                artifact_location: None,
                inputs: vec![],
            },
            QuickCommandEntry {
                id: "first".to_string(),
                label: "First".to_string(),
                mode: QuickCommandMode::Direct,
                target_path: "git.exe".to_string(),
                args: vec!["log".to_string()],
                commands: Vec::new(),
                cwd: None,
                artifact_location: Some("\\\\server\\share\\artifacts".to_string()),
                inputs: vec![],
            },
        ];
        settings.quick_commands.history = vec![QuickCommandRunHistoryEntry {
            run_id: "run-1".to_string(),
            command_id: "second".to_string(),
            started_at_epoch_ms: 1,
            started_at_filetime_100ns: 0,
            finished_at_epoch_ms: 2,
            process_id: 3,
            exit_code: Some(0),
            stdout: "out".to_string(),
            stderr: String::new(),
            transcript: Vec::new(),
            stdout_truncated: false,
            stderr_truncated: false,
            running: false,
        }];

        let mut legacy_value = serde_json::to_value(&settings).unwrap();
        legacy_value["quickCommands"]["orderVersion"] = json!(0);
        fs::write(&path, serde_json::to_vec(&legacy_value).unwrap()).unwrap();

        let loaded = load_settings_from_path(&path).unwrap();
        assert_eq!(loaded.quick_commands.order_version, 0);
        assert_eq!(
            loaded
                .quick_commands
                .entries
                .iter()
                .map(|entry| entry.id.as_str())
                .collect::<Vec<_>>(),
            vec!["second", "first"]
        );
        assert_eq!(loaded.quick_commands.history[0].run_id, "run-1");

        let mut loaded = loaded;
        loaded.ui.enable_diagnostics_export = true;
        let saved = save_settings_to_path(&path, loaded).unwrap();
        assert_eq!(saved.quick_commands.order_version, 0);
        assert!(saved.ui.enable_diagnostics_export);
        assert_eq!(saved.quick_commands.entries[0].id, "second");
        assert_eq!(saved.quick_commands.entries[1].id, "first");
        assert_eq!(
            saved.quick_commands.entries[1].artifact_location.as_deref(),
            Some("\\\\server\\share\\artifacts")
        );
        assert_eq!(saved.quick_commands.history[0].run_id, "run-1");

        let persisted: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(persisted["quickCommands"]["orderVersion"], json!(0));
        assert_eq!(
            persisted["quickCommands"]["entries"][0]["id"],
            json!("second")
        );
        assert_eq!(
            persisted["quickCommands"]["entries"][1]["id"],
            json!("first")
        );
        assert_eq!(
            persisted["quickCommands"]["entries"][1]["artifactLocation"],
            json!("\\\\server\\share\\artifacts")
        );
        assert_eq!(
            persisted["quickCommands"]["history"][0]["runId"],
            json!("run-1")
        );
    }

    #[test]
    fn run_history_filetime_is_persisted_as_a_number() {
        let entry: QuickCommandRunHistoryEntry = serde_json::from_value(json!({
            "commandId": "c", "startedAtEpochMs": 1,
            "startedAtFiletime100ns": 133_000_000_000_000_001_u64,
            "finishedAtEpochMs": 2, "processId": 3, "exitCode": 0, "stdout": "", "stderr": "",
            "stdoutTruncated": false, "stderrTruncated": false
        }))
        .expect("legacy on-disk entry");
        let saved = serde_json::to_value(&entry).expect("serialize");
        assert_eq!(
            saved["startedAtFiletime100ns"].as_u64(),
            Some(133_000_000_000_000_001)
        );
    }

    #[test]
    fn quick_command_specific_update_promotes_legacy_order_version() {
        let path = test_dir("quick-command-specific-save").join(SETTINGS_FILE);
        let mut settings = ShellSettings::default();
        settings.quick_commands.order_version = 0;
        settings.quick_commands.entries = vec![QuickCommandEntry {
            id: "legacy".to_string(),
            label: "Legacy".to_string(),
            mode: QuickCommandMode::Direct,
            target_path: "git.exe".to_string(),
            args: vec!["status".to_string()],
            commands: Vec::new(),
            cwd: None,
            artifact_location: None,
            inputs: vec![],
        }];
        settings.quick_commands.history = vec![QuickCommandRunHistoryEntry {
            run_id: "run-legacy".to_string(),
            command_id: "legacy".to_string(),
            started_at_epoch_ms: 1,
            started_at_filetime_100ns: 0,
            finished_at_epoch_ms: 2,
            process_id: 3,
            exit_code: Some(0),
            stdout: "out".to_string(),
            stderr: String::new(),
            transcript: Vec::new(),
            stdout_truncated: false,
            stderr_truncated: false,
            running: false,
        }];
        save_settings_to_path(&path, settings).unwrap();

        let previous_history = load_settings_from_path(&path)
            .unwrap()
            .quick_commands
            .history;
        let saved = update_settings_to_path(&path, |settings| {
            settings.quick_commands.entries[0].label = "Updated".to_string();
            settings.quick_commands.list_width = 240;
        })
        .unwrap();

        assert_eq!(
            saved.quick_commands.order_version,
            QUICK_COMMAND_ORDER_VERSION
        );
        assert_eq!(saved.quick_commands.history, previous_history);
    }

    fn store_fixture(name: &str) -> (SettingsStore, PathBuf) {
        (SettingsStore::default(), test_dir(name).join(SETTINGS_FILE))
    }

    #[test]
    fn stale_load_never_overwrites_a_newer_writer_entry() {
        let (store, path) = store_fixture("cache-interleave");
        let mut v1 = ShellSettings::default();
        v1.search.result_limit = 11;
        save_settings_to_path(&path, v1).unwrap();
        // The writer (the production `locked_write_at`) lands between the loader's
        // read and its publish step.
        let loaded = store
            .load_fresh_inner(&path, || {
                locked_write_at(
                    &path,
                    |path| {
                        update_settings_to_path(path, |settings| {
                            settings.search.result_limit = 22;
                            settings.ui.top_bar_height_logical = 48.0;
                        })
                    },
                    |path, saved| store.note_persisted(path, saved),
                )
                .unwrap();
            })
            .unwrap();
        // The loader's own caller sees what it read, but the cache holds the writer's value.
        assert_eq!(loaded.search.result_limit, 11);
        assert_eq!(store.cached().unwrap().search.result_limit, 22);
        assert_eq!(store.load_fresh(&path).unwrap().search.result_limit, 22);
    }

    #[test]
    fn locked_write_notes_the_cache_while_the_write_lock_is_still_held() {
        let (store, path) = store_fixture("cache-note-under-lock");
        save_settings_to_path(&path, ShellSettings::default()).unwrap();
        let held_at_note = std::cell::Cell::new(false);
        let saved = locked_write_at(
            &path,
            |path| {
                update_settings_to_path(path, |settings| {
                    settings.search.result_limit = 31;
                })
            },
            |path, saved| {
                held_at_note.set(SETTINGS_WRITE_LOCK.try_lock().is_err());
                store.note_persisted(path, saved);
            },
        )
        .unwrap();
        assert!(
            held_at_note.get(),
            "note must happen inside the write guard"
        );
        assert_eq!(*store.cached().unwrap(), saved);
        // A failing body notes nothing and still releases the lock.
        let failed = locked_write_at(
            &path,
            |_| Err("disk full".to_string()),
            |_, _| panic!("failed writes must not touch the cache"),
        );
        assert!(failed.is_err());
        // The lock was released (blocks forever if the failed write leaked it).
        drop(SETTINGS_WRITE_LOCK.lock().unwrap());
    }

    #[test]
    fn load_does_not_publish_when_the_file_changed_during_the_read() {
        let (store, path) = store_fixture("cache-external-during-read");
        let mut v1 = ShellSettings::default();
        v1.search.result_limit = 5;
        save_settings_to_path(&path, v1.clone()).unwrap();
        store
            .load_fresh_inner(&path, || {
                // External editor rewrites the file (different length) mid-load.
                let mut external = v1.clone();
                external.search.result_limit = 99;
                external.workspaces = Vec::new();
                external.ui.search_mode = SearchMode::TopRight;
                save_settings_to_path(&path, external).unwrap();
            })
            .unwrap();
        assert!(
            store.cached().is_none(),
            "a read that raced a file change must not be cached"
        );
        assert_eq!(store.load_fresh(&path).unwrap().search.result_limit, 99);
        assert_eq!(store.cached().unwrap().search.result_limit, 99);
    }

    #[test]
    fn external_edit_is_picked_up_by_the_next_fresh_load() {
        let (store, path) = store_fixture("cache-external");
        let mut v1 = ShellSettings::default();
        v1.search.result_limit = 7;
        save_settings_to_path(&path, v1).unwrap();
        let first = store.load_fresh(&path).unwrap();
        let again = store.load_fresh(&path).unwrap();
        assert!(Arc::ptr_eq(&first, &again), "unchanged file is a cache hit");
        let mut raw: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        raw["search"]["resultLimit"] = serde_json::json!(33);
        raw["padding"] = serde_json::json!("changes the file length");
        fs::write(&path, serde_json::to_vec_pretty(&raw).unwrap()).unwrap();
        assert_eq!(store.load_fresh(&path).unwrap().search.result_limit, 33);
    }

    #[test]
    fn malformed_file_is_backed_up_and_the_cache_stays_coherent() {
        let (store, path) = store_fixture("cache-malformed");
        save_settings_to_path(&path, ShellSettings::default()).unwrap();
        store.load_fresh(&path).unwrap();
        fs::write(&path, b"{ not json").unwrap();
        let loaded = store.load_fresh(&path).unwrap();
        assert_eq!(*loaded, ShellSettings::default());
        assert!(!path.exists(), "the malformed file was moved to a backup");
        let backups = fs::read_dir(path.parent().unwrap())
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name() != SETTINGS_FILE)
            .count();
        assert!(backups >= 1, "a backup of the malformed file exists");
        // The cache must not keep serving the pre-corruption entry.
        let after = store.load_fresh(&path).unwrap();
        assert_eq!(*after, ShellSettings::default());
        let mut changed = ShellSettings::default();
        changed.search.result_limit = 44;
        let _guard = SETTINGS_WRITE_LOCK.lock().unwrap();
        let saved = save_settings_to_path(&path, changed).unwrap();
        store.note_persisted(&path, &saved);
        drop(_guard);
        assert_eq!(store.load_fresh(&path).unwrap().search.result_limit, 44);
    }

    #[test]
    fn missing_hotkey_provenance_survives_cached_loads_and_updates() {
        let (store, path) = store_fixture("cache-missing-hotkeys");
        let mut value = serde_json::to_value(ShellSettings::default()).unwrap();
        let hotkeys = value["hotkeys"].as_object_mut().unwrap();
        hotkeys.remove("snipping");
        hotkeys.remove("quickCommands");
        fs::write(&path, serde_json::to_vec_pretty(&value).unwrap()).unwrap();
        // Cached and fresh loads both serve the defaulted bindings.
        let cached = store.load_fresh(&path).unwrap();
        assert_eq!(
            cached.hotkeys.snipping,
            ShellSettings::default().hotkeys.snipping
        );
        // A write that goes through the cache path keeps the keys omitted on disk.
        let saved = {
            let _guard = SETTINGS_WRITE_LOCK.lock().unwrap();
            let saved = update_settings_to_path(&path, |settings| {
                settings.search.result_limit = 12;
            })
            .unwrap();
            store.note_persisted(&path, &saved);
            saved
        };
        let on_disk: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert!(on_disk["hotkeys"].get("snipping").is_none());
        assert!(on_disk["hotkeys"].get("quickCommands").is_none());
        assert_eq!(store.load_fresh(&path).unwrap().search.result_limit, 12);
        assert_eq!(*store.cached().unwrap(), saved);
    }

    #[test]
    fn hotkey_transaction_records_the_cache_inside_the_write_lock() {
        let (store, path) = store_fixture("cache-hotkey-transaction");
        save_settings_to_path(&path, ShellSettings::default()).unwrap();
        store.load_fresh(&path).unwrap();
        let mut hotkeys = ShellSettings::default().hotkeys;
        hotkeys.search = CanonicalHotkeyBinding("Alt+K".into());
        let lock_was_held = std::cell::Cell::new(false);
        let saved = save_hotkey_settings_transaction(
            &path,
            hotkeys,
            Vec::new(),
            |_, _| Ok(()),
            |path, settings| {
                let saved = persist_settings_to_path(path, settings, MissingHotkeys::default())?;
                store.note_persisted(path, &saved);
                lock_was_held.set(SETTINGS_WRITE_LOCK.try_lock().is_err());
                Ok(saved)
            },
            |_| Ok(()),
        )
        .unwrap();
        assert!(lock_was_held.get(), "cache is noted under the write lock");
        let cached = store.cached().unwrap();
        assert_eq!(*cached, saved);
        assert!(Arc::ptr_eq(&cached, &store.load_fresh(&path).unwrap()));
    }

    #[test]
    fn concurrent_writers_and_loaders_end_with_a_coherent_cache() {
        let (store, path) = store_fixture("cache-concurrent");
        save_settings_to_path(&path, ShellSettings::default()).unwrap();
        let store = Arc::new(store);
        let mut handles = Vec::new();
        for writer in 0..4u32 {
            let (store, path) = (store.clone(), path.clone());
            handles.push(std::thread::spawn(move || {
                for step in 0..15u32 {
                    let _guard = SETTINGS_WRITE_LOCK.lock().unwrap();
                    let saved = update_settings_to_path(&path, |settings| {
                        settings.search.result_limit = 1 + (writer * 20 + step) as usize;
                    })
                    .unwrap();
                    store.note_persisted(&path, &saved);
                }
            }));
        }
        for _ in 0..2 {
            let (store, path) = (store.clone(), path.clone());
            handles.push(std::thread::spawn(move || {
                for _ in 0..60 {
                    let _ = store.load_fresh(&path).unwrap();
                }
            }));
        }
        for handle in handles {
            handle.join().unwrap();
        }
        let on_disk = load_settings_from_path(&path).unwrap();
        assert_eq!(*store.load_fresh(&path).unwrap(), on_disk);
        assert_eq!(*store.cached().unwrap(), on_disk);
    }

    #[test]
    fn rejects_unknown_quick_command_order_version() {
        let mut settings = ShellSettings::default();
        settings.quick_commands.order_version = QUICK_COMMAND_ORDER_VERSION + 1;

        let error = validate_settings(settings).unwrap_err();

        assert!(error.contains("unsupported quick command order version"));
    }
}
#[cfg(test)]
#[path = "settings_search_tier3_tests.rs"]
mod search_tier3_tests;
#[cfg(all(test, windows))]
#[path = "../tests/fixtures/graceful_exit_settings_probe.rs"]
pub(crate) mod shutdown_test_probe;

#[cfg(test)]
#[path = "settings_automation_tier3_tests.rs"]
mod automation_tier3_tests;

#[cfg(test)]
#[path = "settings_atomic_tests.rs"]
mod atomic_tests;

/// Settings "Preview": plays one bundled chime. Best effort: playback runs on its own thread so a slow
/// or missing audio device never blocks the IPC reply or the UI.
#[tauri::command]
#[specta::specta]
pub async fn preview_completion_sound(window: WebviewWindow, sound: String) -> Result<(), String> {
    crate::ipc::policy::authorize(&window, "preview_completion_sound")?;
    let resource = crate::completion_sound::validate_preview_sound(&sound)?;
    let app = window.app_handle().clone();
    if crate::graceful_exit::is_exit_accepted(&app) {
        return Err("JasonShell is closing".to_string());
    }
    crate::ipc::blocking::run_blocking("preview_completion_sound", move || {
        let path = app
            .path()
            .resolve(resource, tauri::path::BaseDirectory::Resource)
            .map_err(|error| format!("Completion sound is unavailable: {error}"))?;
        std::thread::Builder::new()
            .name("jasonshell-completion-sound-preview".into())
            .spawn(move || {
                use std::os::windows::ffi::OsStrExt;
                use windows::{
                    core::PCWSTR,
                    Win32::Media::Audio::{PlaySoundW, SND_FILENAME, SND_NODEFAULT, SND_SYNC},
                };
                let path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
                // SAFETY: the terminated filename buffer stays valid for synchronous playback.
                let _ = unsafe {
                    PlaySoundW(
                        PCWSTR(path.as_ptr()),
                        None,
                        SND_SYNC | SND_FILENAME | SND_NODEFAULT,
                    )
                };
            })
            .map_err(|error| format!("Could not start preview playback: {error}"))?;
        Ok(())
    })
    .await
}

#[cfg(test)]
#[path = "settings_completion_sound_tests.rs"]
mod completion_sound_tests;
