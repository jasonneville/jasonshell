//! Pure state machine for the in-app updater.
//!
//! Every decision that matters for safety lives here, away from the network, the Tauri runtime and the installer:
//! the updater is disabled (with a truthful reason) unless a public key and HTTPS endpoints are configured, a
//! downgrade or an unexpected prerelease is refused, downloads are bounded, operations are single flight, stale
//! results can never resurrect a cancelled operation, and an install needs the exact confirmed version and is only
//! admitted through the graceful-exit gate. The module depends on `serde` and `serde_json` only (the integration test
//! `tests/updater_machine.rs` includes it with `#[path]`); `updater.rs` owns the I/O.

use serde::Serialize;
use std::cmp::Ordering;

/// Hard cap for a downloaded update package (declared, streamed and final size).
pub(crate) const MAX_DOWNLOAD_BYTES: u64 = 256 * 1024 * 1024;
/// Release notes are shown in Settings; anything longer is cut on a character boundary.
pub(crate) const MAX_NOTES_CHARS: usize = 4096;
pub(crate) const MAX_ENDPOINTS: usize = 3;

const MAX_ENDPOINT_CHARS: usize = 2048;
const MAX_DOWNLOAD_URL_CHARS: usize = 4096;
const MAX_PUBKEY_CHARS: usize = 1024;
const MAX_VERSION_CHARS: usize = 64;
/// Base64 text of a minisign public key: 2 byte algorithm, 8 byte key id, 32 byte Ed25519 key.
const MINISIGN_KEY_LINE_CHARS: usize = 56;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum DisabledReason {
    NotConfigured,
    MissingPublicKey,
    MissingEndpoint,
    InvalidPublicKey,
    InsecureEndpoint,
    InvalidEndpoint,
    InvalidCurrentVersion,
}

impl DisabledReason {
    /// Settings text. Never echoes configuration values (they may be internal URLs).
    pub(crate) fn message(self) -> &'static str {
        match self {
            Self::NotConfigured => "Updates are not set up in this build: no update public key or server was configured.",
            Self::MissingPublicKey => "Updates are turned off: this build has an update server but no update signing public key.",
            Self::MissingEndpoint => "Updates are turned off: this build has an update signing key but no update server.",
            Self::InvalidPublicKey => "Updates are turned off: the update signing public key in this build is not valid.",
            Self::InsecureEndpoint => "Updates are turned off: an update server in this build does not use a secure connection.",
            Self::InvalidEndpoint => "Updates are turned off: an update server address in this build is not valid.",
            Self::InvalidCurrentVersion => "Updates are turned off: the version of this build is not a valid release version.",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum ErrorCode {
    Network,
    VerificationFailed,
    InvalidVersion,
    DowngradeRefused,
    PrereleaseRefused,
    InsecureDownloadUrl,
    TooLarge,
    SizeMismatch,
    /// The previous start left an install-attempt marker but the version did not change.
    InstallIncomplete,
    Failed,
}

impl ErrorCode {
    /// Fixed text per code: nothing from the server or the OS is ever copied into a status message.
    pub(crate) fn message(self) -> &'static str {
        match self {
            Self::Network => "The update server could not be reached or did not answer correctly.",
            Self::VerificationFailed => {
                "The downloaded update failed signature verification and was discarded."
            }
            Self::InvalidVersion => {
                "The update server offered a version that is not a valid release version."
            }
            Self::DowngradeRefused => {
                "The update server offered an older version; downgrades are refused."
            }
            Self::PrereleaseRefused => {
                "The update server offered a prerelease; this build only follows full releases."
            }
            Self::InsecureDownloadUrl => {
                "The update server offered a download address that is not a plain secure address."
            }
            Self::TooLarge => "The update is larger than the allowed size and was not downloaded.",
            Self::SizeMismatch => {
                "The downloaded update does not match the announced size and was discarded."
            }
            Self::InstallIncomplete => {
                "The last update did not finish installing; JasonShell is still on the previous version."
            }
            Self::Failed => "The update could not be completed.",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct UpdaterConfig {
    pub endpoints: Vec<String>,
    pub pubkey: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum UrlProblem {
    Insecure,
    Invalid,
}

/// HTTPS only, no credentials, no fragment, no spaces or control characters, a host, bounded length.
/// `{{target}}` style placeholders pass (they contain none of the rejected characters).
fn check_https_url(url: &str, max_chars: usize) -> Result<(), UrlProblem> {
    if url.is_empty()
        || url.chars().count() > max_chars
        || url.chars().any(|c| c.is_control() || c == ' ')
    {
        return Err(UrlProblem::Invalid);
    }
    let Some((scheme, rest)) = url.split_once(':') else {
        return Err(UrlProblem::Invalid);
    };
    if !scheme.eq_ignore_ascii_case("https") {
        let alphabetic = !scheme.is_empty() && scheme.chars().all(|c| c.is_ascii_alphabetic());
        return Err(if alphabetic {
            UrlProblem::Insecure
        } else {
            UrlProblem::Invalid
        });
    }
    let Some(rest) = rest.strip_prefix("//") else {
        return Err(UrlProblem::Invalid);
    };
    let authority = rest.split(['/', '?']).next().unwrap_or("");
    if authority.is_empty()
        || authority.starts_with(':')
        || authority.contains('@')
        || rest.contains('#')
    {
        return Err(UrlProblem::Invalid);
    }
    Ok(())
}

fn decode_base64(text: &str) -> Option<Vec<u8>> {
    let body = text.trim_end_matches('=');
    if text.len() - body.len() > 2 {
        return None;
    }
    let mut out = Vec::with_capacity(body.len() * 3 / 4);
    let mut accumulator = 0_u32;
    let mut bits = 0_u32;
    for c in body.chars() {
        let value = match c {
            'A'..='Z' => c as u32 - 'A' as u32,
            'a'..='z' => c as u32 - 'a' as u32 + 26,
            '0'..='9' => c as u32 - '0' as u32 + 52,
            '+' => 62,
            '/' => 63,
            _ => return None,
        };
        accumulator = (accumulator << 6) | value;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((accumulator >> bits) as u8);
            accumulator &= (1 << bits) - 1;
        }
    }
    Some(out)
}

/// The configured key must be the base64 text of a minisign PUBLIC key file; secret keys are refused.
fn public_key_is_valid(pubkey: &str) -> bool {
    if pubkey.len() > MAX_PUBKEY_CHARS {
        return false;
    }
    let Some(text) = decode_base64(pubkey).and_then(|bytes| String::from_utf8(bytes).ok()) else {
        return false;
    };
    let mut lines = text.lines();
    let comment_ok = lines.next().is_some_and(|line| {
        line.starts_with("untrusted comment:") && !line.to_ascii_lowercase().contains("secret")
    });
    let key_ok = lines.next().is_some_and(|line| {
        line.len() == MINISIGN_KEY_LINE_CHARS
            && decode_base64(line).is_some_and(|key| key.len() == 42 && key.starts_with(b"Ed"))
    });
    comment_ok && key_ok
}

impl UpdaterConfig {
    /// Reads `plugins.updater` of the effective Tauri config (generated from the release overlay, never hard-coded).
    pub(crate) fn from_plugin_config(
        plugin: Option<&serde_json::Value>,
    ) -> Result<Self, DisabledReason> {
        let Some(map) = plugin.and_then(serde_json::Value::as_object) else {
            return Err(DisabledReason::NotConfigured);
        };
        // The plugin's own `dangerous*` switches weaken transport security; a build that sets one is refused.
        if map
            .keys()
            .any(|key| key.to_ascii_lowercase().starts_with("dangerous"))
        {
            return Err(DisabledReason::InsecureEndpoint);
        }
        let pubkey = map
            .get("pubkey")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|key| !key.is_empty());
        let endpoints = match map.get("endpoints") {
            None | Some(serde_json::Value::Null) => None,
            Some(serde_json::Value::Array(list)) if list.is_empty() => None,
            Some(serde_json::Value::Array(list)) => Some(list),
            Some(_) => return Err(DisabledReason::InvalidEndpoint),
        };
        let (pubkey, endpoints) = match (pubkey, endpoints) {
            (None, None) => return Err(DisabledReason::NotConfigured),
            (None, Some(_)) => return Err(DisabledReason::MissingPublicKey),
            (Some(_), None) => return Err(DisabledReason::MissingEndpoint),
            (Some(pubkey), Some(endpoints)) => (pubkey, endpoints),
        };
        if !public_key_is_valid(pubkey) {
            return Err(DisabledReason::InvalidPublicKey);
        }
        if endpoints.len() > MAX_ENDPOINTS {
            return Err(DisabledReason::InvalidEndpoint);
        }
        let mut accepted = Vec::with_capacity(endpoints.len());
        for endpoint in endpoints {
            let url = endpoint.as_str().ok_or(DisabledReason::InvalidEndpoint)?;
            check_https_url(url, MAX_ENDPOINT_CHARS).map_err(|problem| match problem {
                UrlProblem::Insecure => DisabledReason::InsecureEndpoint,
                UrlProblem::Invalid => DisabledReason::InvalidEndpoint,
            })?;
            accepted.push(url.to_string());
        }
        Ok(Self {
            endpoints: accepted,
            pubkey: pubkey.to_string(),
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, specta::Type)]
#[serde(
    tag = "state",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub(crate) enum UpdaterStatus {
    // Every state carries the running version (except `Checking`, which keeps the previous line on screen), so
    // a status frame is self-sufficient after a resubscribe: the renderer reads no separate version source.
    Disabled {
        current_version: String,
        reason: DisabledReason,
        message: String,
    },
    Idle {
        current_version: String,
    },
    Checking,
    UpToDate {
        current_version: String,
    },
    Available {
        current_version: String,
        version: String,
        notes: Option<String>,
        // Sizes are capped at 256 MiB, far below the 2^53 limit of a JSON number.
        #[specta(type = Option<specta_typescript::Number>)]
        size_bytes: Option<u64>,
    },
    Downloading {
        current_version: String,
        version: String,
        #[specta(type = specta_typescript::Number)]
        downloaded_bytes: u64,
        #[specta(type = Option<specta_typescript::Number>)]
        total_bytes: Option<u64>,
    },
    ReadyToInstall {
        current_version: String,
        version: String,
    },
    Installing {
        current_version: String,
        version: String,
    },
    Error {
        current_version: String,
        code: ErrorCode,
        message: String,
    },
}

pub(crate) struct UpdateInfo {
    pub version: String,
    pub notes: Option<String>,
    pub size_bytes: Option<u64>,
    pub download_url: String,
}

pub(crate) enum CheckOutcome {
    NoUpdate,
    Found(UpdateInfo),
    Failed(ErrorCode),
}

pub(crate) enum DownloadOutcome {
    Complete { bytes: u64 },
    Failed(ErrorCode),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CheckTicket(u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct DownloadTicket(u64);

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Refusal {
    Disabled(DisabledReason),
    Busy,
    ExitInProgress,
    NotAvailable,
    VersionMismatch,
    NotReady,
    ConfirmationMismatch,
    ExitUnavailable,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Settle {
    Applied,
    Stale,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Progress {
    Continue,
    Abort,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum CancelOutcome {
    Cancelled,
    NothingToCancel,
    TooLate,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ExitGateError {
    InProgress,
    Unavailable,
}

/// The only way an install starts: a request to leave through the graceful exit.
pub(crate) trait ExitGate {
    fn begin_graceful_exit(&mut self) -> Result<(), ExitGateError>;
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct InstallAdmitted {
    pub version: String,
}

/// Strict semver: `MAJOR.MINOR.PATCH[-prerelease]`, no leading zeros, no build metadata.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Version {
    core: (u64, u64, u64),
    pre: Option<Vec<String>>,
}

impl Version {
    fn parse(text: &str) -> Option<Self> {
        if text.is_empty() || text.len() > MAX_VERSION_CHARS {
            return None;
        }
        let (core, pre) = match text.split_once('-') {
            Some((core, pre)) => (core, Some(pre)),
            None => (text, None),
        };
        let numbers: Vec<&str> = core.split('.').collect();
        if numbers.len() != 3 {
            return None;
        }
        let number = |part: &str| -> Option<u64> {
            let valid = !part.is_empty()
                && part.bytes().all(|b| b.is_ascii_digit())
                && (part == "0" || !part.starts_with('0'));
            if valid {
                part.parse().ok()
            } else {
                None
            }
        };
        let core = (
            number(numbers[0])?,
            number(numbers[1])?,
            number(numbers[2])?,
        );
        let pre = match pre {
            None => None,
            Some(text) => {
                let identifiers: Vec<String> = text.split('.').map(str::to_string).collect();
                let valid = identifiers.iter().all(|id| {
                    !id.is_empty()
                        && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                        && (!id.bytes().all(|b| b.is_ascii_digit())
                            || id == "0"
                            || !id.starts_with('0'))
                });
                if !valid {
                    return None;
                }
                Some(identifiers)
            }
        };
        Some(Self { core, pre })
    }

    fn is_prerelease(&self) -> bool {
        self.pre.is_some()
    }

    /// Semver precedence (numeric identifiers numerically, numeric below alphanumeric, a release above its prereleases).
    fn precedence(&self, other: &Self) -> Ordering {
        self.core
            .cmp(&other.core)
            .then_with(|| match (&self.pre, &other.pre) {
                (None, None) => Ordering::Equal,
                (None, Some(_)) => Ordering::Greater,
                (Some(_), None) => Ordering::Less,
                (Some(a), Some(b)) => compare_prerelease(a, b),
            })
    }
}

fn compare_prerelease(a: &[String], b: &[String]) -> Ordering {
    for (left, right) in a.iter().zip(b) {
        let ordering = match (left.parse::<u64>(), right.parse::<u64>()) {
            (Ok(x), Ok(y)) => x.cmp(&y),
            (Ok(_), Err(_)) => Ordering::Less,
            (Err(_), Ok(_)) => Ordering::Greater,
            (Err(_), Err(_)) => left.cmp(right),
        };
        if ordering != Ordering::Equal {
            return ordering;
        }
    }
    a.len().cmp(&b.len())
}

struct Offer {
    version: String,
    notes: Option<String>,
    size_bytes: Option<u64>,
}

pub(crate) struct UpdaterMachine {
    current: String,
    status: UpdaterStatus,
    generation: u64,
    exiting: bool,
    disabled: Option<DisabledReason>,
    offer: Option<Offer>,
    /// Package size: the manifest's declared size, replaced by the server's announced length once streaming starts.
    total: Option<u64>,
}

impl UpdaterMachine {
    fn errored(&self, code: ErrorCode) -> UpdaterStatus {
        UpdaterStatus::Error {
            current_version: self.current.clone(),
            code,
            message: code.message().to_string(),
        }
    }

    pub(crate) fn new(
        current_version: &str,
        config: Result<UpdaterConfig, DisabledReason>,
    ) -> Self {
        let disabled = match config {
            Err(reason) => Some(reason),
            Ok(_) if Version::parse(current_version).is_none() => {
                Some(DisabledReason::InvalidCurrentVersion)
            }
            Ok(_) => None,
        };
        let status = match disabled {
            Some(reason) => UpdaterStatus::Disabled {
                current_version: current_version.to_string(),
                reason,
                message: reason.message().to_string(),
            },
            None => UpdaterStatus::Idle {
                current_version: current_version.to_string(),
            },
        };
        Self {
            current: current_version.to_string(),
            status,
            generation: 0,
            exiting: false,
            disabled,
            offer: None,
            total: None,
        }
    }

    pub(crate) fn status(&self) -> &UpdaterStatus {
        &self.status
    }

    fn admit(&self) -> Result<(), Refusal> {
        if let Some(reason) = self.disabled {
            return Err(Refusal::Disabled(reason));
        }
        if self.exiting {
            return Err(Refusal::ExitInProgress);
        }
        Ok(())
    }

    fn available_status(&self) -> UpdaterStatus {
        match &self.offer {
            Some(offer) => UpdaterStatus::Available {
                current_version: self.current.clone(),
                version: offer.version.clone(),
                notes: offer.notes.clone(),
                size_bytes: offer.size_bytes,
            },
            None => UpdaterStatus::Idle {
                current_version: self.current.clone(),
            },
        }
    }

    fn next_generation(&mut self) -> u64 {
        self.generation += 1;
        self.generation
    }

    pub(crate) fn begin_check(&mut self) -> Result<CheckTicket, Refusal> {
        self.admit()?;
        if matches!(
            self.status,
            UpdaterStatus::Checking
                | UpdaterStatus::Downloading { .. }
                | UpdaterStatus::ReadyToInstall { .. }
                | UpdaterStatus::Installing { .. }
        ) {
            return Err(Refusal::Busy);
        }
        let ticket = CheckTicket(self.next_generation());
        self.status = UpdaterStatus::Checking;
        Ok(ticket)
    }

    pub(crate) fn finish_check(&mut self, ticket: CheckTicket, outcome: CheckOutcome) -> Settle {
        if ticket.0 != self.generation || !matches!(self.status, UpdaterStatus::Checking) {
            return Settle::Stale;
        }
        self.offer = None;
        self.total = None;
        self.status = match outcome {
            CheckOutcome::NoUpdate => UpdaterStatus::UpToDate {
                current_version: self.current.clone(),
            },
            CheckOutcome::Failed(code) => self.errored(code),
            CheckOutcome::Found(info) => self.judge(info),
        };
        Settle::Applied
    }

    fn judge(&mut self, info: UpdateInfo) -> UpdaterStatus {
        let Some(current) = Version::parse(&self.current) else {
            return self.errored(ErrorCode::Failed);
        };
        let Some(candidate) = Version::parse(&info.version) else {
            return self.errored(ErrorCode::InvalidVersion);
        };
        match candidate.precedence(&current) {
            Ordering::Less => return self.errored(ErrorCode::DowngradeRefused),
            Ordering::Equal => {
                return UpdaterStatus::UpToDate {
                    current_version: self.current.clone(),
                }
            }
            Ordering::Greater => {}
        }
        if candidate.is_prerelease() && !current.is_prerelease() {
            return self.errored(ErrorCode::PrereleaseRefused);
        }
        if check_https_url(&info.download_url, MAX_DOWNLOAD_URL_CHARS).is_err() {
            return self.errored(ErrorCode::InsecureDownloadUrl);
        }
        if info
            .size_bytes
            .is_some_and(|size| size > MAX_DOWNLOAD_BYTES)
        {
            return self.errored(ErrorCode::TooLarge);
        }
        self.total = info.size_bytes;
        self.offer = Some(Offer {
            version: info.version,
            notes: info
                .notes
                .map(|notes| notes.chars().take(MAX_NOTES_CHARS).collect()),
            size_bytes: info.size_bytes,
        });
        self.available_status()
    }

    pub(crate) fn begin_download(&mut self, version: &str) -> Result<DownloadTicket, Refusal> {
        self.admit()?;
        match &self.status {
            UpdaterStatus::Available {
                version: offered, ..
            } if offered == version => {}
            UpdaterStatus::Available { .. } => return Err(Refusal::VersionMismatch),
            UpdaterStatus::Downloading { .. }
            | UpdaterStatus::ReadyToInstall { .. }
            | UpdaterStatus::Installing { .. } => return Err(Refusal::Busy),
            _ => return Err(Refusal::NotAvailable),
        }
        let ticket = DownloadTicket(self.next_generation());
        self.status = UpdaterStatus::Downloading {
            current_version: self.current.clone(),
            version: version.to_string(),
            downloaded_bytes: 0,
            total_bytes: self.total,
        };
        Ok(ticket)
    }

    fn is_current(&self, ticket: DownloadTicket) -> bool {
        ticket.0 == self.generation && matches!(self.status, UpdaterStatus::Downloading { .. })
    }

    pub(crate) fn record_progress(
        &mut self,
        ticket: DownloadTicket,
        downloaded: u64,
        total: Option<u64>,
    ) -> Progress {
        if !self.is_current(ticket) {
            return Progress::Abort;
        }
        if downloaded > MAX_DOWNLOAD_BYTES || total.is_some_and(|total| total > MAX_DOWNLOAD_BYTES)
        {
            self.status = self.errored(ErrorCode::TooLarge);
            return Progress::Abort;
        }
        let announced_differs = matches!((self.total, total), (Some(declared), Some(announced)) if declared != announced);
        let declared = self.total.or(total);
        if announced_differs || declared.is_some_and(|declared| downloaded > declared) {
            self.status = self.errored(ErrorCode::SizeMismatch);
            return Progress::Abort;
        }
        self.total = declared;
        if let UpdaterStatus::Downloading {
            downloaded_bytes,
            total_bytes,
            ..
        } = &mut self.status
        {
            *downloaded_bytes = downloaded;
            *total_bytes = declared;
        }
        Progress::Continue
    }

    pub(crate) fn finish_download(
        &mut self,
        ticket: DownloadTicket,
        outcome: DownloadOutcome,
    ) -> Settle {
        if !self.is_current(ticket) {
            return Settle::Stale;
        }
        let version = match &self.status {
            UpdaterStatus::Downloading { version, .. } => version.clone(),
            _ => return Settle::Stale,
        };
        self.status = match outcome {
            DownloadOutcome::Failed(code) => self.errored(code),
            DownloadOutcome::Complete { bytes } if bytes > MAX_DOWNLOAD_BYTES => {
                self.errored(ErrorCode::TooLarge)
            }
            DownloadOutcome::Complete { bytes }
                if bytes == 0 || self.total.is_some_and(|total| total != bytes) =>
            {
                self.errored(ErrorCode::SizeMismatch)
            }
            DownloadOutcome::Complete { .. } => UpdaterStatus::ReadyToInstall {
                current_version: self.current.clone(),
                version,
            },
        };
        Settle::Applied
    }

    pub(crate) fn cancel(&mut self) -> CancelOutcome {
        match self.status {
            UpdaterStatus::Checking => {
                self.next_generation();
                self.status = UpdaterStatus::Idle {
                    current_version: self.current.clone(),
                };
                CancelOutcome::Cancelled
            }
            UpdaterStatus::Downloading { .. } | UpdaterStatus::ReadyToInstall { .. } => {
                self.next_generation();
                self.status = self.available_status();
                CancelOutcome::Cancelled
            }
            UpdaterStatus::Installing { .. } => CancelOutcome::TooLate,
            _ => CancelOutcome::NothingToCancel,
        }
    }

    /// Startup only: the previous run started an installer (marker present) yet this build is not the new version.
    /// Shown instead of `Idle` until the next check; it never blocks a new check.
    pub(crate) fn note_incomplete_previous_install(&mut self) {
        if matches!(self.status, UpdaterStatus::Idle { .. }) {
            self.status = self.errored(ErrorCode::InstallIncomplete);
        }
    }

    /// Called once anything has accepted the process exit: no new work starts, in-flight work may still settle.
    pub(crate) fn note_exit_in_progress(&mut self) {
        self.exiting = true;
    }

    /// Order: disabled, exit in progress, state, exact confirmation, and only then the exit gate (exactly once).
    /// A refusing gate leaves the update `ReadyToInstall`: the process is not leaving through this request.
    pub(crate) fn request_install(
        &mut self,
        confirmed_version: &str,
        gate: &mut dyn ExitGate,
    ) -> Result<InstallAdmitted, Refusal> {
        self.admit()?;
        let version = match &self.status {
            UpdaterStatus::ReadyToInstall { version, .. } => version.clone(),
            UpdaterStatus::Checking
            | UpdaterStatus::Downloading { .. }
            | UpdaterStatus::Installing { .. } => return Err(Refusal::Busy),
            _ => return Err(Refusal::NotReady),
        };
        if confirmed_version != version {
            return Err(Refusal::ConfirmationMismatch);
        }
        gate.begin_graceful_exit().map_err(|error| match error {
            ExitGateError::InProgress => Refusal::ExitInProgress,
            ExitGateError::Unavailable => Refusal::ExitUnavailable,
        })?;
        self.status = UpdaterStatus::Installing {
            current_version: self.current.clone(),
            version: version.clone(),
        };
        Ok(InstallAdmitted { version })
    }
}
