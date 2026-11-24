//! Typed IPC error returned by every registered command.
//!
//! The frontend branches on [`IpcErrorCode`], never on English text. Inner
//! helpers may keep returning `Result<_, String>`: `From<String>` / `From<&str>`
//! classify those as [`IpcErrorCode::Internal`], and the central guards
//! (authorization, stale context, busy lanes, timeouts, validation) build the
//! precise code explicitly.
//!
//! This file is also `#[path]`-included by the standalone snipping tree, so it
//! must not name any other `crate::` module.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum IpcErrorCode {
    /// The request was made against an older context (generation, nonce, epoch).
    Stale,
    /// The calling window or session is not allowed to run the command.
    Unauthorized,
    /// The addressed object does not exist (any more).
    NotFound,
    /// A serialized lane or exclusive operation is already running.
    Busy,
    /// The request failed validation.
    Invalid,
    /// The operation was cancelled before it completed.
    Cancelled,
    /// A bounded wait elapsed.
    Timeout,
    /// File-system, process or OS call failed.
    Io,
    /// The backing service or feature is not available right now.
    Unavailable,
    /// Anything not classified more precisely.
    Internal,
}

impl IpcErrorCode {
    pub const ALL: [Self; 10] = [
        Self::Stale,
        Self::Unauthorized,
        Self::NotFound,
        Self::Busy,
        Self::Invalid,
        Self::Cancelled,
        Self::Timeout,
        Self::Io,
        Self::Unavailable,
        Self::Internal,
    ];
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct IpcError {
    pub code: IpcErrorCode,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<BTreeMap<String, String>>,
}

impl IpcError {
    pub fn new(code: IpcErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            details: None,
        }
    }

    pub fn with_detail(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.details
            .get_or_insert_with(BTreeMap::new)
            .insert(key.into(), value.into());
        self
    }

    pub fn stale(message: impl Into<String>) -> Self {
        Self::new(IpcErrorCode::Stale, message)
    }
    pub fn unauthorized(message: impl Into<String>) -> Self {
        Self::new(IpcErrorCode::Unauthorized, message)
    }
    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(IpcErrorCode::NotFound, message)
    }
    pub fn busy(message: impl Into<String>) -> Self {
        Self::new(IpcErrorCode::Busy, message)
    }
    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new(IpcErrorCode::Invalid, message)
    }
    pub fn cancelled(message: impl Into<String>) -> Self {
        Self::new(IpcErrorCode::Cancelled, message)
    }
    pub fn timeout(message: impl Into<String>) -> Self {
        Self::new(IpcErrorCode::Timeout, message)
    }
    pub fn io(message: impl Into<String>) -> Self {
        Self::new(IpcErrorCode::Io, message)
    }
    pub fn unavailable(message: impl Into<String>) -> Self {
        Self::new(IpcErrorCode::Unavailable, message)
    }
    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(IpcErrorCode::Internal, message)
    }
}

impl fmt::Display for IpcError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for IpcError {}

impl From<String> for IpcError {
    fn from(message: String) -> Self {
        Self::internal(message)
    }
}

impl From<&str> for IpcError {
    fn from(message: &str) -> Self {
        Self::internal(message)
    }
}

impl From<&String> for IpcError {
    fn from(message: &String) -> Self {
        Self::internal(message.as_str())
    }
}

/// Lets `Result<_, String>` helpers propagate a guard's error with `?` (the code
/// is dropped there; only the outermost command boundary keeps it).
impl From<IpcError> for String {
    fn from(error: IpcError) -> Self {
        error.message
    }
}

impl PartialEq<str> for IpcError {
    fn eq(&self, other: &str) -> bool {
        self.message == other
    }
}

impl PartialEq<&str> for IpcError {
    fn eq(&self, other: &&str) -> bool {
        self.message == *other
    }
}

impl PartialEq<String> for IpcError {
    fn eq(&self, other: &String) -> bool {
        &self.message == other
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serializes_camel_case_code_and_omits_empty_details() {
        let value = serde_json::to_value(IpcError::stale("old")).expect("serialize");
        assert_eq!(
            value,
            serde_json::json!({"code": "stale", "message": "old"})
        );
        let detailed = IpcError::busy("busy").with_detail("lane", "snip");
        let value = serde_json::to_value(detailed).expect("serialize");
        assert_eq!(value["details"]["lane"], "snip");
    }

    #[test]
    fn plain_strings_are_internal_and_display_is_the_bare_message() {
        let error: IpcError = "boom".into();
        assert_eq!(error.code, IpcErrorCode::Internal);
        assert_eq!(error.to_string(), "boom");
        assert_eq!(String::from(IpcError::timeout("slow")), "slow");
    }

    #[test]
    fn every_code_has_a_distinct_wire_name() {
        let names: std::collections::BTreeSet<String> = IpcErrorCode::ALL
            .iter()
            .map(|code| serde_json::to_value(code).expect("serialize").to_string())
            .collect();
        assert_eq!(names.len(), IpcErrorCode::ALL.len());
    }
}
