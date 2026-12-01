// Included ONLY inside speech_runtime::tests by source owner. Actual private
// State/transaction/installer; chooser + Err-only loader replace native boundaries.
const FOLDER_RUNTIME_FILES: [&str; 3] = ["encoder-model.int8.onnx", "decoder_joint-model.int8.onnx", "vocab.txt"];
const FOLDER_RUNTIME_BYTES: [&[u8]; 3] = [b"owned encoder", b"owned decoder", b"owned vocabulary"];
static FOLDER_RUNTIME_NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
struct FolderRuntimeFixture(std::path::PathBuf);
impl FolderRuntimeFixture {
    fn new() -> Self {
        let path = std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap()).join("Temp/opencode")
            .join(format!("speech-runtime-folder-{}-{}", std::process::id(), FOLDER_RUNTIME_NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
        std::fs::create_dir(&path).unwrap(); Self(path)
    }
    fn data(&self) -> std::path::PathBuf { self.0.join("shared-app-data") }
    fn source(&self) -> std::path::PathBuf {
        let path = self.0.join("source"); std::fs::create_dir(&path).unwrap();
        for (name, bytes) in FOLDER_RUNTIME_FILES.iter().zip(FOLDER_RUNTIME_BYTES) { std::fs::write(path.join(name), bytes).unwrap(); } path
    }
    fn archive(&self) -> std::path::PathBuf {
        let path = self.0.join("synthetic.tar"); let mut tar = tar::Builder::new(std::fs::File::create(&path).unwrap());
        for (name, bytes) in FOLDER_RUNTIME_FILES.iter().zip(FOLDER_RUNTIME_BYTES) {
            let mut header = tar::Header::new_gnu(); header.set_size(bytes.len() as u64); header.set_mode(0o600); header.set_cksum();
            tar.append_data(&mut header, name, bytes).unwrap();
        }
        tar.finish().unwrap(); path
    }
    fn no_writes(&self) { assert!(!self.data().exists(), "cancel/rejection must not even create app-data root"); }
    fn no_staging(&self) {
        assert!(std::fs::read_dir(self.data().join("speech-models")).unwrap().all(|entry| !entry.unwrap().file_name().to_string_lossy().starts_with("staging-")));
    }
}
impl Drop for FolderRuntimeFixture { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); } }
#[derive(Default)]
struct FolderRuntimeCounts {
    chooser: std::cell::Cell<usize>, data: std::cell::Cell<usize>, loader: std::cell::Cell<usize>, probe: std::cell::Cell<usize>,
}
impl FolderRuntimeCounts {
    // `probe` counts the on-disk status probe, which runs only for a completed (ok) import.
    fn assert(&self, expected: [usize; 4]) { assert_eq!([self.chooser.get(), self.data.get(), self.loader.get(), self.probe.get()], expected); }
}
// Seeds the lazy pool: 0 = never loaded, 1 = load in flight (ticket returned), 2 = failed load.
fn folder_runtime_seed_pool(state: &SpeechRuntimeState, seed: usize) -> Option<LoadTicket> {
    if seed == 0 { return None; }
    let LoadDecision::Start(ticket) = state.model_pool.begin_load() else { panic!("fresh pool starts a load") };
    if seed == 1 { return Some(ticket); }
    state.model_pool.finish_load(ticket, Err(FailureKind::Failed));
    None
}
fn folder_runtime_readback(path: &std::path::Path) {
    for (name, bytes) in FOLDER_RUNTIME_FILES.iter().zip(FOLDER_RUNTIME_BYTES) { assert_eq!(std::fs::read(path.join(name)).unwrap(), bytes); }
}
fn folder_runtime_epoch(state: &SpeechRuntimeState) -> u64 { state.model_operation.lock().unwrap().epoch }
fn folder_runtime_missing(state: &SpeechRuntimeState) {
    assert_eq!(state.model_pool.state(), PoolState::NotLoaded);
    assert_eq!(model_status(state, None).unwrap().state, "missing");
    assert!(!state.model_operation.lock().unwrap().importing);
}
#[test]
fn speech_folder_runtime_busy_rejects_both_kinds_before_all_dependencies() {
    // The pool-InUse refusal needs a leased real model, which cannot be built here; it is
    // covered by `import_is_refused_while_in_use_and_hands_the_model_back` in speech_model_pool.
    for kind in [ModelImportKind::Archive, ModelImportKind::Folder] { for condition in 0..4 {
        let f = FolderRuntimeFixture::new(); let state = SpeechRuntimeState::default(); let counts = FolderRuntimeCounts::default();
        state.model_operation.lock().unwrap().epoch = 19;
        match condition {
            0 | 1 => { let mut inner = state.inner.lock().unwrap(); inner.controller.start(std::time::Duration::ZERO).unwrap();
                if condition == 1 { inner.controller.stop(crate::speech::SpeechSessionNonce(1), std::time::Duration::from_millis(1)).unwrap(); } },
            2 => state.model_operation.lock().unwrap().importing = true,
            _ => state.shutting_down.store(true, std::sync::atomic::Ordering::Release),
        }
        let result = import_model_with(&state, kind,
            || { counts.chooser.set(counts.chooser.get()+1); Ok(None) },
            || { counts.data.set(counts.data.get()+1); Ok(f.data()) },
            |_| { counts.loader.set(counts.loader.get()+1); Err("never create synthetic Ready".into()) },
            || { counts.probe.set(counts.probe.get()+1); None });
        assert!(result.err().unwrap().to_ascii_lowercase().contains("busy")); counts.assert([0,0,0,0]); f.no_writes();
        assert_eq!(folder_runtime_epoch(&state), 19); assert_eq!(state.model_operation.lock().unwrap().importing, condition == 2);
    }}
}
#[test]
fn speech_folder_runtime_cancel_both_kinds_resets_invalidated_pool_and_releases_once() {
    for kind in [ModelImportKind::Archive, ModelImportKind::Folder] { for pool in 0..3 {
        let f = FolderRuntimeFixture::new(); let state = SpeechRuntimeState::default(); let counts = FolderRuntimeCounts::default();
        let _in_flight = folder_runtime_seed_pool(&state, pool);
        { let mut op = state.model_operation.lock().unwrap(); op.epoch = 9; op.error = Some("existing error".into()); }
        let response = import_model_with(&state, kind,
            || { counts.chooser.set(counts.chooser.get()+1); assert!(state.model_operation.lock().unwrap().importing);
                assert_eq!(folder_runtime_epoch(&state), 10); assert!(state.commit.try_lock().is_ok()); Ok(None) },
            || { counts.data.set(counts.data.get()+1); Ok(f.data()) },
            |_| { counts.loader.set(counts.loader.get()+1); Err("never called".into()) },
            || { assert!(!state.model_operation.lock().unwrap().importing); assert!(state.commit.try_lock().is_ok()); counts.probe.set(counts.probe.get()+1); None }).unwrap();
        assert!(response.cancelled); assert_eq!(response.model.state, "missing"); counts.assert([1,0,0,1]); f.no_writes();
        assert_eq!(folder_runtime_epoch(&state), 10); assert_eq!(response.model.error.as_deref(), Some("existing error")); folder_runtime_missing(&state);
    }}
}
#[test]
fn speech_folder_runtime_chooser_error_releases_without_resolving_data_or_loading() {
    for kind in [ModelImportKind::Archive, ModelImportKind::Folder] {
        let f = FolderRuntimeFixture::new(); let state = SpeechRuntimeState::default(); let counts = FolderRuntimeCounts::default();
        let result = import_model_with(&state, kind,
            || { counts.chooser.set(counts.chooser.get()+1); Err("owned chooser error".into()) },
            || { counts.data.set(counts.data.get()+1); Ok(f.data()) },
            |_| { counts.loader.set(counts.loader.get()+1); Err("never called".into()) }, || { counts.probe.set(counts.probe.get()+1); None });
        assert_eq!(result.err().as_deref(), Some("owned chooser error")); counts.assert([1,0,0,0]); f.no_writes();
        assert_eq!(folder_runtime_epoch(&state), 1); folder_runtime_missing(&state);
        assert_eq!(model_status(&state, None).unwrap().error.as_deref(), Some("owned chooser error"));
    }
}
#[test]
fn speech_folder_runtime_data_error_occurs_only_after_selection_and_releases() {
    for kind in [ModelImportKind::Archive, ModelImportKind::Folder] {
        let f = FolderRuntimeFixture::new(); let source = f.source(); let state = SpeechRuntimeState::default(); let counts = FolderRuntimeCounts::default();
        let result = import_model_with(&state, kind,
            || { counts.chooser.set(counts.chooser.get()+1); Ok(Some(source.clone())) },
            || { counts.data.set(counts.data.get()+1); Err("owned app-data error".into()) },
            |_| { counts.loader.set(counts.loader.get()+1); Err("never called".into()) }, || { counts.probe.set(counts.probe.get()+1); None });
        assert_eq!(result.err().as_deref(), Some("owned app-data error")); counts.assert([1,1,0,0]); f.no_writes();
        folder_runtime_readback(&source); folder_runtime_missing(&state); assert_eq!(folder_runtime_epoch(&state), 1);
        assert_eq!(model_status(&state, None).unwrap().error.as_deref(), Some("owned app-data error"));
    }
}
fn folder_runtime_loader_failure(kind: ModelImportKind) {
    let f = FolderRuntimeFixture::new(); let source = f.source(); let archive = f.archive();
    // Baseline disk publication only; callback Ok here NEVER creates runtime Ready.
    let old = crate::speech_model_install::install_archive(&archive, &f.data(), crate::speech_model_install::InstallLimits::default(), |_| Ok(())).unwrap();
    let chosen = match kind { ModelImportKind::Archive => archive.clone(), ModelImportKind::Folder => source.clone() };
    let original_archive = std::fs::read(&archive).unwrap(); let state = SpeechRuntimeState::default(); let counts = FolderRuntimeCounts::default();
    let _in_flight = folder_runtime_seed_pool(&state, 1);
    let result = import_model_with(&state, kind,
        || { counts.chooser.set(counts.chooser.get()+1); Ok(Some(chosen)) },
        || { counts.data.set(counts.data.get()+1); Ok(f.data()) },
        |stage| { counts.loader.set(counts.loader.get()+1); assert!(stage.starts_with(f.data())); assert_ne!(stage, source); assert_ne!(stage, old);
            folder_runtime_readback(stage); assert_eq!(std::fs::read_dir(stage).unwrap().count(), 3);
            assert_eq!(crate::speech_model_install::resolve_installed_model(&f.data()), Some(old.clone()));
            assert!(state.commit.try_lock().is_ok()); assert_eq!(state.model_pool.state(), PoolState::NotLoaded); Err("deliberate synthetic ONNX rejection".into()) },
        || { counts.probe.set(counts.probe.get()+1); None });
    let error = result.err().expect("synthetic loader cannot report Ready"); assert!(!error.is_empty()); counts.assert([1,1,1,0]);
    assert_eq!(model_status(&state, None).unwrap().error.as_deref(), Some(error.as_str())); folder_runtime_missing(&state);
    assert_eq!(folder_runtime_epoch(&state), 1); assert_eq!(crate::speech_model_install::resolve_installed_model(&f.data()), Some(old.clone()));
    folder_runtime_readback(&old); folder_runtime_readback(&source); assert_eq!(std::fs::read(archive).unwrap(), original_archive); f.no_staging();
    assert_eq!(std::fs::read_dir(f.data().join("speech-models")).unwrap().count(), 1);
}
#[test]
fn speech_folder_runtime_folder_loader_failure_preserves_prior_disk_generation() { folder_runtime_loader_failure(ModelImportKind::Folder); }
#[test]
fn speech_folder_runtime_archive_loader_failure_preserves_prior_disk_generation() { folder_runtime_loader_failure(ModelImportKind::Archive); }

// RAII release/join prevents an assertion failure from stranding the owned worker.
struct FolderRuntimeWorker {
    release: Option<std::sync::mpsc::Sender<()>>,
    join: Option<std::thread::JoinHandle<()>>,
}
impl Drop for FolderRuntimeWorker { fn drop(&mut self) {
    if let Some(tx) = self.release.take() { let _ = tx.send(()); }
    if let Some(join) = self.join.take() { let _ = join.join(); }
} }
fn folder_runtime_exclusive(first: ModelImportKind, second: ModelImportKind) {
    let f = FolderRuntimeFixture::new(); let state = std::sync::Arc::new(SpeechRuntimeState::default());
    let (entered_tx, entered_rx) = std::sync::mpsc::channel(); let (release_tx, release_rx) = std::sync::mpsc::channel();
    let retries = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)); let copied = std::sync::Arc::clone(&state); let retried = std::sync::Arc::clone(&retries);
    let join = std::thread::spawn(move || {
        let result = import_model_with(&copied, first,
            || { entered_tx.send(()).unwrap(); release_rx.recv_timeout(std::time::Duration::from_secs(3)).expect("bounded chooser release"); Ok(None) },
            || panic!("cancel must not resolve data"), |_| Err("cancel must not load".into()),
            || { retried.fetch_add(1, std::sync::atomic::Ordering::Relaxed); None });
        assert!(result.unwrap().cancelled);
    });
    let mut worker = FolderRuntimeWorker { release: Some(release_tx), join: Some(join) };
    entered_rx.recv_timeout(std::time::Duration::from_secs(2)).expect("actual chooser entered after admission");
    assert!(state.model_operation.lock().unwrap().importing); assert_eq!(folder_runtime_epoch(&state), 1);
    let counts = FolderRuntimeCounts::default(); let rejected = import_model_with(&state, second,
        || { counts.chooser.set(counts.chooser.get()+1); Ok(None) }, || { counts.data.set(counts.data.get()+1); Ok(f.data()) },
        |_| { counts.loader.set(counts.loader.get()+1); Err("never called".into()) }, || { counts.probe.set(counts.probe.get()+1); None });
    assert!(rejected.err().unwrap().to_ascii_lowercase().contains("busy")); counts.assert([0,0,0,0]);
    assert!(state.model_operation.lock().unwrap().importing); assert_eq!(folder_runtime_epoch(&state), 1);
    worker.release.take().unwrap().send(()).unwrap(); worker.join.take().unwrap().join().unwrap();
    assert_eq!(retries.load(std::sync::atomic::Ordering::Relaxed), 1); folder_runtime_missing(&state); f.no_writes();
}
#[test]
fn speech_folder_runtime_folder_reservation_blocks_archive_without_clearing_owner() { folder_runtime_exclusive(ModelImportKind::Folder, ModelImportKind::Archive); }
#[test]
fn speech_folder_runtime_archive_reservation_blocks_folder_without_clearing_owner() { folder_runtime_exclusive(ModelImportKind::Archive, ModelImportKind::Folder); }
#[test]
fn speech_folder_runtime_unwind_releases_admission_and_retries_without_disk() {
    for kind in [ModelImportKind::Archive, ModelImportKind::Folder] {
        let f = FolderRuntimeFixture::new(); let state = SpeechRuntimeState::default(); let retry = std::cell::Cell::new(0);
        let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| import_model_with(&state, kind,
            || -> Result<Option<std::path::PathBuf>, String> { panic!("owned chooser unwind") },
            || panic!("unwind must not resolve data"), |_| Err("never load".into()), || { retry.set(retry.get()+1); None })));
        assert!(panic.is_err()); assert_eq!(retry.get(), 0); assert_eq!(folder_runtime_epoch(&state), 1); folder_runtime_missing(&state); f.no_writes();
    }
}
#[test]
fn speech_folder_runtime_stale_error_warmup_cannot_overwrite_cancel_or_failed_import() {
    for failed in [false, true] {
        let f = FolderRuntimeFixture::new(); let state = SpeechRuntimeState::default();
        { let mut op = state.model_operation.lock().unwrap(); op.epoch = 23; op.source = Some("installed"); op.error = Some("retained error".into()); }
        let ticket = folder_runtime_seed_pool(&state, 1).unwrap();
        let retry = std::cell::Cell::new(0);
        let result = import_model_with(&state, ModelImportKind::Folder,
            || if failed { Err("owned failed import".into()) } else { Ok(None) },
            || panic!("no data on failure/cancel"), |_| Err("never load".into()), || { retry.set(retry.get()+1); None });
        assert_eq!(result.is_err(), failed); assert_eq!(retry.get(), usize::from(!failed)); assert_eq!(folder_runtime_epoch(&state), 24);
        let before = model_status(&state, None).unwrap();
        finish_model_load(&state, ticket, 23, Some("bundled"), Err(FailureKind::Failed));
        let after = model_status(&state, None).unwrap(); assert_eq!((after.state, after.source, after.error), (before.state, before.source, before.error));
        folder_runtime_missing(&state); f.no_writes();
    }
}

#[test]
fn speech_pre_model_backlog_accepts_up_to_exactly_the_cap_and_refuses_one_sample_more() {
    let mut window = StreamingWindow::default();
    window.accept(vec![1.0; MAX_BUFFERED_SAMPLES - 1].into_boxed_slice()).expect("below the cap");
    window.accept(vec![2.0; 1].into_boxed_slice()).expect("exactly at the cap is accepted");
    assert_eq!((window.sample_count, window.backlog_samples), (MAX_BUFFERED_SAMPLES, MAX_BUFFERED_SAMPLES));
    assert_eq!(window.accept(vec![3.0; 1].into_boxed_slice()), Err(SpeechFailure::StateRace));
    assert_eq!(window.accept(Vec::new().into_boxed_slice()), Ok(()), "an empty segment adds nothing and never overflows");
    assert_eq!((window.sample_count, window.backlog_samples, window.backlog.len()), (MAX_BUFFERED_SAMPLES, MAX_BUFFERED_SAMPLES, 3));
}

#[test]
fn speech_pre_model_backlog_refusal_keeps_earlier_audio_in_order_for_the_tail_flush() {
    let mut window = StreamingWindow::default();
    let half = MAX_BUFFERED_SAMPLES / 2;
    window.accept(vec![1.0; half].into_boxed_slice()).unwrap();
    window.accept(vec![2.0; MAX_BUFFERED_SAMPLES - half].into_boxed_slice()).unwrap();
    assert!(window.accept(vec![9.0; 2].into_boxed_slice()).is_err());
    window.flush_tail();
    let firsts: Vec<f32> = window.pending.iter().map(|segment| segment[0]).collect();
    assert_eq!(firsts, vec![1.0, 2.0], "refused audio never displaces or reorders accepted audio");
    assert!(window.backlog.is_empty() && window.backlog_samples == 0);
    assert_eq!(window.new_segments, 2);
    assert_eq!(window.sample_count, MAX_BUFFERED_SAMPLES);
}

#[test]
fn speech_pre_model_backlog_cap_covers_a_full_recording_plus_two_tail_segments() {
    assert_eq!(MAX_BUFFERED_SAMPLES, MAX_RECORDING_DURATION.as_secs() as usize * TARGET_RATE as usize + 2 * SEGMENT_SAMPLES);
    assert!(MAX_BUFFERED_SAMPLES >= WINDOW_SEGMENTS * SEGMENT_SAMPLES, "the cap can always hold a full window");
}

// ---------- window / overlap / tail ordering with a recording fake transcriber ----------

type FakeCalls = std::cell::RefCell<Vec<(Vec<f32>, bool)>>;

/// Records every window as (segment markers, final) and appends one token per window.
fn fake_transcriber<'a>(
    calls: &'a FakeCalls,
    fail_on_call: Option<usize>,
) -> impl FnMut(&VecDeque<Box<[f32]>>, &mut String, bool) -> Result<(), SpeechFailure> + 'a {
    move |segments, transcript, final_window| {
        let index = calls.borrow().len();
        calls.borrow_mut().push((segments.iter().map(|segment| segment[0]).collect(), final_window));
        if fail_on_call == Some(index) {
            return Err(SpeechFailure::AsrFailed);
        }
        transcript.push_str(&format!("w{index} "));
        Ok(())
    }
}

fn marker_segment(index: usize) -> Box<[f32]> {
    vec![index as f32].into_boxed_slice()
}

fn markers(range: std::ops::Range<usize>) -> Vec<f32> {
    range.map(|index| index as f32).collect()
}

/// Live path: every segment is processed as it arrives. Replay path: everything is buffered
/// first (model still loading), then processed once. Both then close with the same tail.
fn run_window(total: usize, tail: usize, live: bool) -> (Vec<(Vec<f32>, bool)>, String, usize) {
    let calls = FakeCalls::default();
    let mut transcribe = fake_transcriber(&calls, None);
    let mut window = StreamingWindow::default();
    for index in 0..total {
        window.accept(marker_segment(index)).unwrap();
        if live {
            window.process(&mut transcribe).unwrap();
        }
    }
    window.process(&mut transcribe).unwrap();
    for index in total..total + tail {
        window.accept(marker_segment(index)).unwrap();
    }
    window.flush_tail();
    if window.new_segments > 0 || !window.pending.is_empty() {
        window.transcribe(&mut transcribe, true).unwrap();
    }
    let transcript = window.transcript.clone();
    let sample_count = window.sample_count;
    drop(transcribe);
    (calls.into_inner(), transcript, sample_count)
}

#[test]
fn speech_backlog_replay_equals_live_streaming_for_the_same_segments() {
    for (total, tail) in [(0, 0), (3, 0), (WINDOW_SEGMENTS - 1, 2), (WINDOW_SEGMENTS, 0), (WINDOW_SEGMENTS + 7, 3), (200, 5), (400, 1)] {
        let live = run_window(total, tail, true);
        let replay = run_window(total, tail, false);
        assert_eq!(live, replay, "live and replayed streaming diverged for total={total} tail={tail}");
        assert_eq!(live.2, total + tail);
    }
}

#[test]
fn speech_window_with_odd_tail_overlaps_sixteen_segments_into_one_final_window() {
    let (calls, transcript, _) = run_window(WINDOW_SEGMENTS + 7, 3, false);
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0], (markers(0..WINDOW_SEGMENTS), false));
    // 16 overlap segments (48..64), then the 7 segments that arrived after the window, then the 3 tail ones.
    assert_eq!(calls[1], (markers(WINDOW_SEGMENTS - OVERLAP_SEGMENTS..WINDOW_SEGMENTS + 10), true));
    assert_eq!(transcript, "w0 w1 ");
}

#[test]
fn speech_exactly_one_full_window_is_transcribed_once_mid_stream_then_finalised_on_its_overlap() {
    let calls = FakeCalls::default();
    let mut transcribe = fake_transcriber(&calls, None);
    let mut window = StreamingWindow::default();
    for index in 0..WINDOW_SEGMENTS {
        window.accept(marker_segment(index)).unwrap();
    }
    window.process(&mut transcribe).unwrap();
    assert_eq!(calls.borrow().len(), 1);
    assert_eq!(calls.borrow()[0], (markers(0..WINDOW_SEGMENTS), false));
    assert_eq!(window.pending.len(), OVERLAP_SEGMENTS);
    assert_eq!(window.new_segments, 0, "overlap alone is not new audio");
    assert!(window.backlog.is_empty() && window.backlog_samples == 0);
    window.process(&mut transcribe).unwrap();
    assert_eq!(calls.borrow().len(), 1, "an idle process call never re-transcribes");
}

#[test]
fn speech_second_window_starts_after_forty_eight_new_segments_and_keeps_order() {
    let (calls, _, _) = run_window(WINDOW_SEGMENTS + (WINDOW_SEGMENTS - OVERLAP_SEGMENTS), 0, true);
    assert_eq!(calls.len(), 3, "two mid-stream windows plus the final overlap window");
    assert_eq!(calls[1], (markers(WINDOW_SEGMENTS - OVERLAP_SEGMENTS..2 * WINDOW_SEGMENTS - OVERLAP_SEGMENTS), false));
    assert!(calls[2].1);
    assert_eq!(calls[2].0, markers(2 * WINDOW_SEGMENTS - 2 * OVERLAP_SEGMENTS..2 * WINDOW_SEGMENTS - OVERLAP_SEGMENTS));
}

#[test]
fn speech_transcriber_error_mid_window_stops_processing_and_keeps_the_earlier_transcript() {
    let calls = FakeCalls::default();
    let mut transcribe = fake_transcriber(&calls, Some(1));
    let mut window = StreamingWindow::default();
    for index in 0..2 * WINDOW_SEGMENTS {
        window.accept(marker_segment(index)).unwrap();
    }
    assert_eq!(window.process(&mut transcribe), Err(SpeechFailure::AsrFailed));
    assert_eq!(calls.borrow().len(), 2, "no window runs after the failing one");
    assert_eq!(window.transcript, "w0 ");
    assert!(!window.backlog.is_empty(), "unprocessed audio is not silently discarded");
    assert_eq!(window.backlog_samples, window.backlog.iter().map(|segment| segment.len()).sum::<usize>());
}

// ---------- buffering wait while the model loads ----------

type FakePool = std::sync::Arc<crate::speech_model_pool::ModelPool<u32>>;

fn fake_pool() -> FakePool {
    crate::speech_model_pool::ModelPool::new(std::sync::Arc::new(crate::speech_model_pool::SystemClock::new()))
}

fn begin(pool: &FakePool) -> LoadTicket {
    match pool.begin_load() {
        LoadDecision::Start(ticket) => ticket,
        _ => panic!("expected the single-flight winner"),
    }
}

fn buffering_wait<'a>(
    cancelled: &'a (dyn Fn() -> bool + Sync),
    finalization_timeout: Duration,
) -> BufferingWait<'a> {
    BufferingWait { cancelled, now: &Instant::now, finalization_timeout, poll_slice: Duration::from_millis(10) }
}

fn no_cancel() -> bool {
    false
}

fn no_reload() -> Result<(), SpeechFailure> {
    panic!("the model was not unloaded; no reload expected")
}

fn buffering_run(
    pool: &FakePool,
    intake: &BoundedIntake,
    receiver: &Receiver<WorkerMessage>,
    window: &mut StreamingWindow,
    wait: BufferingWait<'_>,
    reload: &mut dyn FnMut() -> Result<(), SpeechFailure>,
) -> Result<u32, SpeechFailure> {
    acquire_with_buffering(pool, intake, receiver, window, wait, reload).map(|lease| *lease)
}

fn new_intake() -> (BoundedIntake, Receiver<WorkerMessage>) {
    BoundedIntake::prepared(SpeechSessionNonce(1), 1)
}

#[test]
fn speech_segments_queue_during_load_and_all_arrive_in_capture_order() {
    let pool = fake_pool();
    let ticket = begin(&pool);
    let (intake, receiver) = new_intake();
    let mut window = StreamingWindow::default();
    let sent = 40usize;
    std::thread::scope(|scope| {
        scope.spawn(|| {
            for index in 0..sent {
                assert_eq!(intake.try_send_now(marker_segment(index)), IntakeResult::Accepted);
                std::thread::sleep(Duration::from_millis(3));
            }
            pool.finish_load(ticket, Ok(11));
        });
        let model = buffering_run(&pool, &intake, &receiver, &mut window, buffering_wait(&no_cancel, FINALIZATION_TIMEOUT), &mut no_reload).unwrap();
        assert_eq!(model, 11);
    });
    while let Ok(WorkerMessage::Segment(segment)) = receiver.try_recv() {
        window.accept(segment).unwrap();
    }
    let order: Vec<f32> = window.backlog.iter().map(|segment| segment[0]).collect();
    assert_eq!(order, markers(0..sent), "nothing lost, nothing reordered, buffered plus still-queued");
    assert_eq!(window.sample_count, sent);
}

#[test]
fn speech_wait_has_no_deadline_while_recording_and_a_late_model_still_arrives() {
    let pool = fake_pool();
    let ticket = begin(&pool);
    let (intake, receiver) = new_intake();
    let mut window = StreamingWindow::default();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(Duration::from_millis(250));
            pool.finish_load(ticket, Ok(5));
        });
        // Finalization limit 50 ms is far shorter than the load: it must not apply while input is open.
        let result = buffering_run(&pool, &intake, &receiver, &mut window, buffering_wait(&no_cancel, Duration::from_millis(50)), &mut no_reload);
        assert_eq!(result, Ok(5));
    });
}

#[test]
fn speech_finalization_deadline_counts_from_input_close_not_from_press() {
    let pool = fake_pool();
    let _ticket = begin(&pool);
    let (intake, receiver) = new_intake();
    let mut window = StreamingWindow::default();
    let began = Instant::now();
    let closed_after = Duration::from_millis(200);
    let result = std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(closed_after);
            assert!(intake.first_close(InputCloseReason::Finish));
        });
        buffering_run(&pool, &intake, &receiver, &mut window, buffering_wait(&no_cancel, Duration::from_millis(150)), &mut no_reload)
    });
    assert_eq!(result, Err(SpeechFailure::Timeout));
    assert!(began.elapsed() >= closed_after + Duration::from_millis(130), "deadline = close time + limit, took {:?}", began.elapsed());
    assert!(began.elapsed() < Duration::from_secs(3));
}

#[test]
fn speech_already_closed_input_times_out_after_the_limit_and_keeps_buffering_until_then() {
    for reason in [InputCloseReason::Finish, InputCloseReason::RecordingCap] {
        let pool = fake_pool();
        let _ticket = begin(&pool);
        let (intake, receiver) = new_intake();
        assert_eq!(intake.try_send_now(marker_segment(0)), IntakeResult::Accepted);
        intake.first_close(reason);
        let mut window = StreamingWindow::default();
        let result = buffering_run(&pool, &intake, &receiver, &mut window, buffering_wait(&no_cancel, Duration::from_millis(60)), &mut no_reload);
        assert_eq!(result, Err(SpeechFailure::Timeout), "{reason:?} is not a cancel");
        assert_eq!(window.sample_count, 1, "audio queued before the timeout was still drained");
    }
}

#[test]
fn speech_each_cancel_reason_ends_the_wait_with_state_race() {
    for reason in [InputCloseReason::Cancel, InputCloseReason::Shutdown, InputCloseReason::SafeFailure] {
        let pool = fake_pool();
        let _ticket = begin(&pool);
        let (intake, receiver) = new_intake();
        intake.first_close(reason);
        assert!(intake_cancelled(&intake));
        let mut window = StreamingWindow::default();
        let cancelled = || intake_cancelled(&intake);
        let began = Instant::now();
        let result = buffering_run(&pool, &intake, &receiver, &mut window, buffering_wait(&cancelled, FINALIZATION_TIMEOUT), &mut no_reload);
        assert_eq!(result, Err(SpeechFailure::StateRace), "{reason:?}");
        assert!(began.elapsed() < Duration::from_secs(2), "{reason:?} must not wait for the finalization limit");
    }
    for reason in [InputCloseReason::Finish, InputCloseReason::RecordingCap] {
        let (intake, _receiver) = new_intake();
        intake.first_close(reason);
        assert!(!intake_cancelled(&intake), "{reason:?} still wants a transcript");
    }
    let (intake, _receiver) = new_intake();
    assert!(!intake_cancelled(&intake));
}

#[test]
fn speech_process_shutdown_flag_and_pool_shutdown_both_cancel_the_wait() {
    let pool = fake_pool();
    let _ticket = begin(&pool);
    let (intake, receiver) = new_intake();
    let mut window = StreamingWindow::default();
    let flag = std::sync::atomic::AtomicBool::new(false);
    let cancelled = || flag.load(Ordering::SeqCst);
    let result = std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(Duration::from_millis(40));
            flag.store(true, Ordering::SeqCst);
        });
        buffering_run(&pool, &intake, &receiver, &mut window, buffering_wait(&cancelled, FINALIZATION_TIMEOUT), &mut no_reload)
    });
    assert_eq!(result, Err(SpeechFailure::StateRace));
    drop(pool.shutdown());
    let result = buffering_run(&pool, &intake, &receiver, &mut window, buffering_wait(&no_cancel, FINALIZATION_TIMEOUT), &mut no_reload);
    assert_eq!(result, Err(SpeechFailure::StateRace), "a shut-down pool ends the wait");
}

#[test]
fn speech_idle_unload_between_press_and_acquire_reloads_exactly_once() {
    let pool = fake_pool();
    let (intake, receiver) = new_intake();
    let mut window = StreamingWindow::default();
    let reloads = std::cell::Cell::new(0);
    let mut reload = || {
        reloads.set(reloads.get() + 1);
        let ticket = begin(&pool);
        pool.finish_load(ticket, Ok(21));
        Ok(())
    };
    let result = buffering_run(&pool, &intake, &receiver, &mut window, buffering_wait(&no_cancel, FINALIZATION_TIMEOUT), &mut reload);
    assert_eq!(result, Ok(21));
    assert_eq!(reloads.get(), 1);
}

#[test]
fn speech_persistent_load_failure_after_reload_terminates_with_the_safe_code_without_looping() {
    for kind in [FailureKind::Failed, FailureKind::Missing] {
        let pool = fake_pool();
        let (intake, receiver) = new_intake();
        let mut window = StreamingWindow::default();
        let reloads = std::cell::Cell::new(0);
        let mut reload = || {
            reloads.set(reloads.get() + 1);
            let ticket = begin(&pool);
            pool.finish_load(ticket, Err(kind));
            Ok(())
        };
        let result = buffering_run(&pool, &intake, &receiver, &mut window, buffering_wait(&no_cancel, FINALIZATION_TIMEOUT), &mut reload);
        assert_eq!(result, Err(SpeechFailure::ModelLoadFailed), "{kind:?}");
        assert_eq!(reloads.get(), 1, "{kind:?}: a failed load is retried by the next press, not by the wait");
    }
}

#[test]
fn speech_reload_refusal_propagates_its_failure() {
    let pool = fake_pool();
    let (intake, receiver) = new_intake();
    let mut window = StreamingWindow::default();
    let mut reload = || Err(SpeechFailure::ModelLoadFailed);
    let result = buffering_run(&pool, &intake, &receiver, &mut window, buffering_wait(&no_cancel, FINALIZATION_TIMEOUT), &mut reload);
    assert_eq!(result, Err(SpeechFailure::ModelLoadFailed));
}

#[test]
fn speech_load_failure_while_waiting_and_a_busy_pool_both_map_to_model_load_failed() {
    let pool = fake_pool();
    let ticket = begin(&pool);
    let (intake, receiver) = new_intake();
    let mut window = StreamingWindow::default();
    let result = std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(Duration::from_millis(40));
            pool.finish_load(ticket, Err(FailureKind::Missing));
        });
        buffering_run(&pool, &intake, &receiver, &mut window, buffering_wait(&no_cancel, FINALIZATION_TIMEOUT), &mut no_reload)
    });
    assert_eq!(result, Err(SpeechFailure::ModelLoadFailed));

    let busy = fake_pool();
    let ticket = begin(&busy);
    busy.finish_load(ticket, Ok(1));
    let _held = busy.acquire(AcquireWait { deadline: None, cancelled: &no_cancel }).unwrap();
    let result = buffering_run(&busy, &intake, &receiver, &mut window, buffering_wait(&no_cancel, FINALIZATION_TIMEOUT), &mut no_reload);
    assert_eq!(result, Err(SpeechFailure::ModelLoadFailed), "a leased model is never shared");
}

#[test]
fn speech_buffering_over_the_cap_fails_closed_and_exactly_at_the_cap_succeeds() {
    // One oversized segment while the model is still loading: refused, not unbounded growth.
    let pool = fake_pool();
    let _ticket = begin(&pool);
    let (intake, receiver) = new_intake();
    assert_eq!(intake.try_send_now(vec![0.0; MAX_BUFFERED_SAMPLES + 1].into_boxed_slice()), IntakeResult::Accepted);
    let mut window = StreamingWindow::default();
    let result = buffering_run(&pool, &intake, &receiver, &mut window, buffering_wait(&no_cancel, FINALIZATION_TIMEOUT), &mut no_reload);
    assert_eq!(result, Err(SpeechFailure::StateRace));
    assert_eq!(window.sample_count, 0, "the refused segment is not counted");

    let pool = fake_pool();
    let ticket = begin(&pool);
    let (intake, receiver) = new_intake();
    assert_eq!(intake.try_send_now(vec![0.0; MAX_BUFFERED_SAMPLES].into_boxed_slice()), IntakeResult::Accepted);
    let mut window = StreamingWindow::default();
    let result = std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(Duration::from_millis(60));
            pool.finish_load(ticket, Ok(8));
        });
        buffering_run(&pool, &intake, &receiver, &mut window, buffering_wait(&no_cancel, FINALIZATION_TIMEOUT), &mut no_reload)
    });
    assert_eq!(result, Ok(8));
    assert_eq!(window.backlog_samples, MAX_BUFFERED_SAMPLES);
}

// ---------- unload right after a session ----------

#[test]
fn speech_idle_fallback_unload_is_sixty_seconds_now_that_sessions_unload_themselves() {
    assert_eq!(MODEL_IDLE_UNLOAD, Duration::from_secs(60));
}

#[test]
fn speech_press_after_a_session_end_unload_reloads_exactly_once_and_never_loops() {
    // Session N ends: model leased, released, then unloaded by the session-end hook.
    let pool = fake_pool();
    let ticket = begin(&pool);
    pool.finish_load(ticket, Ok(1));
    let lease = pool.acquire(AcquireWait { deadline: None, cancelled: &no_cancel }).unwrap();
    lease.release();
    drop(pool.unload_now().expect("session end unloads the unleased model"));
    assert_eq!(pool.state(), PoolState::NotLoaded);
    // Session N+1: the waiting worker finds NotLoaded and reloads once.
    let (intake, receiver) = new_intake();
    let mut window = StreamingWindow::default();
    let reloads = std::cell::Cell::new(0);
    let mut reload = || {
        reloads.set(reloads.get() + 1);
        let ticket = begin(&pool);
        pool.finish_load(ticket, Ok(2));
        Ok(())
    };
    let result = buffering_run(&pool, &intake, &receiver, &mut window, buffering_wait(&no_cancel, FINALIZATION_TIMEOUT), &mut reload);
    assert_eq!(result, Ok(2));
    assert_eq!(reloads.get(), 1);
}

#[test]
fn speech_session_end_unload_cannot_rob_a_newer_session_that_already_holds_the_lease() {
    let pool = fake_pool();
    let ticket = begin(&pool);
    pool.finish_load(ticket, Ok(3));
    // Session N+1 acquired the model before session N's tail ran its unload.
    let newer = pool.acquire(AcquireWait { deadline: None, cancelled: &no_cancel }).unwrap();
    assert!(pool.unload_now().is_none());
    assert_eq!(*newer, 3, "newer session keeps a live model");
    newer.release();
    assert_eq!(pool.state(), PoolState::Ready);
}

// ---------- unload_after_session seam ----------

fn ready_pool(model: u32) -> FakePool {
    let pool = fake_pool();
    let ticket = begin(&pool);
    pool.finish_load(ticket, Ok(model));
    pool
}

#[test]
fn speech_unload_after_session_runs_publish_then_allowed_then_unload_in_order() {
    let pool = ready_pool(1);
    let log = std::cell::RefCell::new(Vec::<&str>::new());
    let (result, retired) = unload_after_session(
        &pool,
        || { log.borrow_mut().push("publish"); assert_eq!(pool.state(), PoolState::Ready, "model still loaded during publish"); 7 },
        || { log.borrow_mut().push("allowed"); assert_eq!(pool.state(), PoolState::Ready, "allowed() is evaluated before unload"); true },
    );
    assert_eq!(*log.borrow(), vec!["publish", "allowed"]);
    assert_eq!(result, 7);
    assert!(retired.is_some_and(|retired| !retired.is_empty()));
    assert_eq!(pool.state(), PoolState::NotLoaded);
}

#[test]
fn speech_unload_after_session_keeps_the_model_when_not_allowed_and_still_runs_publish() {
    let pool = ready_pool(1);
    let published = std::cell::Cell::new(0);
    let (_, retired) = unload_after_session(&pool, || published.set(published.get() + 1), || false);
    assert_eq!(published.get(), 1);
    assert!(retired.is_none());
    assert_eq!(pool.state(), PoolState::Ready);
}

#[test]
fn speech_unload_after_session_returns_ok_and_err_results_unchanged_and_unloads_for_both() {
    for outcome in [Ok(5u8), Err(SpeechFailure::AsrFailed)] {
        let pool = ready_pool(1);
        let (result, retired) = unload_after_session(&pool, || outcome, || true);
        assert_eq!(result, outcome);
        assert!(retired.is_some(), "failure sessions unload too: {outcome:?}");
        assert_eq!(pool.state(), PoolState::NotLoaded);
    }
}

#[test]
fn speech_unload_after_session_never_unloads_a_leased_or_unready_pool() {
    let pool = ready_pool(1);
    let lease = pool.acquire(AcquireWait { deadline: None, cancelled: &no_cancel }).unwrap();
    let (_, retired) = unload_after_session(&pool, || (), || true);
    assert!(retired.is_none());
    assert_eq!(pool.state(), PoolState::InUse);
    lease.release();
    assert_eq!(pool.state(), PoolState::Ready);

    let loading = fake_pool();
    let ticket = begin(&loading);
    let (_, retired) = unload_after_session(&loading, || (), || true);
    assert!(retired.is_none());
    assert_eq!(loading.state(), PoolState::Loading);
    assert!(matches!(loading.finish_load(ticket, Ok(2)), crate::speech_model_pool::FinishOutcome::Installed));

    let empty = fake_pool();
    assert!(unload_after_session(&empty, || (), || true).1.is_none());
}

#[test]
fn speech_unload_after_session_evaluates_allowed_only_after_publish_finished() {
    // A newer press that lands during publish must be seen by allowed().
    let pool = ready_pool(1);
    let publish_done = std::cell::Cell::new(false);
    let (_, retired) = unload_after_session(
        &pool,
        || publish_done.set(true),
        || { assert!(publish_done.get(), "allowed() ran before publish completed"); false },
    );
    assert!(retired.is_none());
}

#[test]
fn speech_unload_after_session_propagates_a_publish_panic_without_unloading() {
    // Documents the contract: a panicking publish propagates and nothing is unloaded here
    // (the pool keeps the model; the 60 s idle fallback reclaims it).
    let pool = ready_pool(1);
    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        unload_after_session(&pool, || -> () { panic!("publish unwinds") }, || true)
    }));
    assert!(panicked.is_err());
    assert_eq!(pool.state(), PoolState::Ready);
}

// ---------- session_end_unload_allowed seam ----------

const END_NONCE: SpeechSessionNonce = SpeechSessionNonce(1);

fn state_in(phase: &str) -> SpeechRuntimeState {
    let state = SpeechRuntimeState::default();
    {
        let mut inner = state.inner.lock().unwrap();
        let now = std::time::Duration::from_millis(1);
        match phase {
            "idle" => {}
            "recording" => { inner.controller.start(now).unwrap(); }
            "transcribing" => { inner.controller.start(now).unwrap(); inner.controller.stop(END_NONCE, now).unwrap(); }
            "copied" => { inner.controller.start(now).unwrap(); inner.controller.stop(END_NONCE, now).unwrap(); inner.controller.complete_copied(END_NONCE, now).unwrap(); }
            "error" => { inner.controller.start(now).unwrap(); inner.controller.stop(END_NONCE, now).unwrap(); inner.controller.complete_error(END_NONCE, now).unwrap(); }
            "command-done" => { inner.controller.start(now).unwrap(); inner.controller.stop(END_NONCE, now).unwrap();
                inner.controller.complete_command(END_NONCE, now, crate::voice_command::VoiceFeedback::Error).unwrap(); }
            other => panic!("unknown phase {other}"),
        }
    }
    state
}

#[test]
fn speech_session_end_unload_is_allowed_for_idle_and_every_terminal_state_of_its_own_session() {
    for phase in ["idle", "copied", "error", "command-done"] {
        let state = state_in(phase);
        assert!(session_end_unload_allowed(&state, END_NONCE), "{phase}");
    }
}

#[test]
fn speech_session_end_unload_is_allowed_while_the_ending_session_is_itself_recording_or_transcribing() {
    // fail_recording_session / early failure exits can run while the controller still shows this nonce.
    for phase in ["recording", "transcribing"] {
        let state = state_in(phase);
        assert!(session_end_unload_allowed(&state, END_NONCE), "{phase}");
    }
}

#[test]
fn speech_session_end_unload_is_denied_when_a_newer_session_is_recording_or_transcribing() {
    for phase in ["recording", "transcribing"] {
        let state = state_in(phase);
        assert!(!session_end_unload_allowed(&state, SpeechSessionNonce(0)), "older nonce vs {phase}");
        assert!(!session_end_unload_allowed(&state, SpeechSessionNonce(99)), "other nonce vs {phase}");
    }
    // Real back-to-back: session 1 finished (Copied), session 2 pressed.
    let state = state_in("copied");
    {
        let mut inner = state.inner.lock().unwrap();
        inner.controller.start(std::time::Duration::from_millis(2)).unwrap();
        assert_eq!(inner.controller.status().nonce, Some(SpeechSessionNonce(2)));
    }
    assert!(!session_end_unload_allowed(&state, END_NONCE), "session 1's tail must not unload for session 2");
    assert!(session_end_unload_allowed(&state, SpeechSessionNonce(2)), "session 2's own tail may");
}

#[test]
fn speech_session_end_unload_is_denied_during_shutdown_or_with_a_poisoned_lock() {
    let state = state_in("copied");
    state.shutting_down.store(true, std::sync::atomic::Ordering::Release);
    assert!(!session_end_unload_allowed(&state, END_NONCE));

    let state = std::sync::Arc::new(state_in("copied"));
    let poisoner = std::sync::Arc::clone(&state);
    assert!(std::thread::spawn(move || { let _guard = poisoner.inner.lock().unwrap(); panic!("poison inner"); }).join().is_err());
    assert!(!session_end_unload_allowed(&state, END_NONCE));
}

#[test]
fn speech_session_end_unload_ignores_generation_bumps_from_cancel_without_a_newer_session() {
    // cancel / invalidate / recover_failed_stop_with bump the generation but start no session:
    // a generation == nonce check would wrongly keep the model loaded after an error or cancel.
    let state = state_in("error");
    state.generation.store(END_NONCE.0 + 5, std::sync::atomic::Ordering::Release);
    assert!(session_end_unload_allowed(&state, END_NONCE));
    let state = state_in("idle");
    state.invalidate();
    assert!(session_end_unload_allowed(&state, END_NONCE));
}

// An active `inner.capture` cannot be constructed here: `Capture` owns a live CPAL stream.
// The `capture.is_some()` arm of the predicate is therefore asserted only by code review.

// ---------- load guard ----------

#[test]
fn speech_load_guard_panic_then_next_use_loads_again_and_can_succeed() {
    let state = Arc::new(SpeechRuntimeState::default());
    let guard = guarded_load(&state);
    assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
        let _guard = guard;
        panic!("loader panic mid-load");
    }))
    .is_err());
    assert_eq!(state.model_pool.state(), PoolState::Failed(FailureKind::Failed));
    let status = model_status(&state, Some("installed")).unwrap();
    assert_eq!(status.state, "error");
    assert!(status.error.is_some());
    // The retry is a new single-flight winner; its own guard publishes the new result.
    let retry = guarded_load(&state);
    assert_eq!(state.model_pool.state(), PoolState::Loading);
    retry.finish(Err(FailureKind::Missing));
    assert_eq!(state.model_pool.state(), PoolState::Failed(FailureKind::Missing));
    assert!(matches!(state.model_pool.begin_load(), LoadDecision::Start(_)));
}

#[test]
fn speech_load_guard_publishes_at_most_once_even_when_finished_then_dropped() {
    let state = Arc::new(SpeechRuntimeState::default());
    let published = std::cell::Cell::new(0);
    let LoadDecision::Start(ticket) = state.model_pool.begin_load() else { panic!("fresh pool") };
    let guard = LoadGuard::new(ticket, |_, _| published.set(published.get() + 1));
    guard.finish(Err(FailureKind::Failed));
    assert_eq!(published.get(), 1, "finish consumes the guard; its drop must not publish again");
    let other = SpeechRuntimeState::default();
    let LoadDecision::Start(ticket) = other.model_pool.begin_load() else { panic!("fresh pool") };
    drop(LoadGuard::new(ticket, |_, _| published.set(published.get() + 1)));
    assert_eq!(published.get(), 2, "an unfinished guard publishes exactly once on drop");
}
