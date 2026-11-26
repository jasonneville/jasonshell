//! Opt-in snipping primitives. Intentionally not registered in normal shell startup.
#[cfg(windows)]
pub mod capture;
#[cfg(windows)]
pub mod clipboard;
#[cfg(windows)]
pub mod clipboard_process;
#[cfg(windows)]
pub mod composition;
#[cfg(windows)]
pub mod coordinator;
#[cfg(windows)]
pub mod diagnostics;
#[cfg(windows)]
pub mod escape;
#[cfg(windows)]
pub mod foreground;
pub mod geometry;
#[allow(clippy::duplicate_mod)] // deliberate #[path] include: also compiled standalone by test/example crates
#[path = "../ipc/error.rs"]
pub mod ipc_error;
// Standalone test/example crates compile this tree without the main crate's modules, so the bounded-release
// helpers and the foreground comparison are included here too. Each copy is only used by this tree (the Escape
// policy is generic over `Into<bool>` so the main crate's own foreground type works with it).
#[cfg(windows)]
#[allow(clippy::duplicate_mod, dead_code)]
#[path = "../foreground_privilege.rs"]
pub(crate) mod foreground_privilege;
#[cfg(windows)]
pub mod native;
#[cfg(windows)]
pub mod native_registry;
#[cfg(windows)]
#[allow(clippy::duplicate_mod, dead_code)]
#[path = "../native_release.rs"]
pub(crate) mod native_release;
#[cfg(windows)]
pub mod runtime;
pub mod save;
pub mod session;
#[allow(clippy::duplicate_mod)] // deliberate #[path] include: this tree is also compiled standalone by test/example crates
#[path = "../shutdown_workers.rs"]
pub(crate) mod shutdown_workers;
#[cfg(windows)]
pub mod windows;
