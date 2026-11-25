//! Built-in theme ids and labels as the shell core knows them.
//!
//! The renderer owns the themes (`SHELL_THEMES` in `src/lib/themes.ts`); Rust only needs the ids and labels to
//! answer `themes list`, to validate `theme set <id>` and to build the voice grammar. The catalog is embedded from
//! `ipc/builtin-themes.json` and `tests/builtinThemesParity.test.mjs` pins it to the renderer list. Rust never
//! infers colours from it. Pure: no Tauri, no Win32.

use serde::Deserialize;
use std::sync::OnceLock;

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct BuiltinTheme {
    pub id: String,
    pub label: String,
}

const CATALOG_JSON: &str = include_str!("../ipc/builtin-themes.json");

/// The built-in themes in renderer order. An unreadable embedded catalog yields an empty list (the unit tests fail
/// on it) rather than a panic at runtime.
pub fn builtin_themes() -> &'static [BuiltinTheme] {
    static CATALOG: OnceLock<Vec<BuiltinTheme>> = OnceLock::new();
    CATALOG
        .get_or_init(|| serde_json::from_str(CATALOG_JSON).unwrap_or_default())
        .as_slice()
}

/// A theme id is known when it is built in or one of the saved custom ids. Exact, case-sensitive match.
pub fn is_known_theme(id: &str, custom_ids: &[String]) -> bool {
    builtin_themes().iter().any(|theme| theme.id == id)
        || custom_ids.iter().any(|saved| saved == id)
}
