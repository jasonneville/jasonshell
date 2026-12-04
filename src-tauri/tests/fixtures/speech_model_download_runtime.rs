// Included ONLY inside speech_runtime::tests by the source owner (add next to the
// `speech_model_folder_runtime.rs` include!). Exercises the private download transaction
// `download_model_with` against the real SpeechRuntimeState; the network/disk install step
// and the ONNX loader are replaced by closures. Expected seam:
//
//   fn download_model_with<I, L, S>(state: &SpeechRuntimeState, install: I, load: L, on_disk: S)
//       -> Result<ImportModelResponse, String>
//   where I: FnOnce(&AtomicBool /*cancel*/, &mut dyn FnMut(&Path) -> Result<(), String> /*validate*/)
//             -> Result<PathBuf, String>,
//         L: FnOnce(&Path) -> Result<ParakeetTDT, String>, S: FnOnce() -> Option<&'static str>
//   SpeechRuntimeState::request_download_cancel(&self) -> bool   (true only while a download runs)
//   model_status(..).state == "downloading" while the install closure runs.
//   Admission, epoch bump, reset_unready, ImportReservation and notify_model are shared with import.
//   A cancel request followed by an Err from install is a cancellation: Ok(cancelled: true), no stored error.
fn dl_state_busy(state: &SpeechRuntimeState, condition: usize) {
    match condition {
        0 | 1 => {
            let mut inner = state.inner.lock().unwrap();
            inner.controller.start(std::time::Duration::ZERO).unwrap();
            if condition == 1 {
                inner
                    .controller
                    .stop(crate::speech::SpeechSessionNonce(1), std::time::Duration::from_millis(1))
                    .unwrap();
            }
        }
        2 => state.model_operation.lock().unwrap().importing = true,
        _ => state.shutting_down.store(true, std::sync::atomic::Ordering::Release),
    }
}

#[test]
fn speech_download_runtime_busy_states_reject_before_install_runs() {
    // Recording, transcribing, import in progress, shutting down.
    for condition in 0..4 {
        let state = SpeechRuntimeState::default();
        state.model_operation.lock().unwrap().epoch = 19;
        dl_state_busy(&state, condition);
        let installs = std::cell::Cell::new(0);
        let result = download_model_with(
            &state,
            |_, _| {
                installs.set(installs.get() + 1);
                Err("never".into())
            },
            |_| Err("never load".into()),
            || None,
        );
        assert!(result.err().unwrap().to_ascii_lowercase().contains("busy"), "condition {condition}");
        assert_eq!(installs.get(), 0, "no network or disk work when busy ({condition})");
        assert_eq!(state.model_operation.lock().unwrap().epoch, 19);
        assert_eq!(state.model_operation.lock().unwrap().importing, condition == 2);
        assert!(!state.request_download_cancel(), "no download is in flight");
    }
}

#[test]
fn speech_download_runtime_install_runs_under_reservation_reports_downloading_and_excludes_import() {
    let state = SpeechRuntimeState::default();
    state.model_operation.lock().unwrap().epoch = 4;
    let ran = std::cell::Cell::new(false);
    let result = download_model_with(
        &state,
        |cancel, _validate| {
            ran.set(true);
            assert!(state.model_operation.lock().unwrap().importing, "shares the import reservation");
            assert_eq!(state.model_operation.lock().unwrap().epoch, 5, "epoch bumped before work");
            assert_eq!(model_status(&state, None).unwrap().state, "downloading");
            assert!(state.commit.try_lock().is_ok(), "admission lock released during the transfer");
            assert!(!cancel.load(std::sync::atomic::Ordering::Acquire));
            // An import (either kind) cannot start while the download holds the reservation.
            for kind in [ModelImportKind::Archive, ModelImportKind::Folder] {
                let chooser = std::cell::Cell::new(0);
                let rejected = import_model_with(
                    &state,
                    kind,
                    || {
                        chooser.set(chooser.get() + 1);
                        Ok(None)
                    },
                    || panic!("no data"),
                    |_| Err("never".into()),
                    || None,
                );
                assert!(rejected.err().unwrap().to_ascii_lowercase().contains("busy"));
                assert_eq!(chooser.get(), 0);
            }
            // A second download is refused too.
            let second = download_model_with(&state, |_, _| panic!("no second install"), |_| Err("never".into()), || None);
            assert!(second.err().unwrap().to_ascii_lowercase().contains("busy"));
            // Cancel flips the flag the install step is watching.
            assert!(state.request_download_cancel());
            assert!(cancel.load(std::sync::atomic::Ordering::Acquire));
            Err("Download cancelled.".into())
        },
        |_| Err("never load".into()),
        || None,
    );
    assert!(ran.get());
    let response = result.expect("cancel is not an error");
    assert!(response.cancelled);
    assert_eq!(response.model.error, None, "cancellation stores no error");
    assert!(!state.model_operation.lock().unwrap().importing, "reservation released");
    assert_eq!(state.model_operation.lock().unwrap().epoch, 5);
    assert_eq!(model_status(&state, None).unwrap().state, "missing");
    assert!(!state.request_download_cancel(), "nothing left to cancel");
}

#[test]
fn speech_download_runtime_import_in_progress_blocks_download_without_clearing_owner() {
    let state = std::sync::Arc::new(SpeechRuntimeState::default());
    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
    let copied = std::sync::Arc::clone(&state);
    let join = std::thread::spawn(move || {
        import_model_with(
            &copied,
            ModelImportKind::Archive,
            || {
                entered_tx.send(()).unwrap();
                release_rx.recv_timeout(std::time::Duration::from_secs(3)).expect("bounded release");
                Ok(None)
            },
            || panic!("cancel resolves no data"),
            |_| Err("never".into()),
            || None,
        )
    });
    entered_rx.recv_timeout(std::time::Duration::from_secs(2)).expect("import admitted");
    let installs = std::cell::Cell::new(0);
    let rejected = download_model_with(
        &state,
        |_, _| {
            installs.set(installs.get() + 1);
            Err("never".into())
        },
        |_| Err("never".into()),
        || None,
    );
    assert!(rejected.err().unwrap().to_ascii_lowercase().contains("busy"));
    assert_eq!(installs.get(), 0);
    assert!(state.model_operation.lock().unwrap().importing, "import still owns the reservation");
    assert!(!state.request_download_cancel(), "cancel only targets a download");
    release_tx.send(()).unwrap();
    assert!(join.join().unwrap().unwrap().cancelled);
    assert!(!state.model_operation.lock().unwrap().importing);
}

#[test]
fn speech_download_runtime_failed_install_stores_error_releases_and_keeps_pool_unready() {
    let state = SpeechRuntimeState::default();
    let result = download_model_with(
        &state,
        |_, _| Err("Download failed. Check your connection and try again.".into()),
        |_| Err("never".into()),
        || None,
    );
    assert_eq!(result.err().as_deref(), Some("Download failed. Check your connection and try again."));
    assert!(!state.model_operation.lock().unwrap().importing);
    assert_eq!(state.model_pool.state(), PoolState::NotLoaded);
    let status = model_status(&state, None).unwrap();
    assert_eq!(status.state, "missing");
    assert_eq!(status.error.as_deref(), Some("Download failed. Check your connection and try again."));
    // Retryable at once.
    let again = download_model_with(&state, |_, _| Err("again".into()), |_| Err("never".into()), || None);
    assert_eq!(again.err().as_deref(), Some("again"));
}

#[test]
fn speech_download_runtime_loader_rejection_never_creates_a_ready_model() {
    let state = SpeechRuntimeState::default();
    let loads = std::cell::Cell::new(0);
    let result = download_model_with(
        &state,
        |_, validate| {
            // The install step validates the verified staging dir through the shared loader closure.
            validate(std::path::Path::new("staging"))?;
            Ok(std::path::PathBuf::from("model"))
        },
        |_| {
            loads.set(loads.get() + 1);
            Err("Model could not load.".into())
        },
        || None,
    );
    assert!(result.is_err());
    assert_eq!(loads.get(), 1);
    assert_eq!(state.model_pool.state(), PoolState::NotLoaded);
    assert_eq!(model_status(&state, None).unwrap().state, "missing");
    assert!(!state.model_operation.lock().unwrap().importing);
}

#[test]
fn speech_download_runtime_refuses_when_a_model_is_installed_unless_the_pool_failed() {
    let state = SpeechRuntimeState::default();
    let installs = std::cell::Cell::new(0);
    let refused = download_model_with(
        &state,
        |_, _| {
            installs.set(installs.get() + 1);
            Err("never".into())
        },
        |_| Err("never".into()),
        || Some("installed"),
    );
    assert!(refused.err().unwrap().to_ascii_lowercase().contains("already installed"));
    assert_eq!(installs.get(), 0);
    assert!(!state.model_operation.lock().unwrap().importing);
    // A failed load of the installed files may be repaired by downloading again.
    let LoadDecision::Start(ticket) = state.model_pool.begin_load() else {
        panic!("fresh pool starts a load");
    };
    state.model_pool.finish_load(ticket, Err(FailureKind::Failed));
    let allowed = download_model_with(&state, |_, _| Err("ran".into()), |_| Err("never".into()), || Some("installed"));
    assert_eq!(allowed.err().as_deref(), Some("ran"));
}

#[test]
fn speech_download_runtime_clears_old_errors_and_leaves_downloading_before_validation() {
    let state = SpeechRuntimeState::default();
    state.model_operation.lock().unwrap().error = Some("old failure".into());
    let result = download_model_with(
        &state,
        |_, validate| {
            assert_eq!(model_status(&state, None).unwrap().error, None, "admission clears the stale error");
            state.report_download(&crate::speech_model_download::DownloadProgress {
                received_bytes: 5,
                total_bytes: 5,
                file: "vocab.txt".into(),
            });
            assert_eq!(model_status(&state, None).unwrap().state, "downloading");
            let _ = validate(std::path::Path::new("staging"));
            let status = model_status(&state, None).unwrap();
            assert_eq!(status.state, "loading", "verifying, not downloading at 100%");
            assert!(status.download.is_none());
            Err("Model could not load.".into())
        },
        |_| Err("Model could not load.".into()),
        || None,
    );
    assert!(result.is_err());
}
