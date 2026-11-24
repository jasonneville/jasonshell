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
#[cfg(windows)]
pub mod native;
#[cfg(windows)]
pub mod native_registry;
#[cfg(windows)]
pub mod runtime;
pub mod save;
pub mod session;
#[allow(clippy::duplicate_mod)] // deliberate #[path] include: this tree is also compiled standalone by test/example crates
#[path = "../shutdown_workers.rs"]
pub(crate) mod shutdown_workers;
#[cfg(windows)]
pub mod windows;
