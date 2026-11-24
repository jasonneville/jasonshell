//! Addressing rule for Tauri events, with helpers for one or many labels.
//!
//! Every native event is addressed to a specific window label (`AnyLabel`), never
//! broadcast: a broadcast reaches every listener of that name in every webview, and
//! a listener registered without a target also receives events addressed elsewhere.
//! Renderers listen with `getCurrentWebviewWindow().listen` (see
//! `src/ipc/subscriptions.ts`), which matches `AnyLabel` deliveries to its own label.
//! A structured test (`ipc::emit_guard_tests`) forbids `.emit(` outside this module and
//! `EventTarget::Any` anywhere; a direct `.emit_to(label, ..)` is equivalent to [`to_label`].

use serde::Serialize;
use tauri::{Emitter, Runtime};

/// Sends `event` to the webview(s) labelled `label` only.
pub fn to_label<R, E, S>(emitter: &E, label: &str, event: &str, payload: S) -> tauri::Result<()>
where
    R: Runtime,
    E: Emitter<R>,
    S: Serialize + Clone,
{
    emitter.emit_to(label, event, payload)
}

/// Sends `event` to each label in turn (one targeted delivery per label, no broadcast).
pub fn to_labels<R, E, S>(
    emitter: &E,
    labels: &[&str],
    event: &str,
    payload: S,
) -> tauri::Result<()>
where
    R: Runtime,
    E: Emitter<R>,
    S: Serialize + Clone,
{
    let mut first_error = None;
    for label in labels {
        if let Err(error) = emitter.emit_to(*label, event, payload.clone()) {
            first_error.get_or_insert(error);
        }
    }
    first_error.map_or(Ok(()), Err)
}
