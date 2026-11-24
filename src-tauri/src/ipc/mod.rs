//! IPC command execution policy.
//!
//! Command inventory lives in `src-tauri/ipc/commands.json` (the single source of
//! truth read by `build.rs`). This module holds the runtime half of the policy:
//!
//! * [`blocking::run_blocking`] runs blocking work (I/O, COM, child processes,
//!   cross-process messages, clipboard, sleeps) off the webview/main thread.
//! * [`main_thread::run_on_main`] hops back to the UI thread for window work that
//!   must be atomic (one closure per phase), with a bounded wait and a cancel flag.
//! * [`lane::KeyedLane`] serializes ordering-sensitive command streams;
//!   [`lane::Coalescer`] gives value streams latest-wins semantics.
//! * [`workers`] owns the persistent short-job COM workers (one pumping STA, one
//!   MTA) and the bounded per-call interactive STA threads used for `ShellExecute`.
//!
//! # Command execution
//!
//! Commands are `async` by default and wrap their blocking body in
//! `run_blocking`. A command is allowed to stay a synchronous (main-thread)
//! command only when `commands.json` carries `"thread": "main"` with a reason in
//! one of three categories: `window-geometry` (touches window state under a lock
//! that is also taken on the main thread), `in-memory` (pure state, no I/O), or
//! `timing-critical` (ordering or native UI-thread affinity). A `blocking_exempt`
//! note documents the rare, reviewed exception where a command still touches a
//! blocking primitive.
//!
//! # COM apartments
//!
//! * Short, non-interactive COM work (shell links, icon extraction) runs on the
//!   persistent STA worker ([`workers::sta`]); callers wait with a bound.
//! * Anything that can show UI and wait on the user (`ShellExecute` with UAC,
//!   SmartScreen, Open With, property sheets, URL handlers) uses
//!   [`workers::run_interactive`]: its own bounded STA thread that pumps messages,
//!   so one open prompt never stalls an unrelated launch. Property sheets pass
//!   `SEE_MASK_NOASYNC` so the pumping thread stays alive until the sheet closes.
//! * Functions that need COM and may be called from a bare pool thread are
//!   self-apartmented (`launchers::resolved_shortcut_target_path` hops to the STA
//!   worker itself).
//!
//! # Lock <-> main-thread audit
//!
//! Two directions deadlock, and both are audited:
//!
//! 1. A worker must never hold a lock while calling a Tauri window getter/setter
//!    or `run_on_main_thread` if that same lock is ever taken on the main thread,
//!    because the call blocks until the main thread answers.
//! 2. A main-thread command (or a closure handed to `run_on_main`) must never take
//!    a lock that a worker holds across such a call.
//!
//! The inventory guard enforces (2) for the long-held locks listed in
//! `LONG_HELD_LOCKS` (`native_lane`, `SETTINGS_WRITE_LOCK`). Audited locks:
//!
//! * `task_gallery::native_lane`: held by worker threads (show, hide, activate,
//!   sync) across window getters and `hide_gallery_and_reset`. **Never taken on the
//!   main thread**: the gallery context-menu popup runs on the UI thread, and when
//!   it closes unfocused it pins the session nonce and spawns the async hide path,
//!   which takes the lane on a worker.
//! * `SettingsStore` entry lock and `SETTINGS_WRITE_LOCK`: workers only (writers and
//!   `load_fresh`); `show_command_panel` reads the cache pointer, never the write
//!   lock, and no window call happens under either.
//! * `TaskPreviewRuntimeState` mutex: taken by main-thread preview closures and by
//!   workers; it is only held for pointer/counter updates, never across a window
//!   call (the final publish checks it once, then releases it).
//! * `quick_launch_panel` session state: taken on the UI thread (show/hide
//!   closures, one turn each) and by workers for validation; no window call is made
//!   with it held.
//! * Stack popup state / pins write lock: pins lock is worker-only and is never
//!   held across window calls; popup runtime state is main-thread only.
//! * Terminal session registry mutex: held only for map access, never across PTY
//!   I/O or window calls.
//! * `workers` queue mutex: held only to push/pop one job, never while a job runs.
//! * Quick command runs mutex: held for child bookkeeping only; stdin writes
//!   happen on the quick-command lane with the mutex released.
//!
//! Anything not on this list does not interact with the main thread.
#[cfg(windows)]
pub mod bindings;
pub mod blocking;
pub mod emit;
pub mod policy;
pub mod relay;
pub mod wire;
pub use crate::snipping::ipc_error as error;
pub use error::{IpcError, IpcErrorCode};
#[cfg(test)]
mod auth_guard_tests;
#[cfg(test)]
mod emit_guard_tests;
#[cfg(test)]
mod inventory_guard_tests;
pub mod lane;
pub mod main_thread;
#[cfg(windows)]
pub mod workers;
