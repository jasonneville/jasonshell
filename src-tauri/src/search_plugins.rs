//! Declarative search plugins: JSON manifests in `%LOCALAPPDATA%\JasonShell\search-plugins\*.json`.
//!
//! A manifest is data and nothing else: no code is loaded and nothing runs. Each entry opens an
//! http(s) URL, opens an existing local file or folder (no arguments), or runs an existing saved Quick
//! Command by id. Parsing is strict (unknown fields anywhere are refused), size-capped and total:
//! every rule below is enforced at parse time, and the only checks left for activation are the ones
//! that depend on the machine (the path exists, the Quick Command is saved).

use crate::search::providers::web::{validate_search_open_url, MAX_OPEN_URL_CHARS};
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashSet;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime};

pub(crate) const MAX_MANIFEST_BYTES: usize = 64 * 1024;
pub(crate) const MAX_ENTRIES_PER_MANIFEST: usize = 100;
pub(crate) const MAX_MANIFESTS: usize = 32;
pub(crate) const MAX_ENABLED_PLUGINS: usize = 64;
const MAX_ID_CHARS: usize = 64;
const MAX_TITLE_CHARS: usize = 80;
const MAX_DESCRIPTION_CHARS: usize = 200;
const MAX_KEYWORDS: usize = 8;
const MAX_KEYWORD_CHARS: usize = 32;
const MAX_PATH_CHARS: usize = 260;
const PLACEHOLDER: &str = "{query}";
/// How long a directory check stands before the next search looks at the disk again.
const RESCAN_INTERVAL: std::time::Duration = std::time::Duration::from_secs(1);

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PluginAction {
    /// Validated http(s) URL; a template keeps the literal `{query}`.
    OpenUrl(String),
    /// Absolute drive path, no UNC, device or relative form.
    OpenPath(String),
    RunQuickCommand(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PluginEntry {
    pub id: String,
    pub title: String,
    pub keywords: Vec<String>,
    /// Template trigger word; `None` for static entries.
    pub keyword: Option<String>,
    pub is_template: bool,
    pub action: PluginAction,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PluginManifest {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub entries: Vec<PluginEntry>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ManifestError {
    TooLarge,
    InvalidJson,
    UnsupportedVersion(u32),
    UnknownField,
    MissingField,
    InvalidId,
    DuplicateEntryId(String),
    DuplicatePluginId,
    TooManyEntries,
    InvalidUrl,
    InvalidPath,
    InvalidCommandId,
    InvalidKeyword,
    TemplateWithoutPlaceholder,
    PlaceholderInStatic,
    /// Zero entries.
    Empty,
    InvalidText,
    /// A manifest beyond the first [`MAX_MANIFESTS`] files; it is not read.
    TooManyManifests,
}

impl ManifestError {
    /// A message for the Settings list. It never names a path or echoes manifest content.
    pub(crate) fn message(&self) -> String {
        match self {
            Self::TooLarge => format!("The file is larger than {} KiB", MAX_MANIFEST_BYTES / 1024),
            Self::InvalidJson => "The file is not valid JSON of the expected shape".into(),
            Self::UnsupportedVersion(version) => {
                format!("Unsupported schemaVersion {version}; only 1 is supported")
            }
            Self::UnknownField => "The file has a field this version does not support".into(),
            Self::MissingField => "A required field is missing".into(),
            Self::InvalidId => {
                "An id must use lowercase letters, digits, '.', '_' or '-' (at most 64)".into()
            }
            Self::DuplicateEntryId(_) => "Two entries share one id".into(),
            Self::DuplicatePluginId => "Another file already defines this plugin id".into(),
            Self::TooManyEntries => format!("More than {MAX_ENTRIES_PER_MANIFEST} entries"),
            Self::InvalidUrl => "A URL is not a safe http(s) address".into(),
            Self::InvalidPath => {
                "A path is not an absolute drive path (for example C:\\Work)".into()
            }
            Self::InvalidCommandId => "A Quick Command id uses letters, digits, '_' or '-'".into(),
            Self::InvalidKeyword => "A keyword uses lowercase letters, digits or '-'".into(),
            Self::TemplateWithoutPlaceholder => {
                "A template URL needs exactly one {query} after the host".into()
            }
            Self::PlaceholderInStatic => "A static URL may not contain braces".into(),
            Self::Empty => "The file has no entries".into(),
            Self::InvalidText => {
                "A title or description is empty, too long or has control characters".into()
            }
            Self::TooManyManifests => {
                format!("Only the first {MAX_MANIFESTS} files are read")
            }
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RawManifest {
    /// Checked before this struct is built, so unsupported versions get their own error.
    #[serde(rename = "schemaVersion")]
    _schema_version: u32,
    id: String,
    name: String,
    #[serde(default)]
    description: Option<String>,
    entries: Vec<RawEntry>,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum RawKind {
    Static,
    Template,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RawEntry {
    kind: RawKind,
    id: String,
    title: String,
    #[serde(default)]
    keywords: Option<Vec<String>>,
    #[serde(default)]
    keyword: Option<String>,
    action: RawAction,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
enum RawAction {
    #[serde(rename_all = "camelCase")]
    OpenUrl { url: String },
    #[serde(rename_all = "camelCase")]
    OpenPath { path: String },
    #[serde(rename_all = "camelCase")]
    RunQuickCommand { command_id: String },
}

fn classify(error: &serde_json::Error) -> ManifestError {
    let message = error.to_string();
    if message.contains("unknown field") {
        ManifestError::UnknownField
    } else if message.contains("missing field") {
        ManifestError::MissingField
    } else {
        ManifestError::InvalidJson
    }
}

/// `^[a-z0-9][a-z0-9._-]{0,63}$`: also the shape of a plugin id in the saved settings.
pub(crate) fn is_valid_plugin_id(id: &str) -> bool {
    let mut chars = id.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_lowercase() || first.is_ascii_digit())
        && id.len() <= MAX_ID_CHARS
        && chars
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-'))
}

fn valid_text(text: &str, max_chars: usize) -> bool {
    let chars = text.chars().count();
    (1..=max_chars).contains(&chars) && !text.chars().any(char::is_control)
}

fn valid_keyword(keyword: &str) -> bool {
    let chars = keyword.chars().count();
    (1..=MAX_KEYWORD_CHARS).contains(&chars)
        && keyword
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

fn valid_command_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
}

const RESERVED_DEVICE_NAMES: &[&str] = &["con", "prn", "aux", "nul"];

fn is_reserved_device_component(component: &str) -> bool {
    let stem = component.split('.').next().unwrap_or(component);
    let stem = stem.to_ascii_lowercase();
    if RESERVED_DEVICE_NAMES.contains(&stem.as_str()) {
        return true;
    }
    ["com", "lpt"].iter().any(|prefix| {
        stem.strip_prefix(prefix).is_some_and(|digit| {
            matches!(digit, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9")
        })
    })
}

/// Absolute drive paths only (`C:\...`): no UNC, device, relative, `..`, stream or reserved-name forms.
fn valid_path(path: &str) -> bool {
    if path.chars().count() > MAX_PATH_CHARS || path.chars().any(char::is_control) {
        return false;
    }
    if path
        .chars()
        .any(|c| matches!(c, '"' | '<' | '>' | '|' | '*' | '?' | '/'))
    {
        return false;
    }
    let bytes = path.as_bytes();
    if bytes.len() < 3 || !bytes[0].is_ascii_alphabetic() || bytes[1] != b':' || bytes[2] != b'\\' {
        return false;
    }
    let rest = &path[3..];
    if rest.is_empty() {
        return true;
    }
    let rest = rest.strip_suffix('\\').unwrap_or(rest);
    rest.split('\\').all(|component| {
        !component.is_empty()
            && component != "."
            && component != ".."
            && !component.contains(':')
            && !component.ends_with([' ', '.'])
            && !is_reserved_device_component(component)
    })
}

/// Index just past the authority of an http(s) URL, or `None` when the scheme is not http(s).
fn authority_end(url: &str) -> Option<usize> {
    let lower = url.to_ascii_lowercase();
    let start = if lower.starts_with("https://") {
        8
    } else if lower.starts_with("http://") {
        7
    } else {
        return None;
    };
    Some(
        url[start..]
            .find(['/', '?', '#'])
            .map_or(url.len(), |offset| start + offset),
    )
}

/// Exactly one `{query}`, after the host, and nothing else in braces; the probe URL must validate.
fn validate_template_url(template: &str) -> Result<(), ManifestError> {
    if template.matches(PLACEHOLDER).count() != 1 {
        return Err(ManifestError::TemplateWithoutPlaceholder);
    }
    let position = template.find(PLACEHOLDER).unwrap_or_default();
    let Some(end) = authority_end(template) else {
        return Err(ManifestError::InvalidUrl);
    };
    if position < end {
        return Err(ManifestError::InvalidUrl);
    }
    let probe = template.replacen(PLACEHOLDER, "q", 1);
    if probe.contains(['{', '}']) {
        return Err(ManifestError::InvalidUrl);
    }
    validate_search_open_url(&probe)
        .map(|_| ())
        .map_err(|_| ManifestError::InvalidUrl)
}

fn percent_encode(query: &str) -> String {
    let mut encoded = String::with_capacity(query.len());
    for byte in query.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            encoded.push(char::from(byte));
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

/// `{query}` replaced by the percent-encoded UTF-8 query. The result is validated again, so a query can
/// never change the scheme, host or length class of the URL.
pub(crate) fn expand_template_url(template: &str, query: &str) -> Result<String, ManifestError> {
    validate_template_url(template)?;
    let url = template.replacen(PLACEHOLDER, &percent_encode(query), 1);
    if url.len() > MAX_OPEN_URL_CHARS {
        return Err(ManifestError::InvalidUrl);
    }
    validate_search_open_url(&url).map_err(|_| ManifestError::InvalidUrl)
}

fn convert_entry(raw: RawEntry) -> Result<PluginEntry, ManifestError> {
    if !is_valid_plugin_id(&raw.id) {
        return Err(ManifestError::InvalidId);
    }
    if !valid_text(&raw.title, MAX_TITLE_CHARS) {
        return Err(ManifestError::InvalidText);
    }
    let is_template = matches!(raw.kind, RawKind::Template);
    let keywords = match (&raw.keywords, is_template) {
        (Some(_), true) => return Err(ManifestError::UnknownField),
        (Some(list), false) => list.clone(),
        (None, _) => Vec::new(),
    };
    if keywords.len() > MAX_KEYWORDS || !keywords.iter().all(|keyword| valid_keyword(keyword)) {
        return Err(ManifestError::InvalidKeyword);
    }
    let keyword = match (raw.keyword, is_template) {
        (Some(_), false) => return Err(ManifestError::UnknownField),
        (None, true) => return Err(ManifestError::MissingField),
        (Some(keyword), true) => {
            if !valid_keyword(&keyword) {
                return Err(ManifestError::InvalidKeyword);
            }
            Some(keyword)
        }
        (None, false) => None,
    };
    let action = match raw.action {
        RawAction::OpenUrl { url } if is_template => {
            validate_template_url(&url)?;
            PluginAction::OpenUrl(url)
        }
        RawAction::OpenUrl { url } => {
            if url.contains(['{', '}']) {
                return Err(ManifestError::PlaceholderInStatic);
            }
            validate_search_open_url(&url).map_err(|_| ManifestError::InvalidUrl)?;
            PluginAction::OpenUrl(url)
        }
        _ if is_template => return Err(ManifestError::TemplateWithoutPlaceholder),
        RawAction::OpenPath { path } => {
            if !valid_path(&path) {
                return Err(ManifestError::InvalidPath);
            }
            PluginAction::OpenPath(path)
        }
        RawAction::RunQuickCommand { command_id } => {
            if !valid_command_id(&command_id) {
                return Err(ManifestError::InvalidCommandId);
            }
            PluginAction::RunQuickCommand(command_id)
        }
    };
    Ok(PluginEntry {
        id: raw.id,
        title: raw.title,
        keywords,
        keyword,
        is_template,
        action,
    })
}

pub(crate) fn parse_manifest(bytes: &[u8]) -> Result<PluginManifest, ManifestError> {
    if bytes.len() > MAX_MANIFEST_BYTES {
        return Err(ManifestError::TooLarge);
    }
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    let value: Value = serde_json::from_slice(bytes).map_err(|_| ManifestError::InvalidJson)?;
    let Some(object) = value.as_object() else {
        return Err(ManifestError::InvalidJson);
    };
    match object.get("schemaVersion") {
        None => return Err(ManifestError::MissingField),
        Some(version) => match version.as_u64() {
            Some(1) => {}
            Some(other) => {
                return Err(ManifestError::UnsupportedVersion(
                    u32::try_from(other).unwrap_or(u32::MAX),
                ))
            }
            None => return Err(ManifestError::InvalidJson),
        },
    }
    let raw: RawManifest = serde_json::from_value(value).map_err(|error| classify(&error))?;
    if !is_valid_plugin_id(&raw.id) {
        return Err(ManifestError::InvalidId);
    }
    if !valid_text(&raw.name, MAX_TITLE_CHARS) {
        return Err(ManifestError::InvalidText);
    }
    if let Some(description) = &raw.description {
        if !valid_text(description, MAX_DESCRIPTION_CHARS) {
            return Err(ManifestError::InvalidText);
        }
    }
    if raw.entries.is_empty() {
        return Err(ManifestError::Empty);
    }
    if raw.entries.len() > MAX_ENTRIES_PER_MANIFEST {
        return Err(ManifestError::TooManyEntries);
    }
    let mut seen = HashSet::new();
    let mut entries = Vec::with_capacity(raw.entries.len());
    for raw_entry in raw.entries {
        let entry = convert_entry(raw_entry)?;
        if !seen.insert(entry.id.clone()) {
            return Err(ManifestError::DuplicateEntryId(entry.id));
        }
        entries.push(entry);
    }
    Ok(PluginManifest {
        id: raw.id,
        name: raw.name,
        description: raw.description,
        entries,
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PluginLoadError {
    /// File name only, never a path.
    pub file: String,
    pub error: ManifestError,
}

/// `(file name, length, modified)` of every manifest file; an equal stamp means nothing changed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct PluginStamp(Vec<(String, u64, Option<SystemTime>)>);

#[derive(Clone, Debug, Default)]
pub(crate) struct LoadedPlugins {
    pub plugins: Vec<PluginManifest>,
    pub errors: Vec<PluginLoadError>,
    pub stamp: PluginStamp,
}

pub(crate) fn plugins_dir(local_app_data: &Path) -> PathBuf {
    local_app_data.join("JasonShell").join("search-plugins")
}

/// Regular `*.json` files only (symbolic links and directories are skipped), sorted by file name.
fn manifest_files(dir: &Path) -> Vec<(String, fs::Metadata)> {
    let Ok(read) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<(String, fs::Metadata)> = read
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            let metadata = fs::symlink_metadata(entry.path()).ok()?;
            let is_json = Path::new(&name)
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("json"));
            (metadata.file_type().is_file() && is_json).then_some((name, metadata))
        })
        .collect();
    files.sort_by(|a, b| a.0.cmp(&b.0));
    files
}

pub(crate) fn dir_stamp(dir: &Path) -> PluginStamp {
    PluginStamp(
        manifest_files(dir)
            .into_iter()
            .map(|(name, metadata)| (name, metadata.len(), metadata.modified().ok()))
            .collect(),
    )
}

fn read_manifest_file(
    path: &Path,
    metadata: &fs::Metadata,
) -> Result<PluginManifest, ManifestError> {
    if metadata.len() > MAX_MANIFEST_BYTES as u64 {
        return Err(ManifestError::TooLarge);
    }
    let file = fs::File::open(path).map_err(|_| ManifestError::InvalidJson)?;
    let mut bytes = Vec::new();
    file.take(MAX_MANIFEST_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| ManifestError::InvalidJson)?;
    parse_manifest(&bytes)
}

/// Reads at most [`MAX_MANIFESTS`] files in name order. The stamp is taken before reading, so a file
/// that changes mid-load only makes the next stamp check reload again.
pub(crate) fn load_plugins_from_dir(dir: &Path) -> LoadedPlugins {
    let stamp = dir_stamp(dir);
    let mut plugins: Vec<PluginManifest> = Vec::new();
    let mut errors = Vec::new();
    for (index, (name, metadata)) in manifest_files(dir).into_iter().enumerate() {
        if index >= MAX_MANIFESTS {
            errors.push(PluginLoadError {
                file: name,
                error: ManifestError::TooManyManifests,
            });
            continue;
        }
        match read_manifest_file(&dir.join(&name), &metadata) {
            Ok(manifest) if plugins.iter().any(|loaded| loaded.id == manifest.id) => {
                errors.push(PluginLoadError {
                    file: name,
                    error: ManifestError::DuplicatePluginId,
                });
            }
            Ok(manifest) => plugins.push(manifest),
            Err(error) => errors.push(PluginLoadError { file: name, error }),
        }
    }
    LoadedPlugins {
        plugins,
        errors,
        stamp,
    }
}

struct Cache {
    loaded: Arc<LoadedPlugins>,
    checked_at: Instant,
}

static CACHE: Mutex<Option<Cache>> = Mutex::new(None);

fn local_plugins_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .filter(|root| !root.is_empty())
        .map(|root| plugins_dir(Path::new(&root)))
}

fn lock_cache() -> std::sync::MutexGuard<'static, Option<Cache>> {
    CACHE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The loaded plugins. The directory is re-examined at most once per second (or at once with
/// `force`); an unchanged stamp reuses the parsed manifests without reading any file. The lock is only
/// held to read or replace the cached value, never across disk work, so a slow disk delays only the
/// search that asked.
pub(crate) fn cached(force: bool) -> Arc<LoadedPlugins> {
    let Some(dir) = local_plugins_dir() else {
        return Arc::default();
    };
    let held = {
        let mut cache = lock_cache();
        match cache.as_mut() {
            Some(held) if !force && held.checked_at.elapsed() < RESCAN_INTERVAL => {
                return Arc::clone(&held.loaded);
            }
            Some(held) => Some(Arc::clone(&held.loaded)),
            None => None,
        }
    };
    if let Some(held) = held {
        if dir_stamp(&dir) == held.stamp {
            if let Some(current) = lock_cache().as_mut() {
                if Arc::ptr_eq(&current.loaded, &held) {
                    current.checked_at = Instant::now();
                }
            }
            return held;
        }
    }
    let loaded = Arc::new(load_plugins_from_dir(&dir));
    let folders = probe_folders(&loaded.plugins);
    *FOLDERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(folders);
    *lock_cache() = Some(Cache {
        loaded: Arc::clone(&loaded),
        checked_at: Instant::now(),
    });
    loaded
}

/// Longest the folder probes of one load may take; paths not probed in time are treated as files.
const FOLDER_PROBE_BUDGET: std::time::Duration = std::time::Duration::from_millis(300);

/// The paths of `OpenPath` entries that were folders when the plugins were loaded.
static FOLDERS: Mutex<Option<HashSet<String>>> = Mutex::new(None);

/// Whether `path` was a folder when the plugins were last loaded. Answers from memory: a search never
/// touches the file system for a plugin path, so a slow or missing drive cannot stall it. The load
/// itself looks only at fixed local drives, within [`FOLDER_PROBE_BUDGET`]; anything else (a network
/// or removable drive, an unprobed path) counts as a file, and opening it still works the same way.
pub(crate) fn is_probed_folder(path: &str) -> bool {
    FOLDERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .is_some_and(|folders| folders.contains(path))
}

fn probe_folders(plugins: &[PluginManifest]) -> HashSet<String> {
    let started = Instant::now();
    let mut folders = HashSet::new();
    let paths = plugins
        .iter()
        .flat_map(|plugin| &plugin.entries)
        .filter_map(|entry| match &entry.action {
            PluginAction::OpenPath(path) => Some(path),
            _ => None,
        });
    for path in paths {
        if started.elapsed() >= FOLDER_PROBE_BUDGET {
            break;
        }
        if on_fixed_drive(path) && fs::metadata(path).is_ok_and(|metadata| metadata.is_dir()) {
            folders.insert(path.clone());
        }
    }
    folders
}

/// Manifest paths are absolute drive paths (`C:\...`); only a fixed local drive is ever examined, so a
/// disconnected network share cannot hang the probe.
#[cfg(windows)]
fn on_fixed_drive(path: &str) -> bool {
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::GetDriveTypeW;
    /// `DRIVE_FIXED` from `winbase.h`.
    const DRIVE_FIXED: u32 = 3;
    let root: Vec<u16> = path
        .chars()
        .take(3)
        .collect::<String>()
        .encode_utf16()
        .chain([0])
        .collect();
    // SAFETY: `root` is NUL-terminated and outlives the call.
    unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) == DRIVE_FIXED }
}

#[cfg(not(windows))]
fn on_fixed_drive(_path: &str) -> bool {
    false
}

#[derive(Clone, Debug, serde::Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ListSearchPluginsRequest {
    /// Force a rescan of the plugin directory instead of the stamp check.
    pub reload: bool,
}

#[derive(Clone, Debug, serde::Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PluginStatus {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    #[specta(type = specta_typescript::Number)]
    pub entry_count: usize,
    pub enabled: bool,
    pub errors: Vec<String>,
}

#[derive(Clone, Debug, serde::Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PluginLoadErrorView {
    /// File name only, never a path.
    pub file: String,
    pub message: String,
}

#[derive(Clone, Debug, serde::Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ListSearchPluginsResponse {
    pub plugins: Vec<PluginStatus>,
    pub load_errors: Vec<PluginLoadErrorView>,
}

fn plugin_status(
    plugin: &PluginManifest,
    enabled: &[String],
    saved_quick_command_ids: &HashSet<&str>,
) -> PluginStatus {
    let errors = plugin
        .entries
        .iter()
        .filter_map(|entry| match &entry.action {
            PluginAction::RunQuickCommand(id) if !saved_quick_command_ids.contains(id.as_str()) => {
                Some(format!(
                    "Entry '{}' runs Quick Command '{id}', which is not saved",
                    entry.id
                ))
            }
            _ => None,
        })
        .collect();
    PluginStatus {
        id: plugin.id.clone(),
        name: plugin.name.clone(),
        description: plugin.description.clone(),
        entry_count: plugin.entries.len(),
        enabled: enabled.contains(&plugin.id),
        errors,
    }
}

/// The plugin list for Settings: what loaded, what is switched on, and what failed to load.
#[tauri::command]
#[specta::specta]
pub(crate) async fn list_search_plugins(
    window: tauri::WebviewWindow,
    app_handle: tauri::AppHandle,
    request: ListSearchPluginsRequest,
) -> Result<ListSearchPluginsResponse, crate::ipc::IpcError> {
    crate::ipc::policy::authorize(&window, "list_search_plugins")?;
    crate::ipc::blocking::run_blocking("list_search_plugins", move || {
        let loaded = cached(request.reload);
        let settings = crate::settings::load_shell_settings_for_app(&app_handle)?;
        let saved: HashSet<&str> = settings
            .quick_commands
            .entries
            .iter()
            .map(|entry| entry.id.as_str())
            .collect();
        Ok(ListSearchPluginsResponse {
            plugins: loaded
                .plugins
                .iter()
                .map(|plugin| plugin_status(plugin, &settings.search.enabled_plugins, &saved))
                .collect(),
            load_errors: loaded
                .errors
                .iter()
                .map(|error| PluginLoadErrorView {
                    file: error.file.clone(),
                    message: error.error.message(),
                })
                .collect(),
        })
    })
    .await
    .map_err(crate::ipc::IpcError::from)
}
