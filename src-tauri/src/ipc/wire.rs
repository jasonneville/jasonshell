//! Wire helpers for integers that may exceed JavaScript's 2^53 safe range.
//!
//! Decision record for 64-bit fields in the bindings: counters, revisions,
//! request ids, byte sizes, durations and epoch-millisecond timestamps stay far
//! below 2^53 and are exported with an explicit `specta_typescript::Number`
//! override. A value that can exceed it must travel as a string in a wire-only DTO,
//! never by changing the serde form of a struct that is also persisted.

use serde::{Deserialize, Serialize};

/// A `u64` counter, id, revision or byte size that stays far below 2^53, so the
/// bindings expose it as a JS `number` (explicit, reviewed override).
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, specta::Type,
)]
#[serde(transparent)]
pub struct SafeU64(#[specta(type = specta_typescript::Number)] pub u64);

/// A `usize` count or offset exposed as a JS `number` (same reasoning as [`SafeU64`]).
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, specta::Type,
)]
#[serde(transparent)]
pub struct SafeUsize(#[specta(type = specta_typescript::Number)] pub usize);
