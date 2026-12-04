//! One-click speech model download core. No networking and no Tauri: every byte arrives through an
//! injected [`ModelFetcher`], so size caps, hash verification, cancellation and staging cleanup are
//! testable without a network. Only std, `sha2` and `crate::speech_model_install` are used.
//!
//! The model is pinned to one immutable Hugging Face commit. Each file has a pinned size and SHA-256;
//! nothing is published unless all three files verify and the caller's loader accepts the staged set.
use crate::speech_model_install::{self, DownloadedInstallError};
use sha2::{Digest, Sha256};
use std::{
    fs::{File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

pub struct ManifestFile {
    pub name: &'static str,
    pub size: u64,
    /// Lowercase hex SHA-256 of the file content.
    pub sha256: &'static str,
}

pub struct Manifest {
    pub repo: &'static str,
    /// Full 40-character commit sha. Never a branch: the pinned bytes cannot change under us.
    pub revision: &'static str,
    pub files: &'static [ManifestFile],
}

impl Manifest {
    pub fn url(&self, name: &str) -> String {
        format!(
            "https://huggingface.co/{}/resolve/{}/{}",
            self.repo, self.revision, name
        )
    }

    pub fn total_bytes(&self) -> u64 {
        self.files.iter().map(|file| file.size).sum()
    }
}

/// Source: Hugging Face model API, `GET /api/models/istupakov/parakeet-tdt-0.6b-v2-onnx/revision/main`
/// resolved to commit 0bbb45a3 (last modified 2026-02-17); sizes and SHA-256 from `/tree/<sha>` (LFS
/// `oid`). `vocab.txt` is not an LFS file, so its SHA-256 was computed from the pinned-revision download.
/// Model license on the model card: CC-BY-4.0.
pub static MANIFEST: Manifest = Manifest {
    repo: "istupakov/parakeet-tdt-0.6b-v2-onnx",
    revision: "0bbb45a3365852604aef28b538a8f066f4ccaa85",
    files: &[
        ManifestFile {
            name: "encoder-model.int8.onnx",
            size: 652_184_014,
            sha256: "3e0581fda6ab843888b51e56d7ee78b6d5bc3237ec113af1f732d1d5286aa155",
        },
        ManifestFile {
            name: "decoder_joint-model.int8.onnx",
            size: 8_998_286,
            sha256: "a449f49acd68979d418651dd2dcb737cc0f1bf0225e009e29ee326354edbf7d3",
        },
        ManifestFile {
            name: "vocab.txt",
            size: 9_384,
            sha256: "ec182b70dd42113aff6c5372c75cac58c952443eb22322f57bbd7f53977d497d",
        },
    ],
};

/// Caps never exceed the archive installer's limits (1 GiB per file, 2 GiB total).
pub const MAX_FILE_BYTES: u64 = 800 * 1024 * 1024;
pub const MAX_TOTAL_BYTES: u64 = 1024 * 1024 * 1024;
pub const MAX_REDIRECTS: usize = 5;

const STORAGE: &str = "Could not install model. Check free disk space and app data permissions.";

/// Whether a redirect target (the `hop`-th redirect of this request) may be followed: https only, no
/// userinfo, no IP literals, and only Hugging Face hosts (`huggingface.co`, `*.huggingface.co`, `*.hf.co`).
pub fn redirect_allowed(url: &str, hop: usize) -> bool {
    if hop > MAX_REDIRECTS {
        return false;
    }
    let Some(rest) = url
        .get(..8)
        .filter(|scheme| scheme.eq_ignore_ascii_case("https://"))
        .map(|_| &url[8..])
    else {
        return false;
    };
    let authority = rest
        .split(|c| matches!(c, '/' | '?' | '#'))
        .next()
        .unwrap_or("");
    if authority.is_empty() || authority.contains('@') || authority.starts_with('[') {
        return false;
    }
    let (host, port) = match authority.split_once(':') {
        Some((host, port)) => (host, Some(port)),
        None => (authority, None),
    };
    if port.is_some_and(|port| port != "443") {
        return false;
    }
    let host = host.to_ascii_lowercase();
    let well_formed = !host.is_empty()
        && host.split('.').all(|label| {
            !label.is_empty()
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        });
    well_formed
        && host.parse::<std::net::IpAddr>().is_err()
        && (host == "huggingface.co"
            || host.ends_with(".huggingface.co")
            || host.ends_with(".hf.co"))
}

#[derive(Debug)]
pub enum FetchError {
    /// The fetcher observed the cancel flag.
    Cancelled,
    /// The sink refused bytes; the sink already recorded why.
    Aborted,
    Network(String),
}

pub trait ModelFetcher {
    /// Streams the body of `url` into `sink`. Must stop (with `Aborted`) as soon as the sink errors.
    fn fetch(&self, url: &str, sink: &mut dyn Write, cancel: &AtomicBool)
        -> Result<(), FetchError>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DownloadProgress {
    pub received_bytes: u64,
    pub total_bytes: u64,
    pub file: String,
}

/// Payloads (cause text, file name) are for `Debug` diagnostics only; `Display` stays user-safe.
#[derive(Debug)]
#[allow(dead_code)]
pub enum DownloadError {
    Cancelled,
    Fetch(String),
    SizeMismatch { file: String },
    Overrun { file: String },
    HashMismatch { file: String },
    Limit,
    Install(String),
}

impl std::fmt::Display for DownloadError {
    /// User-safe: never a URL, path or low-level network error text.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Cancelled => f.write_str("Download cancelled."),
            Self::Fetch(_) => f.write_str("Download failed. Check your connection and try again."),
            Self::SizeMismatch { .. } | Self::Overrun { .. } | Self::HashMismatch { .. } => {
                f.write_str("Downloaded model failed verification. Try again.")
            }
            Self::Limit => f.write_str("Model download exceeds safe size limits."),
            Self::Install(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for DownloadError {}

/// Emits the first tick and the completion tick always, otherwise at most once per `min_interval`
/// or `min_percent` of the total.
pub struct ProgressThrottle {
    min_interval: Duration,
    min_percent: u64,
    last: Option<(Instant, u64)>,
}

impl ProgressThrottle {
    pub fn new(min_interval: Duration, min_percent: u64) -> Self {
        Self {
            min_interval,
            min_percent,
            last: None,
        }
    }

    pub fn should_emit(&mut self, now: Instant, received: u64, total: u64) -> bool {
        let emit = match self.last {
            None => true,
            Some((at, last_received)) => {
                (total > 0 && received >= total)
                    || now.saturating_duration_since(at) >= self.min_interval
                    || (total > 0
                        && received.saturating_sub(last_received).saturating_mul(100)
                            >= self.min_percent.saturating_mul(total))
            }
        };
        if emit {
            self.last = Some((now, received));
        }
        emit
    }
}

#[derive(Clone, Copy)]
enum Stop {
    Cancelled,
    Overrun,
    Storage,
}

/// Size-capped, cancel-aware hashing writer. The first refusal records why, so the real cause wins
/// over whatever error the fetcher reports back.
struct Sink<'a> {
    file: File,
    hasher: Sha256,
    written: u64,
    size: u64,
    cancel: &'a AtomicBool,
    stop: Option<Stop>,
    before: u64,
    total: u64,
    name: &'static str,
    on_progress: &'a mut dyn FnMut(DownloadProgress),
}

impl Write for Sink<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let refuse = |sink: &mut Self, stop| {
            sink.stop.get_or_insert(stop);
            Err(io::Error::other("download stopped"))
        };
        if self.stop.is_some() || self.cancel.load(Ordering::Acquire) {
            return refuse(self, Stop::Cancelled);
        }
        if self.written.saturating_add(buf.len() as u64) > self.size {
            return refuse(self, Stop::Overrun);
        }
        if self.file.write_all(buf).is_err() {
            return refuse(self, Stop::Storage);
        }
        self.hasher.update(buf);
        self.written += buf.len() as u64;
        (self.on_progress)(DownloadProgress {
            received_bytes: self.before + self.written,
            total_bytes: self.total,
            file: self.name.to_owned(),
        });
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Downloads every manifest file into app-owned staging, verifies size and SHA-256, runs `validate` once
/// on the complete staged set, then publishes one immutable model generation. Any error removes staging
/// and leaves existing generations untouched.
pub fn download_and_install<V>(
    fetcher: &dyn ModelFetcher,
    manifest: &Manifest,
    app_data: &Path,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(DownloadProgress),
    validate: V,
) -> Result<PathBuf, DownloadError>
where
    V: FnOnce(&Path) -> Result<(), String>,
{
    let mut total = 0u64;
    for file in manifest.files {
        total = total.checked_add(file.size).ok_or(DownloadError::Limit)?;
        if file.size > MAX_FILE_BYTES || total > MAX_TOTAL_BYTES {
            return Err(DownloadError::Limit);
        }
    }
    if cancel.load(Ordering::Acquire) {
        return Err(DownloadError::Cancelled);
    }
    speech_model_install::install_downloaded(
        app_data,
        |staging| {
            let mut before = 0u64;
            for file in manifest.files {
                fetch_one(
                    fetcher,
                    manifest,
                    file,
                    staging,
                    cancel,
                    before,
                    total,
                    on_progress,
                )?;
                before += file.size;
            }
            Ok(())
        },
        validate,
    )
    .map_err(|error| match error {
        DownloadedInstallError::Fill(error) => error,
        DownloadedInstallError::Install(message) => DownloadError::Install(message),
    })
}

#[allow(clippy::too_many_arguments)]
fn fetch_one(
    fetcher: &dyn ModelFetcher,
    manifest: &Manifest,
    file: &'static ManifestFile,
    staging: &Path,
    cancel: &AtomicBool,
    before: u64,
    total: u64,
    on_progress: &mut dyn FnMut(DownloadProgress),
) -> Result<(), DownloadError> {
    if cancel.load(Ordering::Acquire) {
        return Err(DownloadError::Cancelled);
    }
    let output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(staging.join(file.name))
        .map_err(|_| DownloadError::Install(STORAGE.into()))?;
    let mut sink = Sink {
        file: output,
        hasher: Sha256::new(),
        written: 0,
        size: file.size,
        cancel,
        stop: None,
        before,
        total,
        name: file.name,
        on_progress,
    };
    let fetched = fetcher.fetch(&manifest.url(file.name), &mut sink, cancel);
    let name = file.name.to_owned();
    match (sink.stop, fetched) {
        (Some(Stop::Cancelled), _) | (None, Err(FetchError::Cancelled)) => {
            return Err(DownloadError::Cancelled)
        }
        (Some(Stop::Overrun), _) => return Err(DownloadError::Overrun { file: name }),
        (Some(Stop::Storage), _) => return Err(DownloadError::Install(STORAGE.into())),
        (None, Err(FetchError::Aborted)) => return Err(DownloadError::Fetch("aborted".into())),
        (None, Err(FetchError::Network(message))) => return Err(DownloadError::Fetch(message)),
        (None, Ok(())) => {}
    }
    if cancel.load(Ordering::Acquire) {
        return Err(DownloadError::Cancelled);
    }
    if sink.written != file.size {
        return Err(DownloadError::SizeMismatch { file: name });
    }
    if hex(&sink.hasher.finalize_reset()) != file.sha256 {
        return Err(DownloadError::HashMismatch { file: name });
    }
    sink.file
        .sync_all()
        .map_err(|_| DownloadError::Install(STORAGE.into()))
}
