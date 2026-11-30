//! Quick Commands completion-sound ids and their bundled resources. Pure: no crate imports, so the
//! integration test can include this file directly.

pub const DEFAULT_COMPLETION_SOUND: &str = "droplet";

pub const COMPLETION_SOUND_IDS: [&str; 7] = [
    "droplet",
    "confirmation-trill",
    "quiet-tick",
    "kalimba-pluck",
    "marimba-fifth",
    "warm-fm-bell",
    "settle",
];

const RESOURCES: [&str; 7] = [
    "resources/completion-sounds/droplet.wav",
    "resources/completion-sounds/confirmation-trill.wav",
    "resources/completion-sounds/quiet-tick.wav",
    "resources/completion-sounds/kalimba-pluck.wav",
    "resources/completion-sounds/marimba-fifth.wav",
    "resources/completion-sounds/warm-fm-bell.wav",
    "resources/completion-sounds/settle.wav",
];

fn index_of(id: &str) -> Option<usize> {
    COMPLETION_SOUND_IDS.iter().position(|known| *known == id)
}

/// Bundled resource for a stored id; an unknown id plays the default.
#[allow(dead_code)]
pub fn completion_sound_resource(id: &str) -> &'static str {
    RESOURCES[index_of(id).unwrap_or(0)]
}

/// Strict lookup for the preview command: the id comes from the renderer, so no fallback.
#[allow(dead_code)]
pub fn validate_preview_sound(id: &str) -> Result<&'static str, String> {
    index_of(id)
        .map(|index| RESOURCES[index])
        .ok_or_else(|| "Unknown completion sound".to_string())
}

#[allow(dead_code)]
pub fn is_known_completion_sound(id: &str) -> bool {
    index_of(id).is_some()
}
