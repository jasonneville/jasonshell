//! Remembered text values for Quick Commands with declared inputs.
//!
//! A Rust-owned file beside the settings file, written only by Rust. Only declared Text inputs are stored (a
//! secret never reaches this module's writers). Values are kept as `{name, value}` arrays and never as an object
//! keyed by input name, so the settings secret-key scanner's naming rules are not tripped by an input called
//! `token`.

use crate::settings::{QuickCommandEntry, QuickCommandInput, QuickCommandsSettings};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tauri::Manager;

pub(crate) const MAX_COMMANDS: usize = 256;
pub(crate) const MAX_VALUES_PER_COMMAND: usize = 16;
pub(crate) const MAX_FILE_BYTES: usize = 256 * 1024;
const FILE_VERSION: u32 = 1;

/// Serializes read-modify-write cycles on the file.
static MEMORY_LOCK: Mutex<()> = Mutex::new(());

pub(crate) fn memory_file_name() -> &'static str {
    if cfg!(debug_assertions) {
        "jasonshell-quick-command-inputs-v1.dev.json"
    } else {
        "jasonshell-quick-command-inputs-v1.json"
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct RememberedValue {
    pub name: String,
    pub value: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct CommandMemory {
    id: String,
    #[serde(default)]
    values: Vec<RememberedValue>,
    #[serde(default)]
    updated_at_epoch_ms: u64,
}

#[derive(Debug, Deserialize, Serialize)]
struct MemoryFile {
    version: u32,
    #[serde(default)]
    commands: Vec<CommandMemory>,
}

#[derive(Debug, Default)]
pub(crate) struct MemoryStore {
    commands: Vec<CommandMemory>,
}

fn move_aside(path: &Path) {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs());
    let backup = path.with_extension(format!("corrupt-{seconds}.bak"));
    if std::fs::rename(path, &backup).is_err() {
        let _ = std::fs::remove_file(path);
        return;
    }
    // Only the newest backup is kept: repeated corruption must not fill the directory with value dumps.
    let (Some(dir), Some(stem), Some(newest)) = (
        path.parent(),
        path.file_stem().and_then(|stem| stem.to_str()),
        backup.file_name(),
    ) else {
        return;
    };
    let prefix = format!("{stem}.corrupt-");
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let name = entry.file_name();
        let text = name.to_string_lossy();
        if name != newest && text.starts_with(&prefix) && text.ends_with(".bak") {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

impl MemoryStore {
    /// A missing file is an empty store. A corrupt, oversized or unknown-version file is moved aside to a
    /// sibling `*.corrupt-<secs>.bak` and the store starts empty.
    pub(crate) fn load(path: &Path) -> Result<Self, String> {
        let metadata = match std::fs::metadata(path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self::default())
            }
            Err(error) => return Err(format!("remembered input values unavailable: {error}")),
        };
        if metadata.len() > MAX_FILE_BYTES as u64 {
            move_aside(path);
            return Ok(Self::default());
        }
        let bytes = std::fs::read(path)
            .map_err(|error| format!("remembered input values unavailable: {error}"))?;
        let parsed = serde_json::from_slice::<MemoryFile>(&bytes)
            .ok()
            .filter(|file| file.version == FILE_VERSION);
        let Some(file) = parsed else {
            move_aside(path);
            return Ok(Self::default());
        };
        let mut commands = file.commands;
        for command in &mut commands {
            command.values.truncate(MAX_VALUES_PER_COMMAND);
        }
        commands.retain(|command| !command.id.is_empty() && !command.values.is_empty());
        let mut store = Self { commands };
        store.evict_to(MAX_COMMANDS);
        Ok(store)
    }

    /// Atomic write. Least recently used commands are dropped until the file fits `MAX_FILE_BYTES`.
    pub(crate) fn save(&self, path: &Path) -> Result<(), String> {
        let mut commands = self.commands.clone();
        loop {
            let bytes = serde_json::to_vec(&serde_json::json!({
                "version": FILE_VERSION,
                "commands": &commands,
            }))
            .map_err(|error| format!("remembered input values could not be encoded: {error}"))?;
            if bytes.len() <= MAX_FILE_BYTES || commands.is_empty() {
                if let Some(parent) = path.parent() {
                    std::fs::create_dir_all(parent).map_err(|error| {
                        format!("remembered input values could not be saved: {error}")
                    })?;
                }
                return crate::atomic_file::write_atomic(path, &bytes).map_err(|error| {
                    format!("remembered input values could not be saved: {error}")
                });
            }
            let oldest = Self::oldest_index(&commands);
            commands.remove(oldest);
        }
    }

    fn oldest_index(commands: &[CommandMemory]) -> usize {
        commands
            .iter()
            .enumerate()
            .min_by_key(|(_, command)| command.updated_at_epoch_ms)
            .map_or(0, |(index, _)| index)
    }

    fn evict_to(&mut self, limit: usize) {
        while self.commands.len() > limit {
            let oldest = Self::oldest_index(&self.commands);
            self.commands.remove(oldest);
        }
    }

    /// Replaces the command's remembered set with the resolved values of its declared Text inputs. Secrets,
    /// undeclared names, empty values and over-long values are never stored.
    pub(crate) fn remember(
        &mut self,
        entry: &QuickCommandEntry,
        resolved: &HashMap<String, String>,
        now_epoch_ms: u64,
    ) {
        let mut values = Vec::new();
        for input in &entry.inputs {
            if let QuickCommandInput::Text { name, default, .. } = input {
                // The default itself is not a remembered choice, so a later change of the default takes effect.
                if let Some(value) = resolved.get(name).filter(|value| {
                    !value.is_empty()
                        && default.as_deref() != Some(value.as_str())
                        && super::inputs::remembered_value_usable(input, value)
                }) {
                    values.push(RememberedValue {
                        name: name.clone(),
                        value: value.clone(),
                    });
                }
            }
        }
        values.truncate(MAX_VALUES_PER_COMMAND);
        self.commands.retain(|command| command.id != entry.id);
        if values.is_empty() {
            return;
        }
        self.commands.push(CommandMemory {
            id: entry.id.clone(),
            values,
            updated_at_epoch_ms: now_epoch_ms,
        });
        self.evict_to(MAX_COMMANDS);
    }

    pub(crate) fn values_for(&self, id: &str) -> Vec<RememberedValue> {
        self.commands
            .iter()
            .find(|command| command.id == id)
            .map(|command| command.values.clone())
            .unwrap_or_default()
    }

    /// The remembered values the entry can use today: its current Text inputs only, in declaration order. A value
    /// stored for an input that has since become a Secret, or was removed, is never returned (the file may not be
    /// pruned yet).
    pub(crate) fn values_for_entry(&self, entry: &QuickCommandEntry) -> Vec<RememberedValue> {
        let stored = self.values_for(&entry.id);
        entry
            .inputs
            .iter()
            .filter_map(|input| match input {
                QuickCommandInput::Text { name, .. } => stored
                    .iter()
                    .find(|value| value.name == *name)
                    .filter(|value| super::inputs::remembered_value_usable(input, &value.value))
                    .cloned(),
                QuickCommandInput::Secret { .. } => None,
            })
            .collect()
    }

    /// Raw stored values by name (unfiltered); test-only. Launch paths use `values_for_entry`.
    #[cfg(test)]
    pub(crate) fn values_map(&self, id: &str) -> HashMap<String, String> {
        self.values_for(id)
            .into_iter()
            .map(|RememberedValue { name, value }| (name, value))
            .collect()
    }

    pub(crate) fn command_count(&self) -> usize {
        self.commands.len()
    }

    /// Drops values of deleted commands, removed inputs and inputs that became Secret, then empty commands.
    pub(crate) fn prune(&mut self, settings: &QuickCommandsSettings) {
        for command in &mut self.commands {
            let entry = settings.entries.iter().find(|entry| entry.id == command.id);
            match entry {
                None => command.values.clear(),
                Some(entry) => command.values.retain(|value| {
                    entry.inputs.iter().any(|input| {
                        matches!(input, QuickCommandInput::Text { name, .. } if *name == value.name)
                            && super::inputs::value_is_clean(
                                &value.value,
                                super::inputs::declared_max_length(input),
                            )
                    })
                }),
            }
        }
        self.commands.retain(|command| !command.values.is_empty());
    }
}

fn memory_path(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    app.path()
        .app_local_data_dir()
        .map(|dir| dir.join(memory_file_name()))
        .map_err(|error| format!("remembered input values directory unavailable: {error}"))
}

/// The remembered text values of one command (empty when none or unreadable).
pub(crate) fn values_map_for_app(
    app: &tauri::AppHandle,
    entry: &QuickCommandEntry,
) -> HashMap<String, String> {
    values_for_app(app, entry)
        .into_iter()
        .map(|RememberedValue { name, value }| (name, value))
        .collect()
}

/// Reads through the entry's current inputs, so a value stored for an input that is now a Secret (or gone) is
/// never returned, even before the next prune.
pub(crate) fn values_for_app(
    app: &tauri::AppHandle,
    entry: &QuickCommandEntry,
) -> Vec<RememberedValue> {
    let _guard = MEMORY_LOCK
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    memory_path(app)
        .and_then(|path| MemoryStore::load(&path))
        .map(|store| store.values_for_entry(entry))
        .unwrap_or_default()
}

/// Stores the resolved text values after a successful spawn. Failure is never fatal to the run.
pub(crate) fn remember_for_app(
    app: &tauri::AppHandle,
    entry: &QuickCommandEntry,
    resolved: &HashMap<String, String>,
    now_epoch_ms: u64,
) {
    let _guard = MEMORY_LOCK
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    // A settings save may have changed or deleted this command while it was starting. Under the lock, remember
    // against the entry as it is NOW, so a prune that already ran is not undone by a stale write.
    let current = match crate::settings::cached_shell_settings(app) {
        Ok(settings) => {
            match settings
                .quick_commands
                .entries
                .iter()
                .find(|candidate| candidate.id == entry.id)
            {
                Some(current) => current.clone(),
                None => return,
            }
        }
        Err(_) => entry.clone(),
    };
    if !current
        .inputs
        .iter()
        .any(|input| matches!(input, QuickCommandInput::Text { .. }))
    {
        return;
    }
    let Ok(path) = memory_path(app) else { return };
    let Ok(mut store) = MemoryStore::load(&path) else {
        return;
    };
    store.remember(&current, resolved, now_epoch_ms);
    let _ = store.save(&path);
}

/// Applies `prune` for the saved settings. Skips the write when nothing exists.
pub(crate) fn prune_for_app(app: &tauri::AppHandle, settings: &QuickCommandsSettings) {
    let _guard = MEMORY_LOCK
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    let Ok(path) = memory_path(app) else { return };
    if !path.exists() {
        return;
    }
    let Ok(mut store) = MemoryStore::load(&path) else {
        return;
    };
    let before = store.command_count();
    let serialized_before = store.commands.iter().map(|c| c.values.len()).sum::<usize>();
    store.prune(settings);
    if before != store.command_count()
        || serialized_before != store.commands.iter().map(|c| c.values.len()).sum::<usize>()
    {
        let _ = store.save(&path);
    }
}
