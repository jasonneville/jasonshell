//! User-set hotkeys: data model, validation, native id range and the all-or-nothing registration planner.
//!
//! Pure (no Win32). The production message thread (`windows_key_hook.rs`) drives `Plan` with a Win32 `HotkeyOs`
//! and the tests drive the same algorithm with a fake, so rollback has one implementation. Custom bindings share
//! the eight standard chords' canonical rules and never take part in the Search low-level hook.

use crate::settings::{
    canonicalize_hotkey_binding, CanonicalHotkeyBinding, StandardHotkeySettings,
};
use crate::shell_action::{hotkey_bindable_kinds, ShellAction, ShellActionKind};
use serde::{Deserialize, Serialize};
use std::fmt;

pub const MAX_CUSTOM_HOTKEYS: usize = 16;
/// Native ids 101..=116; 9..=100 stay free for future standard actions.
pub const CUSTOM_NATIVE_ID_BASE: i32 = 101;
pub const MAX_CUSTOM_ID_LEN: usize = 32;
/// Chords Windows or text editing owns.
pub const RESERVED_BINDINGS: [&str; 7] = [
    "Ctrl+A",
    "Ctrl+C",
    "Ctrl+V",
    "Ctrl+X",
    "Ctrl+Y",
    "Ctrl+Z",
    "Alt+Space",
];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CustomHotkey {
    pub id: String,
    pub binding: CanonicalHotkeyBinding,
    pub action: ShellActionKind,
    /// Serialized as `null`, never omitted.
    pub target: Option<String>,
}

pub fn native_id(slot: usize) -> i32 {
    CUSTOM_NATIVE_ID_BASE + slot as i32
}

pub fn slot_for_native_id(native_id: i32) -> Option<usize> {
    let offset = native_id.checked_sub(CUSTOM_NATIVE_ID_BASE)?;
    usize::try_from(offset)
        .ok()
        .filter(|slot| *slot < MAX_CUSTOM_HOTKEYS)
}

/// The `action` name a capture event or status entry carries for a custom binding.
pub fn capture_action_name(id: &str) -> String {
    format!("custom:{id}")
}

// ---------------------------------------------------------------- validation

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CustomHotkeyError {
    code: &'static str,
    binding_id: Option<String>,
    message: String,
}

impl CustomHotkeyError {
    fn new(code: &'static str, binding_id: Option<&str>, message: String) -> Self {
        Self {
            code,
            binding_id: binding_id.map(str::to_string),
            message,
        }
    }

    /// `tooMany, badId, duplicateId, badBinding, conflictsWithStandard, conflictsWithCustom, reserved,
    /// notBindable, badTarget, duplicateVoice`.
    pub fn code(&self) -> &'static str {
        self.code
    }

    pub fn binding_id(&self) -> Option<&str> {
        self.binding_id.as_deref()
    }
}

impl fmt::Display for CustomHotkeyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

fn is_valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_CUSTOM_ID_LEN
        && id.split('-').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
        })
}

fn standard_owners(standard: &StandardHotkeySettings) -> [(&'static str, String); 8] {
    let chord = |binding: &CanonicalHotkeyBinding| {
        canonicalize_hotkey_binding(&binding.0)
            .map(|canonical| canonical.0)
            .unwrap_or_else(|_| binding.0.clone())
    };
    [
        ("Search", chord(&standard.search)),
        ("Terminal", chord(&standard.terminal)),
        ("Stack Browser", chord(&standard.stack_browser)),
        (
            "Speech transcription",
            chord(&standard.speech_transcription),
        ),
        ("Screen snipping", chord(&standard.snipping)),
        ("Process Manager", chord(&standard.process_manager)),
        ("Settings", chord(&standard.settings)),
        ("Quick Commands", chord(&standard.quick_commands)),
    ]
}

/// Validates and canonicalizes the whole list (order is the display order). A quick command or theme that no
/// longer exists is not an error here: the run answers `notFound`.
pub fn validate_custom_hotkeys(
    list: Vec<CustomHotkey>,
    standard: &StandardHotkeySettings,
) -> Result<Vec<CustomHotkey>, CustomHotkeyError> {
    if list.len() > MAX_CUSTOM_HOTKEYS {
        return Err(CustomHotkeyError::new(
            "tooMany",
            None,
            format!("At most {MAX_CUSTOM_HOTKEYS} custom shortcuts are allowed."),
        ));
    }
    let owners = standard_owners(standard);
    let mut validated: Vec<CustomHotkey> = Vec::with_capacity(list.len());
    let mut has_voice = false;
    for (index, entry) in list.into_iter().enumerate() {
        let number = index + 1;
        let id = entry.id.as_str();
        if !is_valid_id(id) {
            return Err(CustomHotkeyError::new(
                "badId",
                Some(id),
                format!("Custom shortcut {number} has an invalid id."),
            ));
        }
        if validated.iter().any(|other| other.id == entry.id) {
            return Err(CustomHotkeyError::new(
                "duplicateId",
                Some(id),
                format!("Custom shortcut {number} ({id}) repeats an id."),
            ));
        }
        let binding = canonicalize_hotkey_binding(&entry.binding.0).map_err(|reason| {
            CustomHotkeyError::new(
                "badBinding",
                Some(id),
                format!("Custom shortcut {number} ({id}): {reason}."),
            )
        })?;
        let chord = binding.0.as_str();
        if RESERVED_BINDINGS.contains(&chord) {
            return Err(CustomHotkeyError::new(
                "reserved",
                Some(id),
                format!("Custom shortcut {number} ({id}): {chord} is reserved by Windows and cannot be used."),
            ));
        }
        if !hotkey_bindable_kinds().contains(&entry.action) {
            return Err(CustomHotkeyError::new(
                "notBindable",
                Some(id),
                format!("Custom shortcut {number} ({id}) cannot run that action."),
            ));
        }
        let action = ShellAction::new(entry.action, entry.target.as_deref()).map_err(|reason| {
            CustomHotkeyError::new(
                "badTarget",
                Some(id),
                format!("Custom shortcut {number} ({id}): {reason}."),
            )
        })?;
        if let Some((owner, _)) = owners.iter().find(|(_, owned)| owned == chord) {
            return Err(CustomHotkeyError::new(
                "conflictsWithStandard",
                Some(id),
                format!("Custom shortcut {number} ({id}): {chord} is already assigned to {owner}."),
            ));
        }
        if let Some(other) = validated.iter().find(|other| other.binding.0 == chord) {
            return Err(CustomHotkeyError::new(
                "conflictsWithCustom",
                Some(id),
                format!(
                    "Custom shortcut {number} ({id}): {chord} is already used by custom shortcut {}.",
                    other.id
                ),
            ));
        }
        if entry.action == ShellActionKind::ToggleVoiceCommand {
            if has_voice {
                return Err(CustomHotkeyError::new(
                    "duplicateVoice",
                    Some(id),
                    format!("Custom shortcut {number} ({id}): only one voice command shortcut is allowed."),
                ));
            }
            has_voice = true;
        }
        validated.push(CustomHotkey {
            id: entry.id,
            binding,
            action: action.kind,
            target: action.target,
        });
    }
    Ok(validated)
}

/// Load-time sanitizer: keeps every entry that is valid on its own and against the entries kept so far, drops the
/// rest one by one (never fails), and keeps at most `MAX_CUSTOM_HOTKEYS`.
pub fn sanitize_loaded(
    candidates: Vec<CustomHotkey>,
    standard: &StandardHotkeySettings,
) -> Vec<CustomHotkey> {
    let mut kept: Vec<CustomHotkey> = Vec::new();
    for candidate in candidates.into_iter().take(256) {
        if kept.len() >= MAX_CUSTOM_HOTKEYS {
            break;
        }
        let mut trial = kept.clone();
        trial.push(candidate);
        match validate_custom_hotkeys(trial, standard) {
            Ok(accepted) => kept = accepted,
            Err(error) => tracing::warn!(
                code = error.code(),
                binding = error.binding_id().unwrap_or(""),
                "a custom shortcut was dropped while loading settings"
            ),
        }
    }
    kept
}

// ---------------------------------------------------------------- registration planner

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Slot {
    pub native_id: i32,
    pub binding: String,
}

/// The OS seam: one chord can belong to one id.
pub trait HotkeyOs {
    fn register(&mut self, native_id: i32, binding: &str) -> Result<(), String>;
    fn unregister(&mut self, native_id: i32);
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlotFailure {
    pub native_id: i32,
    pub binding: String,
    pub reason: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegistrationFailure {
    /// Every binding that could not be registered.
    pub failed: Vec<SlotFailure>,
    /// Previous bindings the rollback could not restore.
    pub rollback_failed: Vec<SlotFailure>,
}

impl RegistrationFailure {
    /// `Shortcut registration failed: <chord> (custom shortcut <n>): <reason>.` per failing binding, then the
    /// truthful rollback result.
    pub fn message(&self) -> String {
        let mut text = String::new();
        for failure in &self.failed {
            let owner = match slot_for_native_id(failure.native_id) {
                Some(slot) => format!("custom shortcut {}", slot + 1),
                None => "standard shortcut".to_string(),
            };
            if !text.is_empty() {
                text.push(' ');
            }
            text.push_str(&format!(
                "Shortcut registration failed: {} ({owner}): {}.",
                failure.binding, failure.reason
            ));
        }
        if self.rollback_failed.is_empty() {
            text.push_str(" Previous shortcuts restored.");
        } else {
            let lost: Vec<_> = self
                .rollback_failed
                .iter()
                .map(|failure| failure.binding.as_str())
                .collect();
            text.push_str(&format!(
                " Could not restore {}; refresh shortcut status.",
                lost.join(", ")
            ));
        }
        text
    }
}

/// A two-step change of the OS registrations: `release` frees every changed or removed slot (so chords can swap),
/// `register` adds the new ones and reports every failure, `rollback` undoes all of it.
#[derive(Debug)]
pub struct Plan {
    released: Vec<Slot>,
    pending: Vec<Slot>,
    registered: Vec<Slot>,
    desired: Vec<Slot>,
}

impl Plan {
    pub fn release(os: &mut dyn HotkeyOs, previous: &[Slot], desired: &[Slot]) -> Plan {
        let released: Vec<Slot> = previous
            .iter()
            .filter(|slot| !desired.contains(slot))
            .cloned()
            .collect();
        for slot in &released {
            os.unregister(slot.native_id);
        }
        let pending = desired
            .iter()
            .filter(|slot| !previous.contains(slot))
            .cloned()
            .collect();
        Plan {
            released,
            pending,
            registered: Vec::new(),
            desired: desired.to_vec(),
        }
    }

    /// Registers every new slot, continuing past failures so all of them are reported.
    pub fn register(&mut self, os: &mut dyn HotkeyOs) -> Vec<SlotFailure> {
        let mut failures = Vec::new();
        for slot in std::mem::take(&mut self.pending) {
            match os.register(slot.native_id, &slot.binding) {
                Ok(()) => self.registered.push(slot),
                Err(reason) => failures.push(SlotFailure {
                    native_id: slot.native_id,
                    binding: slot.binding,
                    reason,
                }),
            }
        }
        failures
    }

    /// The slots that are active when the plan succeeded.
    pub fn active(&self) -> Vec<Slot> {
        self.desired.clone()
    }

    /// Unregisters what this plan registered, then restores what it released. Returns the slots that could not
    /// be restored.
    pub fn rollback(self, os: &mut dyn HotkeyOs) -> Vec<SlotFailure> {
        for slot in self.registered.iter().rev() {
            os.unregister(slot.native_id);
        }
        let mut failures = Vec::new();
        for slot in self.released {
            if let Err(reason) = os.register(slot.native_id, &slot.binding) {
                failures.push(SlotFailure {
                    native_id: slot.native_id,
                    binding: slot.binding,
                    reason,
                });
            }
        }
        failures
    }
}

/// All-or-nothing change from `previous` to `desired` (slots that did not change are never touched). The
/// production message thread runs the same steps through `Plan` because it must interleave the standard phase.
#[cfg(test)]
pub fn apply_registration(
    os: &mut dyn HotkeyOs,
    previous: &[Slot],
    desired: &[Slot],
) -> Result<Vec<Slot>, RegistrationFailure> {
    let mut plan = Plan::release(os, previous, desired);
    let failed = plan.register(os);
    if failed.is_empty() {
        return Ok(plan.active());
    }
    let rollback_failed = plan.rollback(os);
    Err(RegistrationFailure {
        failed,
        rollback_failed,
    })
}
