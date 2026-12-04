//! Runtime view of the generated window policy (`ipc/commands.json` `windows`).
//!
//! The Tauri capability files under `capabilities/generated/` are generated from
//! the same inventory, so this table and the ACL cannot drift. Commands that take
//! a `WebviewWindow` call [`authorize`] as defence in depth: a renderer that
//! somehow reached a command it holds no grant for is still refused here.

use super::IpcError;
use tauri::{Runtime, WebviewWindow};

include!(concat!(env!("OUT_DIR"), "/ipc_policy.rs"));

/// True when `label` matches a policy entry (exact, or a trailing `*` prefix glob).
pub fn label_matches(pattern: &str, label: &str) -> bool {
    match pattern.strip_suffix('*') {
        Some(prefix) => label.starts_with(prefix),
        None => pattern == label,
    }
}

/// Window labels allowed to call `command`, or `None` for an unknown command.
pub fn allowed_windows(command: &str) -> Option<&'static [&'static str]> {
    COMMAND_WINDOWS
        .binary_search_by(|(name, _)| (*name).cmp(command))
        .ok()
        .map(|index| COMMAND_WINDOWS[index].1)
}

/// The dynamic secondary-strip family. Its glob cannot encode the label grammar or liveness.
const SECONDARY_BAR_PREFIX: &str = "secondary-bar-";

/// A `secondary-bar-*` caller must be a well-formed label of a strip the registry owns (created by the registry and
/// not torn down; independent of its ABM registration); any other label passes.
fn secondary_bar_label_admitted(label: &str) -> bool {
    !label.starts_with(SECONDARY_BAR_PREFIX)
        || (crate::secondary_bars::is_secondary_bar_label(label)
            && crate::secondary_bars::is_live(label))
}

/// Checks a caller label against the generated policy.
pub fn authorize_label(label: &str, command: &'static str) -> Result<(), IpcError> {
    let allowed = secondary_bar_label_admitted(label)
        && allowed_windows(command)
            .is_some_and(|windows| windows.iter().any(|pattern| label_matches(pattern, label)));
    if allowed {
        Ok(())
    } else {
        Err(IpcError::unauthorized(format!(
            "Unauthorized caller for command {command}"
        )))
    }
}

/// Checks the calling webview against the generated policy.
pub fn authorize<R: Runtime>(
    window: &WebviewWindow<R>,
    command: &'static str,
) -> Result<(), IpcError> {
    authorize_label(window.label(), command)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn globs_match_prefixes_and_exact_labels_match_only_themselves() {
        assert!(label_matches("snip-overlay-*", "snip-overlay-7-m0"));
        assert!(!label_matches("snip-overlay-*", "snip-preview-7"));
        assert!(label_matches("top-bar", "top-bar"));
        assert!(!label_matches("top-bar", "top-bar2"));
    }

    #[test]
    fn unknown_commands_and_labels_are_refused() {
        assert!(allowed_windows("no_such_command").is_none());
        assert!(authorize_label("top-bar", "no_such_command").is_err());
        assert_eq!(
            authorize_label("unknown", "load_shell_settings")
                .expect_err("unknown label")
                .code,
            super::super::IpcErrorCode::Unauthorized
        );
    }

    #[test]
    fn secondary_bar_labels_need_the_grammar_and_a_live_strip() {
        // No strip is registered in a unit test: every concrete family label is refused.
        for label in [
            "secondary-bar-1",
            "secondary-bar-0",
            "secondary-bar-x",
            "secondary-bar-",
        ] {
            assert!(
                authorize_label(label, "subscribe_state").is_err(),
                "{label}"
            );
        }
        assert!(authorize_label("bottom-bar", "subscribe_state").is_ok());
    }

    #[test]
    fn table_is_sorted_for_binary_search() {
        assert!(COMMAND_WINDOWS.windows(2).all(|pair| pair[0].0 < pair[1].0));
    }
}
