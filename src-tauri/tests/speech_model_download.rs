//! One-click speech model download core. No network: every byte comes from an injected
//! `ModelFetcher`. The module under test must depend only on std, sha2 and
//! `crate::speech_model_install` (no tauri / AppHandle), exactly like the installer tests.
//!
//! Expected API of `src-tauri/src/speech_model_download.rs`:
//!   MANIFEST: Manifest { repo, revision, files: &'static [ManifestFile] }
//!   ManifestFile { name, size, sha256 }       Manifest::url(&self, name) -> String
//!   MAX_REDIRECTS: usize (= 5)                redirect_allowed(url: &str, hop: usize) -> bool
//!   MAX_FILE_BYTES / MAX_TOTAL_BYTES: u64     ProgressThrottle::new(min_interval, min_percent)
//!                                             ProgressThrottle::should_emit(&mut self, now, received, total) -> bool
//!   trait ModelFetcher { fn fetch(&self, url: &str, sink: &mut dyn Write, cancel: &AtomicBool)
//!                         -> Result<(), FetchError>; }
//!   FetchError { Cancelled, Aborted, Network(String) }
//!   DownloadProgress { received_bytes, total_bytes, file: String }
//!   DownloadError { Cancelled, Fetch(String), SizeMismatch{file}, Overrun{file}, HashMismatch{file},
//!                   Limit, Install(String) }  (Debug + Display)
//!   download_and_install(fetcher, manifest, app_data, cancel, on_progress, validate) -> Result<PathBuf, DownloadError>
#[path = "../src/speech_model_download.rs"]
mod speech_model_download;
#[path = "../src/speech_model_install.rs"]
mod speech_model_install;

use sha2::{Digest, Sha256};
use speech_model_download::{
    download_and_install, redirect_allowed, DownloadError, DownloadProgress, FetchError, Manifest,
    ManifestFile, ModelFetcher, ProgressThrottle, MANIFEST, MAX_FILE_BYTES, MAX_REDIRECTS,
    MAX_TOTAL_BYTES,
};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
        Mutex,
    },
    time::{Duration, Instant},
};

const FILES: [&str; 3] = [
    "encoder-model.int8.onnx",
    "decoder_joint-model.int8.onnx",
    "vocab.txt",
];
const BYTES: [&[u8]; 3] = [
    b"synthetic encoder bytes, long enough to span several chunks",
    b"synthetic decoder bytes also spanning several chunks of data",
    b"synthetic vocabulary",
];
static NEXT: AtomicU64 = AtomicU64::new(0);

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "jasonshell-download-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        Self(root)
    }
    fn data(&self) -> PathBuf {
        self.0.join("app-local-data")
    }
    /// Names left under `speech-models` (empty when the root was never created).
    fn leftovers(&self) -> Vec<String> {
        fs::read_dir(self.data().join("speech-models"))
            .map(|dir| {
                dir.map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn sha(bytes: &[u8]) -> &'static str {
    let hex: String = Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    Box::leak(hex.into_boxed_str())
}

fn manifest_with(sizes: [u64; 3], hashes: [&'static str; 3]) -> &'static Manifest {
    let files: Vec<ManifestFile> = (0..3)
        .map(|i| ManifestFile {
            name: FILES[i],
            size: sizes[i],
            sha256: hashes[i],
        })
        .collect();
    Box::leak(Box::new(Manifest {
        repo: "owner/repo",
        revision: "0123456789abcdef0123456789abcdef01234567",
        files: Box::leak(files.into_boxed_slice()),
    }))
}

fn manifest_for(bytes: [&[u8]; 3]) -> &'static Manifest {
    manifest_with(
        [
            bytes[0].len() as u64,
            bytes[1].len() as u64,
            bytes[2].len() as u64,
        ],
        [sha(bytes[0]), sha(bytes[1]), sha(bytes[2])],
    )
}

/// Scripted network. `served` maps a file name to the bytes it will stream.
struct Fake {
    served: HashMap<String, Vec<u8>>,
    chunk: usize,
    requested: Mutex<Vec<String>>,
    /// Bytes the sink accepted (Ok) across the whole run.
    accepted: AtomicU64,
    sink_refusals: AtomicUsize,
    chunks_written: AtomicUsize,
    cancel_after_chunks: Option<usize>,
    /// false = a fetcher that never looks at `cancel` itself: the sink must still refuse.
    cooperative: bool,
    network_error_at_chunk: Option<usize>,
}
impl Fake {
    fn serving(bytes: [&[u8]; 3]) -> Self {
        Self {
            served: FILES
                .iter()
                .zip(bytes)
                .map(|(n, b)| (n.to_string(), b.to_vec()))
                .collect(),
            chunk: 7,
            requested: Mutex::new(Vec::new()),
            accepted: AtomicU64::new(0),
            sink_refusals: AtomicUsize::new(0),
            chunks_written: AtomicUsize::new(0),
            cancel_after_chunks: None,
            cooperative: true,
            network_error_at_chunk: None,
        }
    }
    fn requested(&self) -> Vec<String> {
        self.requested.lock().unwrap().clone()
    }
}
impl ModelFetcher for Fake {
    fn fetch(
        &self,
        url: &str,
        sink: &mut dyn Write,
        cancel: &AtomicBool,
    ) -> Result<(), FetchError> {
        self.requested.lock().unwrap().push(url.to_owned());
        let name = url.rsplit('/').next().unwrap();
        let body = self.served.get(name).expect("unknown file requested");
        for piece in body.chunks(self.chunk) {
            if self.cooperative && cancel.load(Ordering::Acquire) {
                return Err(FetchError::Cancelled);
            }
            let index = self.chunks_written.fetch_add(1, Ordering::AcqRel);
            if self.network_error_at_chunk == Some(index) {
                return Err(FetchError::Network("connection reset".into()));
            }
            match sink.write_all(piece) {
                Ok(()) => {
                    self.accepted
                        .fetch_add(piece.len() as u64, Ordering::AcqRel);
                }
                Err(_) => {
                    self.sink_refusals.fetch_add(1, Ordering::AcqRel);
                    return Err(FetchError::Aborted);
                }
            }
            if self.cancel_after_chunks == Some(index + 1) {
                cancel.store(true, Ordering::Release);
            }
        }
        Ok(())
    }
}

fn run(
    fake: &Fake,
    manifest: &Manifest,
    fx: &Fixture,
    cancel: &AtomicBool,
) -> (Result<PathBuf, DownloadError>, Vec<DownloadProgress>, usize) {
    let mut progress = Vec::new();
    let validated = Cell::new(0);
    let result = download_and_install(
        fake,
        manifest,
        &fx.data(),
        cancel,
        &mut |p| progress.push(p),
        |_dir: &Path| {
            validated.set(validated.get() + 1);
            Ok(())
        },
    );
    (result, progress, validated.get())
}

// ---- manifest -----------------------------------------------------------------------------

#[test]
fn manifest_pins_the_repo_a_full_commit_revision_and_exactly_the_three_required_files() {
    assert_eq!(MANIFEST.repo, "istupakov/parakeet-tdt-0.6b-v2-onnx");
    assert_eq!(
        MANIFEST.revision.len(),
        40,
        "pin a full commit sha, never a branch"
    );
    assert!(MANIFEST
        .revision
        .bytes()
        .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')));
    let names: Vec<_> = MANIFEST.files.iter().map(|f| f.name).collect();
    assert_eq!(names, FILES);
    for file in MANIFEST.files {
        assert!(file.size > 0, "{} needs a pinned size", file.name);
        assert_eq!(file.sha256.len(), 64, "{} needs a pinned sha256", file.name);
        assert!(
            file.sha256
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')),
            "lowercase hex"
        );
        assert!(file.size <= MAX_FILE_BYTES);
    }
    assert!(MANIFEST.files.iter().map(|f| f.size).sum::<u64>() <= MAX_TOTAL_BYTES);
}

#[test]
fn caps_never_exceed_the_archive_installer_limits() {
    let limits = speech_model_install::InstallLimits::default();
    assert!(MAX_FILE_BYTES <= limits.max_file_bytes);
    assert!(MAX_TOTAL_BYTES <= limits.max_total_bytes);
}

#[test]
fn urls_use_the_pinned_revision_never_main() {
    for file in MANIFEST.files {
        assert_eq!(
            MANIFEST.url(file.name),
            format!(
                "https://huggingface.co/istupakov/parakeet-tdt-0.6b-v2-onnx/resolve/{}/{}",
                MANIFEST.revision, file.name
            )
        );
        assert!(!MANIFEST.url(file.name).contains("/main/"));
    }
}

#[test]
fn download_requests_exactly_the_manifest_urls_in_order() {
    let fx = Fixture::new();
    let manifest = manifest_for(BYTES);
    let fake = Fake::serving(BYTES);
    let (result, _, _) = run(&fake, manifest, &fx, &AtomicBool::new(false));
    result.unwrap();
    let expected: Vec<String> = FILES.iter().map(|f| manifest.url(f)).collect();
    assert_eq!(fake.requested(), expected);
    assert!(expected[0].contains("0123456789abcdef0123456789abcdef01234567"));
}

// ---- redirect policy ----------------------------------------------------------------------

#[test]
fn redirect_policy_allow_deny_table() {
    let allow = [
        "https://huggingface.co/istupakov/x/resolve/abc/vocab.txt",
        "https://HuggingFace.co/x",
        "https://huggingface.co:443/x",
        "https://cdn-lfs.huggingface.co/repos/ab/cd?sig=1",
        "https://cdn-lfs-us-1.hf.co/repos/x",
        "https://cas-bridge.xethub.hf.co/xet-bridge-us/x",
    ];
    let deny = [
        ("http://huggingface.co/x", "http downgrade"),
        ("http://cdn-lfs.hf.co/x", "http downgrade on cdn"),
        (
            "https://evilhuggingface.co/x",
            "suffix without dot boundary",
        ),
        (
            "https://huggingface.co.evil.com/x",
            "allowed name as a subdomain label",
        ),
        (
            "https://evil.com/huggingface.co",
            "allowed name in the path",
        ),
        (
            "https://evil.com/?u=https://huggingface.co",
            "allowed name in the query",
        ),
        ("https://nothf.co/x", "hf.co suffix without dot boundary"),
        (
            "https://x.evilhf.co/x",
            "hf.co suffix without dot boundary 2",
        ),
        ("https://user@huggingface.co/x", "userinfo"),
        ("https://user:pw@cdn.hf.co/x", "userinfo with password"),
        (
            "https://huggingface.co@evil.com/x",
            "userinfo that looks like the host",
        ),
        ("https://127.0.0.1/x", "ip literal"),
        ("https://[::1]/x", "ipv6 literal"),
        ("ftp://huggingface.co/x", "other scheme"),
        ("file:///C:/x", "file scheme"),
        ("//huggingface.co/x", "scheme-relative"),
        ("", "empty"),
        ("not a url", "garbage"),
    ];
    for url in allow {
        assert!(redirect_allowed(url, 1), "must allow {url}");
    }
    for (url, why) in deny {
        assert!(!redirect_allowed(url, 1), "must deny {url} ({why})");
    }
}

#[test]
fn redirect_chain_is_capped_at_five_hops() {
    assert_eq!(MAX_REDIRECTS, 5);
    let url = "https://cdn-lfs.huggingface.co/x";
    assert!(redirect_allowed(url, 5));
    assert!(!redirect_allowed(url, 6));
}

// ---- happy path ---------------------------------------------------------------------------

#[test]
fn success_validates_once_with_three_verified_files_then_publishes_one_generation() {
    let fx = Fixture::new();
    let manifest = manifest_for(BYTES);
    let fake = Fake::serving(BYTES);
    let seen = RefCell::new(Vec::new());
    let mut progress = Vec::new();
    let path = download_and_install(
        &fake,
        manifest,
        &fx.data(),
        &AtomicBool::new(false),
        &mut |p| progress.push(p),
        |dir: &Path| {
            // Validation runs on the complete, hash-verified staging dir, before publishing.
            for (name, bytes) in FILES.iter().zip(BYTES) {
                assert_eq!(fs::read(dir.join(name)).unwrap(), bytes);
            }
            assert!(dir
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("staging-"));
            seen.borrow_mut().push(dir.to_path_buf());
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(seen.borrow().len(), 1, "loader validation exactly once");
    assert!(path
        .file_name()
        .unwrap()
        .to_string_lossy()
        .starts_with("model-"));
    assert_eq!(path.parent().unwrap(), fx.data().join("speech-models"));
    for (name, bytes) in FILES.iter().zip(BYTES) {
        assert_eq!(fs::read(path.join(name)).unwrap(), bytes);
    }
    assert_eq!(
        fx.leftovers().len(),
        1,
        "no staging dir left: {:?}",
        fx.leftovers()
    );
    let total: u64 = BYTES.iter().map(|b| b.len() as u64).sum();
    let last = progress.last().expect("progress reported");
    assert_eq!((last.received_bytes, last.total_bytes), (total, total));
    assert_eq!(last.file, FILES[2]);
    assert!(
        progress
            .windows(2)
            .all(|w| w[0].received_bytes <= w[1].received_bytes),
        "monotonic"
    );
    assert!(progress
        .iter()
        .all(|p| p.total_bytes == total && p.received_bytes <= total));
}

// ---- integrity ----------------------------------------------------------------------------

#[test]
fn hash_mismatch_with_correct_size_removes_staging_and_never_validates_or_publishes() {
    let fx = Fixture::new();
    let manifest = manifest_for(BYTES);
    let mut tampered: Vec<u8> = BYTES[1].to_vec();
    tampered[0] ^= 0xff; // same length, different content
    let fake = Fake::serving([BYTES[0], &tampered, BYTES[2]]);
    let (result, _, validated) = run(&fake, manifest, &fx, &AtomicBool::new(false));
    assert!(
        matches!(result, Err(DownloadError::HashMismatch { ref file }) if file == FILES[1]),
        "{result:?}"
    );
    assert_eq!(validated, 0);
    assert_eq!(
        fx.leftovers(),
        Vec::<String>::new(),
        "no staging, no model generation"
    );
    assert_eq!(
        fake.requested().len(),
        2,
        "third file is never requested after a mismatch"
    );
}

#[test]
fn oversize_stream_is_refused_by_the_sink_early_and_later_files_are_not_fetched() {
    let fx = Fixture::new();
    let manifest = manifest_for(BYTES);
    let huge = vec![b'x'; 10_000];
    let fake = Fake::serving([&huge, BYTES[1], BYTES[2]]);
    // Manifest pins the encoder at BYTES[0].len() bytes; the server streams 10 000.
    let (result, _, validated) = run(&fake, manifest, &fx, &AtomicBool::new(false));
    assert!(
        matches!(result, Err(DownloadError::Overrun { ref file }) if file == FILES[0]),
        "{result:?}"
    );
    assert!(
        fake.accepted.load(Ordering::Acquire) <= BYTES[0].len() as u64,
        "sink must not accept more than the pinned size"
    );
    assert_eq!(fake.sink_refusals.load(Ordering::Acquire), 1);
    assert!(
        fake.chunks_written.load(Ordering::Acquire) < 10_000 / 7,
        "aborted early, not drained"
    );
    assert_eq!(fake.requested().len(), 1);
    assert_eq!(validated, 0);
    assert_eq!(fx.leftovers(), Vec::<String>::new());
}

#[test]
fn short_stream_is_a_size_mismatch_not_a_publish() {
    let fx = Fixture::new();
    let manifest = manifest_for(BYTES);
    let fake = Fake::serving([BYTES[0], &BYTES[1][..BYTES[1].len() - 1], BYTES[2]]);
    let (result, _, validated) = run(&fake, manifest, &fx, &AtomicBool::new(false));
    assert!(
        matches!(result, Err(DownloadError::SizeMismatch { ref file }) if file == FILES[1]),
        "{result:?}"
    );
    assert_eq!(validated, 0);
    assert_eq!(fx.leftovers(), Vec::<String>::new());
}

#[test]
fn manifest_over_the_per_file_or_total_cap_is_refused_before_any_request_or_write() {
    let fx = Fixture::new();
    let fake = Fake::serving(BYTES);
    let hashes = [sha(BYTES[0]), sha(BYTES[1]), sha(BYTES[2])];
    let over_file = manifest_with([MAX_FILE_BYTES + 1, 1, 1], hashes);
    // Three files each exactly at the per-file cap: only the total cap can refuse this.
    assert!(
        3 * MAX_FILE_BYTES > MAX_TOTAL_BYTES,
        "total cap must be tighter than 3 full files"
    );
    let over_total = manifest_with([MAX_FILE_BYTES; 3], hashes);
    for manifest in [over_file, over_total] {
        let (result, _, validated) = run(&fake, manifest, &fx, &AtomicBool::new(false));
        assert!(matches!(result, Err(DownloadError::Limit)), "{result:?}");
        assert_eq!(validated, 0);
    }
    assert!(fake.requested().is_empty());
    assert!(!fx.data().exists(), "no app-data writes");
}

// ---- cancel / failure ---------------------------------------------------------------------

#[test]
fn cancel_mid_stream_stops_removes_staging_and_never_publishes() {
    let fx = Fixture::new();
    let manifest = manifest_for(BYTES);
    let mut fake = Fake::serving(BYTES);
    fake.cancel_after_chunks = Some(3);
    let cancel = AtomicBool::new(false);
    let (result, _, validated) = run(&fake, manifest, &fx, &cancel);
    assert!(
        matches!(result, Err(DownloadError::Cancelled)),
        "{result:?}"
    );
    assert_eq!(validated, 0);
    assert_eq!(fx.leftovers(), Vec::<String>::new());
    assert_eq!(fake.requested().len(), 1);
}

#[test]
fn cancel_is_honoured_even_by_a_fetcher_that_ignores_the_flag() {
    let fx = Fixture::new();
    let manifest = manifest_for(BYTES);
    let mut fake = Fake::serving(BYTES);
    fake.cooperative = false;
    fake.cancel_after_chunks = Some(2);
    let (result, _, validated) = run(&fake, manifest, &fx, &AtomicBool::new(false));
    assert!(
        matches!(result, Err(DownloadError::Cancelled)),
        "{result:?}"
    );
    // Chunk 3 reached the sink after the flag was set and was refused: nothing accepted after cancel.
    assert_eq!(fake.accepted.load(Ordering::Acquire), 14);
    assert_eq!(validated, 0);
    assert_eq!(fx.leftovers(), Vec::<String>::new());
}

#[test]
fn cancel_before_start_requests_nothing_and_writes_nothing() {
    let fx = Fixture::new();
    let fake = Fake::serving(BYTES);
    let (result, _, validated) = run(&fake, manifest_for(BYTES), &fx, &AtomicBool::new(true));
    assert!(
        matches!(result, Err(DownloadError::Cancelled)),
        "{result:?}"
    );
    assert!(fake.requested().is_empty());
    assert_eq!(validated, 0);
    assert_eq!(fx.leftovers(), Vec::<String>::new());
}

#[test]
fn network_error_after_a_good_first_file_removes_everything() {
    let fx = Fixture::new();
    let mut fake = Fake::serving(BYTES);
    fake.network_error_at_chunk = Some(12); // inside the second file
    let (result, _, validated) = run(&fake, manifest_for(BYTES), &fx, &AtomicBool::new(false));
    assert!(matches!(result, Err(DownloadError::Fetch(_))), "{result:?}");
    assert_eq!(validated, 0);
    assert_eq!(fx.leftovers(), Vec::<String>::new());
}

#[test]
fn loader_rejection_is_an_install_error_with_no_generation_and_no_staging() {
    let fx = Fixture::new();
    let fake = Fake::serving(BYTES);
    let result = download_and_install(
        &fake,
        manifest_for(BYTES),
        &fx.data(),
        &AtomicBool::new(false),
        &mut |_| {},
        |_dir: &Path| Err("Model could not load.".to_owned()),
    );
    assert!(
        matches!(result, Err(DownloadError::Install(_))),
        "{result:?}"
    );
    assert_eq!(fx.leftovers(), Vec::<String>::new());
}

#[test]
fn a_failed_download_leaves_a_previously_installed_generation_untouched() {
    let fx = Fixture::new();
    let manifest = manifest_for(BYTES);
    let first = download_and_install(
        &Fake::serving(BYTES),
        manifest,
        &fx.data(),
        &AtomicBool::new(false),
        &mut |_| {},
        |_: &Path| Ok(()),
    )
    .unwrap();
    let mut fake = Fake::serving(BYTES);
    fake.network_error_at_chunk = Some(1);
    let (result, _, _) = run(&fake, manifest, &fx, &AtomicBool::new(false));
    assert!(result.is_err());
    assert_eq!(
        fx.leftovers(),
        vec![first.file_name().unwrap().to_string_lossy().into_owned()]
    );
    for (name, bytes) in FILES.iter().zip(BYTES) {
        assert_eq!(fs::read(first.join(name)).unwrap(), bytes);
    }
}

#[test]
fn error_messages_are_user_safe_and_leak_no_paths_or_urls() {
    let fx = Fixture::new();
    let mut fake = Fake::serving(BYTES);
    fake.network_error_at_chunk = Some(1);
    let (result, _, _) = run(&fake, manifest_for(BYTES), &fx, &AtomicBool::new(false));
    let text = result.unwrap_err().to_string();
    assert!(!text.is_empty());
    assert!(
        !text.contains("http") && !text.contains(&*fx.0.to_string_lossy()),
        "{text}"
    );
}

// ---- progress throttling ------------------------------------------------------------------

#[test]
fn throttle_emits_first_then_only_on_250ms_or_one_percent_and_always_at_completion() {
    let t0 = Instant::now();
    let total = 10_000;
    let mut throttle = ProgressThrottle::new(Duration::from_millis(250), 1);
    assert!(
        throttle.should_emit(t0, 1, total),
        "first tick always reports"
    );
    assert!(
        !throttle.should_emit(t0 + Duration::from_millis(10), 50, total),
        "<1% and <250ms"
    );
    assert!(!throttle.should_emit(t0 + Duration::from_millis(20), 99, total));
    assert!(
        throttle.should_emit(t0 + Duration::from_millis(30), 101, total),
        ">=1% since last emit"
    );
    assert!(!throttle.should_emit(t0 + Duration::from_millis(40), 102, total));
    assert!(
        throttle.should_emit(t0 + Duration::from_millis(300), 103, total),
        ">=250ms since last emit"
    );
    assert!(!throttle.should_emit(t0 + Duration::from_millis(310), 104, total));
    assert!(
        throttle.should_emit(t0 + Duration::from_millis(311), total, total),
        "completion never throttled"
    );
}

#[test]
fn stale_staging_from_a_crashed_operation_is_removed_but_generations_are_kept() {
    let fx = Fixture::new();
    let manifest = manifest_for(BYTES);
    let first = download_and_install(
        &Fake::serving(BYTES),
        manifest,
        &fx.data(),
        &AtomicBool::new(false),
        &mut |_| {},
        |_: &Path| Ok(()),
    )
    .unwrap();
    let stale = fx.data().join("speech-models").join("staging-crashed");
    fs::create_dir(&stale).unwrap();
    fs::write(stale.join("encoder-model.int8.onnx"), b"partial").unwrap();
    let (result, _, _) = run(
        &Fake::serving(BYTES),
        manifest,
        &fx,
        &AtomicBool::new(false),
    );
    let second = result.unwrap();
    assert!(
        !stale.exists(),
        "orphaned staging removed by the next operation"
    );
    assert!(
        first.exists() && second.exists(),
        "model generations untouched"
    );
    assert_eq!(fx.leftovers().len(), 2, "{:?}", fx.leftovers());
}

#[test]
fn throttle_bounds_emissions_for_a_fast_stream() {
    let t0 = Instant::now();
    let total = 1_000_000u64;
    let mut throttle = ProgressThrottle::new(Duration::from_millis(250), 1);
    let emitted = (1..=1000u64)
        .filter(|i| throttle.should_emit(t0 + Duration::from_micros(i * 10), i * 1000, total))
        .count();
    assert!(
        emitted <= 102,
        "at most ~1 per percent (+first/last), got {emitted}"
    );
    assert!(emitted >= 2);
}

#[test]
fn renderer_advertised_download_size_equals_the_manifest_total() {
    let source =
        std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../src/lib/speech.ts"))
            .expect("src/lib/speech.ts must exist");
    let after = source
        .split("export const SPEECH_MODEL_DOWNLOAD_BYTES")
        .nth(1)
        .expect("SPEECH_MODEL_DOWNLOAD_BYTES must be exported");
    let literal: String = after
        .split('=')
        .nth(1)
        .and_then(|rest| rest.split(';').next())
        .expect("a numeric literal")
        .trim()
        .replace('_', "");
    let advertised: u64 = literal
        .parse()
        .expect("SPEECH_MODEL_DOWNLOAD_BYTES is a plain numeric literal");
    let total: u64 = MANIFEST.files.iter().map(|f| f.size).sum();
    assert_eq!(
        advertised, total,
        "renderer size must equal the sum of pinned manifest sizes"
    );
}
