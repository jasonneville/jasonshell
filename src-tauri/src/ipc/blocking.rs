//! Single helper for moving blocking command bodies off the IPC thread.
use std::panic::{catch_unwind, AssertUnwindSafe};

fn join_error(name: &'static str, error: impl std::fmt::Display) -> String {
    format!("{name} worker failed: {error}")
}

/// Runs a fallible blocking body on the runtime's blocking pool.
///
/// A panic inside the body is converted to an error string; it never poisons
/// shared state owned by the caller and never reaches the webview thread.
pub async fn run_blocking<T, F>(name: &'static str, work: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + 'static,
{
    match tauri::async_runtime::spawn_blocking(move || {
        catch_unwind(AssertUnwindSafe(work)).unwrap_or_else(|_| Err(format!("{name} panicked")))
    })
    .await
    {
        Ok(result) => result,
        Err(error) => Err(join_error(name, error)),
    }
}

/// [`run_blocking`] for bodies that already return a typed [`IpcError`]: the code (for
/// example `stale` for a lost compare-and-swap) survives instead of becoming `internal`.
pub async fn run_blocking_ipc<T, F>(name: &'static str, work: F) -> Result<T, crate::ipc::IpcError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, crate::ipc::IpcError> + Send + 'static,
{
    match tauri::async_runtime::spawn_blocking(move || {
        catch_unwind(AssertUnwindSafe(work))
            .unwrap_or_else(|_| Err(crate::ipc::IpcError::internal(format!("{name} panicked"))))
    })
    .await
    {
        Ok(result) => result,
        Err(error) => Err(crate::ipc::IpcError::internal(join_error(name, error))),
    }
}

/// Like [`run_blocking`] for bodies that cannot fail on their own.
pub async fn run_blocking_value<T, F>(name: &'static str, work: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    run_blocking(name, move || Ok(work())).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_blocking_flattens_ok_and_err() {
        tauri::async_runtime::block_on(async {
            assert_eq!(run_blocking("t", || Ok(3)).await, Ok(3));
            assert_eq!(
                run_blocking::<(), _>("t", || Err("boom".into())).await,
                Err("boom".to_string())
            );
            assert_eq!(run_blocking_value("t", || 7).await, Ok(7));
        });
    }

    #[test]
    fn run_blocking_maps_panics_to_errors_without_poisoning_the_pool() {
        tauri::async_runtime::block_on(async {
            let error = run_blocking::<(), _>("explode", || panic!("expected test panic"))
                .await
                .expect_err("panic must surface as an error");
            assert!(error.contains("explode"));
            assert_eq!(run_blocking("after", || Ok(1)).await, Ok(1));
        });
    }
}
