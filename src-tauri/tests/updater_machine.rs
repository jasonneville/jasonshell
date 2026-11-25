//! Tier 3 item 5 (release pipeline): behaviour contract for the pure updater state machine.
//!
//! `tauri-plugin-updater` is wired in Rust only; every decision that matters for safety (disabled when
//! unconfigured, no downgrade, HTTPS only, size caps, single flight, cancel, explicit confirmation, install only
//! through graceful exit) lives in a pure module `src-tauri/src/updater_machine.rs` so it is testable without a
//! Tauri runtime, a network or an installer. The module must not depend on tauri, the plugin or any other crate
//! module (it is included here with `#[path]`); it may use `serde` and `serde_json`.
//!
//! RED state: `src/updater_machine.rs` does not exist yet, so this file fails to compile.
//!
//! # Seam contract (`pub(crate)` visibility)
//!
//! ```ignore
//! pub(crate) const MAX_DOWNLOAD_BYTES: u64 = 256 * 1024 * 1024;
//! pub(crate) const MAX_NOTES_CHARS: usize = 4096;
//! pub(crate) const MAX_ENDPOINTS: usize = 3;
//! #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)] #[serde(rename_all = "kebab-case")]
//! pub(crate) enum DisabledReason { NotConfigured, MissingPublicKey, MissingEndpoint, InvalidPublicKey,
//!                                  InsecureEndpoint, InvalidEndpoint, InvalidCurrentVersion }
//! #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)] #[serde(rename_all = "kebab-case")]
//! pub(crate) enum ErrorCode { Network, VerificationFailed, InvalidVersion, DowngradeRefused, PrereleaseRefused,
//!                             InsecureDownloadUrl, TooLarge, SizeMismatch, Failed }
//! #[derive(Clone, Debug, PartialEq, Eq)] pub(crate) struct UpdaterConfig { pub endpoints: Vec<String>, pub pubkey: String }
//! impl UpdaterConfig { pub(crate) fn from_plugin_config(plugin: Option<&serde_json::Value>) -> Result<Self, DisabledReason>; }
//! #[derive(Clone, Debug, PartialEq, Eq, Serialize)]
//! #[serde(tag = "state", rename_all = "camelCase", rename_all_fields = "camelCase")]
//! pub(crate) enum UpdaterStatus {
//!     Disabled { reason: DisabledReason, message: String }, Idle { current_version: String }, Checking,
//!     UpToDate { current_version: String },
//!     Available { current_version: String, version: String, notes: Option<String>, size_bytes: Option<u64> },
//!     Downloading { version: String, downloaded_bytes: u64, total_bytes: Option<u64> },
//!     ReadyToInstall { version: String }, Installing { version: String }, Error { code: ErrorCode, message: String },
//! }
//! pub(crate) struct UpdateInfo { pub version: String, pub notes: Option<String>, pub size_bytes: Option<u64>, pub download_url: String }
//! pub(crate) enum CheckOutcome { NoUpdate, Found(UpdateInfo), Failed(ErrorCode) }
//! pub(crate) enum DownloadOutcome { Complete { bytes: u64 }, Failed(ErrorCode) }
//! #[derive(Clone, Copy, Debug, PartialEq, Eq)] pub(crate) struct CheckTicket(/* opaque */);
//! #[derive(Clone, Copy, Debug, PartialEq, Eq)] pub(crate) struct DownloadTicket(/* opaque */);
//! #[derive(Debug, PartialEq, Eq)]
//! pub(crate) enum Refusal { Disabled(DisabledReason), Busy, ExitInProgress, NotAvailable, VersionMismatch,
//!                           NotReady, ConfirmationMismatch, ExitUnavailable }
//! #[derive(Debug, PartialEq, Eq)] pub(crate) enum Settle { Applied, Stale }
//! #[derive(Debug, PartialEq, Eq)] pub(crate) enum Progress { Continue, Abort }
//! #[derive(Debug, PartialEq, Eq)] pub(crate) enum CancelOutcome { Cancelled, NothingToCancel, TooLate }
//! #[derive(Debug, PartialEq, Eq)] pub(crate) enum ExitGateError { InProgress, Unavailable }
//! pub(crate) trait ExitGate { fn begin_graceful_exit(&mut self) -> Result<(), ExitGateError>; }
//! #[derive(Debug, PartialEq, Eq)] pub(crate) struct InstallAdmitted { pub version: String }
//! pub(crate) struct UpdaterMachine { /* current version + config + status + ticket generation */ }
//! impl UpdaterMachine {
//!     pub(crate) fn new(current_version: &str, config: Result<UpdaterConfig, DisabledReason>) -> Self;
//!     pub(crate) fn status(&self) -> &UpdaterStatus;
//!     pub(crate) fn begin_check(&mut self) -> Result<CheckTicket, Refusal>;
//!     pub(crate) fn finish_check(&mut self, ticket: CheckTicket, outcome: CheckOutcome) -> Settle;
//!     pub(crate) fn begin_download(&mut self, version: &str) -> Result<DownloadTicket, Refusal>;
//!     pub(crate) fn record_progress(&mut self, ticket: DownloadTicket, downloaded: u64, total: Option<u64>) -> Progress;
//!     pub(crate) fn finish_download(&mut self, ticket: DownloadTicket, outcome: DownloadOutcome) -> Settle;
//!     pub(crate) fn cancel(&mut self) -> CancelOutcome;
//!     pub(crate) fn note_exit_in_progress(&mut self);
//!     pub(crate) fn request_install(&mut self, confirmed_version: &str, gate: &mut dyn ExitGate) -> Result<InstallAdmitted, Refusal>;
//! }
//! ```
//!
//! Semantics: see `item5-contract.md` ("Updater state machine"). In short: a stale ticket (superseded by cancel or a
//! newer operation) is `Settle::Stale`/`Progress::Abort` and never changes state; `request_install` checks, in
//! order, Disabled, exit-in-progress, state (`NotReady`/`Busy`), exact version confirmation, and only then calls the
//! gate exactly once; a gate refusal leaves the state `ReadyToInstall`.
#![allow(dead_code)]

#[path = "../src/updater_machine.rs"]
mod updater_machine;

use serde_json::json;
use updater_machine::*;

const CURRENT: &str = "0.1.0";
const MIB: u64 = 1024 * 1024;

fn pubkey() -> String {
    // base64("untrusted comment: minisign public key: 0123456789ABCDEF\nRWQf6LRCGA9i53mlYecO4IzT51TGPpvWucNSCh1CBM0QTaLn73Y7GFO3\n")
    let text = "untrusted comment: minisign public key: 0123456789ABCDEF\nRWQf6LRCGA9i53mlYecO4IzT51TGPpvWucNSCh1CBM0QTaLn73Y7GFO3\n";
    base64_encode(text.as_bytes())
}

fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        out.push(TABLE[(n >> 18) as usize & 63] as char);
        out.push(TABLE[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            TABLE[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

fn good_config() -> UpdaterConfig {
    UpdaterConfig::from_plugin_config(Some(&json!({
        "pubkey": pubkey(),
        "endpoints": ["https://updates.example.com/jasonshell/{{target}}/{{current_version}}/latest.json"],
        "windows": { "installMode": "passive" }
    })))
    .expect("valid config")
}

fn machine() -> UpdaterMachine {
    UpdaterMachine::new(CURRENT, Ok(good_config()))
}

fn info(version: &str) -> UpdateInfo {
    UpdateInfo {
        version: version.to_string(),
        notes: Some("Fixes.".to_string()),
        size_bytes: Some(100),
        download_url: "https://updates.example.com/JasonShell_setup.exe".to_string(),
    }
}

fn found(m: &mut UpdaterMachine, version: &str) {
    let ticket = m.begin_check().expect("begin_check");
    assert_eq!(
        m.finish_check(ticket, CheckOutcome::Found(info(version))),
        Settle::Applied
    );
}

fn downloading(m: &mut UpdaterMachine, version: &str) -> DownloadTicket {
    found(m, version);
    m.begin_download(version).expect("begin_download")
}

/// Like `downloading`, but the manifest declares no size (the stream is the only source of truth).
fn downloading_unsized(m: &mut UpdaterMachine, version: &str) -> DownloadTicket {
    let check = m.begin_check().expect("begin_check");
    let mut update = info(version);
    update.size_bytes = None;
    assert_eq!(
        m.finish_check(check, CheckOutcome::Found(update)),
        Settle::Applied
    );
    m.begin_download(version).expect("begin_download")
}

fn ready(m: &mut UpdaterMachine, version: &str) {
    let ticket = downloading(m, version);
    assert_eq!(
        m.finish_download(ticket, DownloadOutcome::Complete { bytes: 100 }),
        Settle::Applied
    );
}

fn error_code(m: &UpdaterMachine) -> Option<ErrorCode> {
    match m.status() {
        UpdaterStatus::Error { code, .. } => Some(*code),
        _ => None,
    }
}

#[derive(Default)]
struct Gate {
    calls: usize,
    answer: Option<ExitGateError>,
}

impl ExitGate for Gate {
    fn begin_graceful_exit(&mut self) -> Result<(), ExitGateError> {
        self.calls += 1;
        match self.answer.take() {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }
}

fn json_of(m: &UpdaterMachine) -> serde_json::Value {
    serde_json::to_value(m.status()).expect("status serializes")
}

// ------------------------------------------------------------- configuration

#[test]
fn no_plugin_config_means_not_configured() {
    assert_eq!(
        UpdaterConfig::from_plugin_config(None),
        Err(DisabledReason::NotConfigured)
    );
    assert_eq!(
        UpdaterConfig::from_plugin_config(Some(&json!({}))),
        Err(DisabledReason::NotConfigured)
    );
    assert_eq!(
        UpdaterConfig::from_plugin_config(Some(&json!(null))),
        Err(DisabledReason::NotConfigured)
    );
    assert_eq!(
        UpdaterConfig::from_plugin_config(Some(&json!("nope"))),
        Err(DisabledReason::NotConfigured)
    );
}

#[test]
fn half_configured_updater_is_disabled_with_the_missing_part_named() {
    let key_only = json!({"pubkey": pubkey()});
    assert_eq!(
        UpdaterConfig::from_plugin_config(Some(&key_only)),
        Err(DisabledReason::MissingEndpoint)
    );
    let empty_endpoints = json!({"pubkey": pubkey(), "endpoints": []});
    assert_eq!(
        UpdaterConfig::from_plugin_config(Some(&empty_endpoints)),
        Err(DisabledReason::MissingEndpoint)
    );
    let endpoints_only = json!({"endpoints": ["https://updates.example.com/x"]});
    assert_eq!(
        UpdaterConfig::from_plugin_config(Some(&endpoints_only)),
        Err(DisabledReason::MissingPublicKey)
    );
    let blank_key = json!({"pubkey": "  ", "endpoints": ["https://updates.example.com/x"]});
    assert_eq!(
        UpdaterConfig::from_plugin_config(Some(&blank_key)),
        Err(DisabledReason::MissingPublicKey)
    );
}

#[test]
fn endpoints_must_be_https_without_credentials_and_bounded() {
    let with = |endpoints: serde_json::Value| {
        UpdaterConfig::from_plugin_config(Some(
            &json!({"pubkey": pubkey(), "endpoints": endpoints}),
        ))
    };
    for insecure in [
        "http://updates.example.com/x",
        "ftp://updates.example.com/x",
        "file:///c:/x",
        "javascript:alert(1)",
        "HTTP://updates.example.com/x",
    ] {
        assert_eq!(
            with(json!([insecure])),
            Err(DisabledReason::InsecureEndpoint),
            "{insecure}"
        );
    }
    for invalid in [
        "not a url",
        "https:///x",
        "https://user:pw@updates.example.com/x",
        "https://updates.example.com/x#frag",
        "https://updates.example.com/\u{7}",
    ] {
        assert_eq!(
            with(json!([invalid])),
            Err(DisabledReason::InvalidEndpoint),
            "{invalid:?}"
        );
    }
    assert_eq!(
        with(json!([
            "https://updates.example.com/x",
            "http://b.example.com/y"
        ])),
        Err(DisabledReason::InsecureEndpoint),
        "one bad entry poisons the list"
    );
    assert_eq!(with(json!([42])), Err(DisabledReason::InvalidEndpoint));
    let long = format!("https://updates.example.com/{}", "a".repeat(2100));
    assert_eq!(with(json!([long])), Err(DisabledReason::InvalidEndpoint));
    let four: Vec<String> = (0..=MAX_ENDPOINTS)
        .map(|i| format!("https://h{i}.example.com/x"))
        .collect();
    assert_eq!(with(json!(four)), Err(DisabledReason::InvalidEndpoint));
    let three: Vec<String> = (0..MAX_ENDPOINTS)
        .map(|i| format!("https://h{i}.example.com/x"))
        .collect();
    assert_eq!(
        with(json!(three.clone()))
            .expect("three endpoints are fine")
            .endpoints,
        three
    );
}

#[test]
fn public_key_must_be_a_base64_minisign_public_key() {
    let with = |key: &str| {
        UpdaterConfig::from_plugin_config(Some(
            &json!({"pubkey": key, "endpoints": ["https://updates.example.com/x"]}),
        ))
    };
    assert!(with(&pubkey()).is_ok());
    assert_eq!(
        with("not base64 !!!"),
        Err(DisabledReason::InvalidPublicKey)
    );
    assert_eq!(
        with(&base64_encode(b"hello world")),
        Err(DisabledReason::InvalidPublicKey)
    );
    assert_eq!(
        with(&base64_encode(
            b"untrusted comment: rsign encrypted secret key\nRWRTY0Iy\n"
        )),
        Err(DisabledReason::InvalidPublicKey),
        "a secret key is never accepted"
    );
    assert_eq!(
        with(&"A".repeat(5000)),
        Err(DisabledReason::InvalidPublicKey)
    );
}

#[test]
fn valid_config_round_trips() {
    let config = good_config();
    assert_eq!(config.pubkey, pubkey());
    assert_eq!(
        config.endpoints,
        vec![
            "https://updates.example.com/jasonshell/{{target}}/{{current_version}}/latest.json"
                .to_string()
        ]
    );
}

// ---------------------------------------------------------------- disabled

#[test]
fn disabled_machine_refuses_everything_and_says_why() {
    for reason in [
        DisabledReason::NotConfigured,
        DisabledReason::MissingPublicKey,
        DisabledReason::MissingEndpoint,
        DisabledReason::InsecureEndpoint,
    ] {
        let mut m = UpdaterMachine::new(CURRENT, Err(reason));
        match m.status() {
            UpdaterStatus::Disabled {
                reason: got,
                message,
                ..
            } => {
                assert_eq!(*got, reason);
                assert!(message.len() > 10, "truthful message for {reason:?}");
                assert!(
                    !message.contains("http"),
                    "message must not echo configuration values"
                );
            }
            other => panic!("expected Disabled, got {other:?}"),
        }
        assert_eq!(m.begin_check().unwrap_err(), Refusal::Disabled(reason));
        assert_eq!(
            m.begin_download("0.2.0").unwrap_err(),
            Refusal::Disabled(reason)
        );
        let mut gate = Gate::default();
        assert_eq!(
            m.request_install("0.2.0", &mut gate).unwrap_err(),
            Refusal::Disabled(reason)
        );
        assert_eq!(
            gate.calls, 0,
            "a disabled updater never reaches the exit gate"
        );
        assert_eq!(m.cancel(), CancelOutcome::NothingToCancel);
    }
}

#[test]
fn disabled_status_serializes_with_a_kebab_case_reason() {
    let m = UpdaterMachine::new(CURRENT, Err(DisabledReason::MissingPublicKey));
    let value = json_of(&m);
    assert_eq!(value["state"], "disabled");
    assert_eq!(value["reason"], "missing-public-key");
    assert!(value["message"]
        .as_str()
        .is_some_and(|text| !text.is_empty()));
}

#[test]
fn an_unparsable_current_version_disables_the_updater() {
    for bad in ["", "1.2", "v1.2.3", "1.2.3+meta", "banana"] {
        let m = UpdaterMachine::new(bad, Ok(good_config()));
        assert!(
            matches!(
                m.status(),
                UpdaterStatus::Disabled {
                    reason: DisabledReason::InvalidCurrentVersion,
                    ..
                }
            ),
            "{bad:?}"
        );
    }
}

// ----------------------------------------------------------------- happy path

#[test]
fn full_happy_path_with_exact_status_shapes() {
    let mut m = machine();
    assert_eq!(
        json_of(&m),
        json!({"state": "idle", "currentVersion": "0.1.0"})
    );

    let ticket = m.begin_check().unwrap();
    assert_eq!(json_of(&m), json!({"state": "checking"}));
    assert_eq!(
        m.finish_check(ticket, CheckOutcome::Found(info("0.2.0"))),
        Settle::Applied
    );
    assert_eq!(
        json_of(&m),
        json!({"state": "available", "currentVersion": "0.1.0", "version": "0.2.0", "notes": "Fixes.", "sizeBytes": 100})
    );

    let download = m.begin_download("0.2.0").unwrap();
    assert_eq!(
        json_of(&m),
        json!({"state": "downloading", "currentVersion": "0.1.0", "version": "0.2.0", "downloadedBytes": 0, "totalBytes": 100})
    );
    assert_eq!(
        m.record_progress(download, 40, Some(100)),
        Progress::Continue
    );
    assert_eq!(
        json_of(&m),
        json!({"state": "downloading", "currentVersion": "0.1.0", "version": "0.2.0", "downloadedBytes": 40, "totalBytes": 100})
    );
    assert_eq!(
        m.finish_download(download, DownloadOutcome::Complete { bytes: 100 }),
        Settle::Applied
    );
    assert_eq!(
        json_of(&m),
        json!({"state": "readyToInstall", "currentVersion": "0.1.0", "version": "0.2.0"})
    );

    let mut gate = Gate::default();
    assert_eq!(
        m.request_install("0.2.0", &mut gate),
        Ok(InstallAdmitted {
            version: "0.2.0".to_string()
        })
    );
    assert_eq!(gate.calls, 1);
    assert_eq!(
        json_of(&m),
        json!({"state": "installing", "currentVersion": "0.1.0", "version": "0.2.0"})
    );
}

/// The updater feed delivers this status alone, so a frame after a resubscribe must be self-sufficient: every
/// state the Settings surface renders carries the running version (only "checking" keeps the previous line).
#[test]
fn every_rendered_status_carries_the_running_version() {
    let current = |m: &UpdaterMachine| json_of(m)["currentVersion"] == json!("0.1.0");

    for reason in [
        DisabledReason::NotConfigured,
        DisabledReason::InsecureEndpoint,
    ] {
        let disabled = UpdaterMachine::new(CURRENT, Err(reason));
        assert!(current(&disabled), "disabled {reason:?}");
    }

    let mut m = machine();
    assert!(current(&m), "idle");
    let ticket = m.begin_check().unwrap();
    assert!(
        json_of(&m).get("currentVersion").is_none(),
        "checking stays bare"
    );
    m.finish_check(ticket, CheckOutcome::Failed(ErrorCode::Network));
    assert_eq!(json_of(&m)["state"], json!("error"));
    assert!(current(&m), "error after a failed check");

    let ticket = downloading(&mut m, "0.2.0");
    assert!(current(&m), "downloading");
    m.finish_download(ticket, DownloadOutcome::Complete { bytes: 100 });
    assert!(current(&m), "readyToInstall");
    m.request_install("0.2.0", &mut Gate::default()).unwrap();
    assert!(current(&m), "installing");
}

#[test]
fn no_update_is_up_to_date_and_can_be_rechecked() {
    let mut m = machine();
    let ticket = m.begin_check().unwrap();
    assert_eq!(
        m.finish_check(ticket, CheckOutcome::NoUpdate),
        Settle::Applied
    );
    assert_eq!(
        json_of(&m),
        json!({"state": "upToDate", "currentVersion": "0.1.0"})
    );
    assert!(m.begin_check().is_ok());
}

#[test]
fn failed_check_is_an_error_and_recoverable() {
    let mut m = machine();
    let ticket = m.begin_check().unwrap();
    m.finish_check(ticket, CheckOutcome::Failed(ErrorCode::Network));
    assert_eq!(error_code(&m), Some(ErrorCode::Network));
    let value = json_of(&m);
    assert_eq!(value["state"], "error");
    assert_eq!(value["code"], "network");
    assert!(value["message"]
        .as_str()
        .is_some_and(|text| !text.is_empty()));
    assert!(m.begin_check().is_ok(), "retry after an error");
}

// ------------------------------------------------------------------- versions

#[test]
fn downgrades_and_equal_versions_are_never_offered() {
    let cases = [
        ("0.0.9", Some(ErrorCode::DowngradeRefused)),
        ("0.1.0", None),
    ];
    for (version, expected) in cases {
        let mut m = machine();
        found(&mut m, version);
        match expected {
            Some(code) => assert_eq!(error_code(&m), Some(code), "{version}"),
            None => assert!(
                matches!(m.status(), UpdaterStatus::UpToDate { .. }),
                "{version}"
            ),
        }
        assert_eq!(
            m.begin_download(version).unwrap_err(),
            Refusal::NotAvailable,
            "{version} must not be downloadable"
        );
    }
}

#[test]
fn versions_compare_numerically_not_lexicographically() {
    let mut m = UpdaterMachine::new("0.9.0", Ok(good_config()));
    found(&mut m, "0.10.0");
    assert!(matches!(m.status(), UpdaterStatus::Available { version, .. } if version == "0.10.0"));
    let mut m = UpdaterMachine::new("0.10.0", Ok(good_config()));
    found(&mut m, "0.9.0");
    assert_eq!(error_code(&m), Some(ErrorCode::DowngradeRefused));
}

#[test]
fn prerelease_candidates_are_refused_unless_already_on_a_prerelease() {
    let mut m = machine();
    found(&mut m, "0.2.0-beta.1");
    assert_eq!(error_code(&m), Some(ErrorCode::PrereleaseRefused));
    let mut m = UpdaterMachine::new("0.2.0-beta.1", Ok(good_config()));
    found(&mut m, "0.2.0-beta.2");
    assert!(matches!(m.status(), UpdaterStatus::Available { .. }));
    let mut m = UpdaterMachine::new("0.2.0-beta.1", Ok(good_config()));
    found(&mut m, "0.2.0");
    assert!(
        matches!(m.status(), UpdaterStatus::Available { .. }),
        "the release after a prerelease is an upgrade"
    );
}

#[test]
fn malformed_candidate_versions_are_an_error() {
    let long = "1".repeat(65);
    for bad in [
        "",
        "abc",
        "1.2",
        "01.2.3",
        "1.2.3+build",
        "v1.2.3",
        "1.2.3 ",
        "1.2.3\n",
        long.as_str(),
    ] {
        let mut m = machine();
        found(&mut m, bad);
        assert_eq!(error_code(&m), Some(ErrorCode::InvalidVersion), "{bad:?}");
    }
}

// --------------------------------------------------------------- url and size

#[test]
fn download_url_must_be_https_without_credentials() {
    for url in [
        "http://updates.example.com/s.exe",
        "ftp://updates.example.com/s.exe",
        "file:///c:/s.exe",
        "https://user:pw@updates.example.com/s.exe",
        "",
    ] {
        let mut m = machine();
        let ticket = m.begin_check().unwrap();
        let mut update = info("0.2.0");
        update.download_url = url.to_string();
        m.finish_check(ticket, CheckOutcome::Found(update));
        assert_eq!(
            error_code(&m),
            Some(ErrorCode::InsecureDownloadUrl),
            "{url:?}"
        );
    }
    let mut m = machine();
    found(&mut m, "0.2.0");
    assert!(matches!(m.status(), UpdaterStatus::Available { .. }));
}

#[test]
fn declared_size_above_the_cap_is_refused_at_check_time_and_the_cap_itself_is_allowed() {
    let mut m = machine();
    let ticket = m.begin_check().unwrap();
    let mut update = info("0.2.0");
    update.size_bytes = Some(MAX_DOWNLOAD_BYTES + 1);
    m.finish_check(ticket, CheckOutcome::Found(update));
    assert_eq!(error_code(&m), Some(ErrorCode::TooLarge));

    let mut m = machine();
    let ticket = m.begin_check().unwrap();
    let mut update = info("0.2.0");
    update.size_bytes = Some(MAX_DOWNLOAD_BYTES);
    m.finish_check(ticket, CheckOutcome::Found(update));
    assert!(matches!(m.status(), UpdaterStatus::Available { .. }));
}

#[test]
fn release_notes_are_truncated_to_the_cap_on_a_char_boundary() {
    let mut m = machine();
    let ticket = m.begin_check().unwrap();
    let mut update = info("0.2.0");
    update.notes = Some("\u{00e9}".repeat(MAX_NOTES_CHARS + 500));
    m.finish_check(ticket, CheckOutcome::Found(update));
    match m.status() {
        UpdaterStatus::Available {
            notes: Some(notes), ..
        } => assert_eq!(notes.chars().count(), MAX_NOTES_CHARS),
        other => panic!("expected Available with notes, got {other:?}"),
    }
}

#[test]
fn progress_beyond_the_cap_aborts_and_errors() {
    let mut m = machine();
    let ticket = downloading_unsized(&mut m, "0.2.0");
    assert_eq!(
        m.record_progress(ticket, MAX_DOWNLOAD_BYTES, None),
        Progress::Continue,
        "exactly the cap is allowed"
    );
    assert_eq!(
        m.record_progress(ticket, MAX_DOWNLOAD_BYTES + 1, None),
        Progress::Abort
    );
    assert_eq!(error_code(&m), Some(ErrorCode::TooLarge));

    let mut m = machine();
    let ticket = downloading_unsized(&mut m, "0.2.0");
    assert_eq!(
        m.record_progress(ticket, 10, Some(MAX_DOWNLOAD_BYTES + 1)),
        Progress::Abort,
        "a total above the cap is refused up front"
    );
    assert_eq!(error_code(&m), Some(ErrorCode::TooLarge));
}

#[test]
fn more_bytes_than_the_declared_total_is_a_size_mismatch() {
    let mut m = machine();
    let ticket = downloading(&mut m, "0.2.0");
    assert_eq!(m.record_progress(ticket, 101, Some(100)), Progress::Abort);
    assert_eq!(error_code(&m), Some(ErrorCode::SizeMismatch));
}

#[test]
fn completing_with_a_different_size_than_declared_never_becomes_ready() {
    for bytes in [99, 101, 0] {
        let mut m = machine();
        let ticket = downloading(&mut m, "0.2.0");
        assert_eq!(
            m.finish_download(ticket, DownloadOutcome::Complete { bytes }),
            Settle::Applied
        );
        assert_eq!(error_code(&m), Some(ErrorCode::SizeMismatch), "{bytes}");
        let mut gate = Gate::default();
        assert!(m.request_install("0.2.0", &mut gate).is_err());
        assert_eq!(gate.calls, 0);
    }
}

#[test]
fn a_failed_download_is_an_error_and_a_new_check_recovers() {
    let mut m = machine();
    let ticket = downloading(&mut m, "0.2.0");
    m.finish_download(
        ticket,
        DownloadOutcome::Failed(ErrorCode::VerificationFailed),
    );
    assert_eq!(error_code(&m), Some(ErrorCode::VerificationFailed));
    assert!(m.begin_check().is_ok());
}

// ---------------------------------------------------------------- single flight

#[test]
fn only_one_operation_runs_at_a_time() {
    let mut m = machine();
    let _check = m.begin_check().unwrap();
    assert_eq!(
        m.begin_check().unwrap_err(),
        Refusal::Busy,
        "second check while checking"
    );
    assert_eq!(
        m.begin_download("0.2.0").unwrap_err(),
        Refusal::NotAvailable,
        "nothing to download while checking"
    );

    let mut m = machine();
    let _download = downloading(&mut m, "0.2.0");
    assert_eq!(m.begin_check().unwrap_err(), Refusal::Busy);
    assert_eq!(m.begin_download("0.2.0").unwrap_err(), Refusal::Busy);

    let mut m = machine();
    ready(&mut m, "0.2.0");
    assert_eq!(
        m.begin_check().unwrap_err(),
        Refusal::Busy,
        "a ready update is not silently discarded by a re-check"
    );
    assert_eq!(m.begin_download("0.2.0").unwrap_err(), Refusal::Busy);

    let mut m = machine();
    ready(&mut m, "0.2.0");
    m.request_install("0.2.0", &mut Gate::default()).unwrap();
    assert_eq!(m.begin_check().unwrap_err(), Refusal::Busy);
    assert_eq!(m.begin_download("0.2.0").unwrap_err(), Refusal::Busy);
}

#[test]
fn download_requires_the_exact_available_version() {
    let mut m = machine();
    assert_eq!(
        m.begin_download("0.2.0").unwrap_err(),
        Refusal::NotAvailable
    );
    found(&mut m, "0.2.0");
    assert_eq!(
        m.begin_download("0.3.0").unwrap_err(),
        Refusal::VersionMismatch
    );
    assert_eq!(m.begin_download("").unwrap_err(), Refusal::VersionMismatch);
    assert!(
        matches!(m.status(), UpdaterStatus::Available { .. }),
        "a refused download changes nothing"
    );
    assert!(m.begin_download("0.2.0").is_ok());
}

// --------------------------------------------------------------------- cancel

#[test]
fn cancelling_a_check_returns_to_idle_and_invalidates_its_ticket() {
    let mut m = machine();
    let ticket = m.begin_check().unwrap();
    assert_eq!(m.cancel(), CancelOutcome::Cancelled);
    assert_eq!(
        json_of(&m),
        json!({"state": "idle", "currentVersion": "0.1.0"})
    );
    assert_eq!(
        m.finish_check(ticket, CheckOutcome::Found(info("0.2.0"))),
        Settle::Stale
    );
    assert!(
        matches!(m.status(), UpdaterStatus::Idle { .. }),
        "a late result never resurrects a cancelled check"
    );
    let second = m.begin_check().unwrap();
    assert_ne!(second, ticket);
}

#[test]
fn cancelling_a_download_returns_to_available_and_aborts_its_ticket() {
    let mut m = machine();
    let ticket = downloading(&mut m, "0.2.0");
    assert_eq!(m.cancel(), CancelOutcome::Cancelled);
    assert!(matches!(m.status(), UpdaterStatus::Available { version, .. } if version == "0.2.0"));
    assert_eq!(m.record_progress(ticket, 50, Some(100)), Progress::Abort);
    assert_eq!(
        m.finish_download(ticket, DownloadOutcome::Complete { bytes: 100 }),
        Settle::Stale
    );
    assert!(matches!(m.status(), UpdaterStatus::Available { .. }));
    assert!(
        m.begin_download("0.2.0").is_ok(),
        "a fresh download can start after cancel"
    );
}

#[test]
fn discarding_a_ready_update_returns_to_available() {
    let mut m = machine();
    ready(&mut m, "0.2.0");
    assert_eq!(m.cancel(), CancelOutcome::Cancelled);
    assert!(matches!(m.status(), UpdaterStatus::Available { version, .. } if version == "0.2.0"));
    let mut gate = Gate::default();
    assert_eq!(
        m.request_install("0.2.0", &mut gate).unwrap_err(),
        Refusal::NotReady
    );
    assert_eq!(gate.calls, 0);
}

#[test]
fn cancel_has_nothing_to_do_when_idle_and_is_too_late_once_installing() {
    let mut m = machine();
    assert_eq!(m.cancel(), CancelOutcome::NothingToCancel);
    ready(&mut m, "0.2.0");
    m.request_install("0.2.0", &mut Gate::default()).unwrap();
    assert_eq!(m.cancel(), CancelOutcome::TooLate);
    assert!(matches!(m.status(), UpdaterStatus::Installing { .. }));
}

#[test]
fn tickets_from_an_earlier_cycle_are_stale() {
    let mut m = machine();
    let old = m.begin_check().unwrap();
    m.finish_check(old, CheckOutcome::NoUpdate);
    let new = m.begin_check().unwrap();
    assert_eq!(
        m.finish_check(old, CheckOutcome::Found(info("0.2.0"))),
        Settle::Stale
    );
    assert!(
        matches!(m.status(), UpdaterStatus::Checking),
        "the stale result is ignored while the new check runs"
    );
    assert_eq!(m.finish_check(new, CheckOutcome::NoUpdate), Settle::Applied);
}

// ------------------------------------------------------------ install: confirm

#[test]
fn install_needs_the_exact_confirmed_version() {
    for confirmed in ["", "0.2.1", "0.2", "v0.2.0", " 0.2.0", "0.2.0 "] {
        let mut m = machine();
        ready(&mut m, "0.2.0");
        let mut gate = Gate::default();
        assert_eq!(
            m.request_install(confirmed, &mut gate).unwrap_err(),
            Refusal::ConfirmationMismatch,
            "{confirmed:?}"
        );
        assert_eq!(gate.calls, 0, "no exit is requested without confirmation");
        assert!(matches!(m.status(), UpdaterStatus::ReadyToInstall { .. }));
    }
}

#[test]
fn install_is_refused_unless_an_update_is_downloaded_and_verified() {
    let mut idle = machine();
    let mut available = machine();
    found(&mut available, "0.2.0");
    let mut downloading_machine = machine();
    let _ticket = downloading(&mut downloading_machine, "0.2.0");
    let mut gate = Gate::default();
    assert_eq!(
        idle.request_install("0.2.0", &mut gate).unwrap_err(),
        Refusal::NotReady
    );
    assert_eq!(
        available.request_install("0.2.0", &mut gate).unwrap_err(),
        Refusal::NotReady
    );
    assert_eq!(
        downloading_machine
            .request_install("0.2.0", &mut gate)
            .unwrap_err(),
        Refusal::Busy
    );
    assert_eq!(gate.calls, 0);
}

// ---------------------------------------------------------- install: graceful exit

#[test]
fn install_is_admitted_only_through_the_graceful_exit_gate_and_exactly_once() {
    let mut m = machine();
    ready(&mut m, "0.2.0");
    let mut gate = Gate::default();
    assert!(m.request_install("0.2.0", &mut gate).is_ok());
    assert_eq!(gate.calls, 1);
    assert_eq!(
        m.request_install("0.2.0", &mut gate).unwrap_err(),
        Refusal::Busy,
        "a second install request is single-flight"
    );
    assert_eq!(gate.calls, 1, "the gate is never asked twice");
}

#[test]
fn a_refusing_gate_leaves_the_update_ready_and_reports_why() {
    let mut m = machine();
    ready(&mut m, "0.2.0");
    let mut gate = Gate {
        calls: 0,
        answer: Some(ExitGateError::InProgress),
    };
    assert_eq!(
        m.request_install("0.2.0", &mut gate).unwrap_err(),
        Refusal::ExitInProgress
    );
    assert_eq!(gate.calls, 1);
    assert!(
        matches!(m.status(), UpdaterStatus::ReadyToInstall { .. }),
        "not Installing: the process is not leaving through us"
    );

    let mut gate = Gate {
        calls: 0,
        answer: Some(ExitGateError::Unavailable),
    };
    assert_eq!(
        m.request_install("0.2.0", &mut gate).unwrap_err(),
        Refusal::ExitUnavailable
    );
    assert!(matches!(m.status(), UpdaterStatus::ReadyToInstall { .. }));

    let mut gate = Gate::default();
    assert!(
        m.request_install("0.2.0", &mut gate).is_ok(),
        "the retry succeeds once the gate allows it"
    );
}

#[test]
fn once_exit_is_in_progress_nothing_new_starts_and_install_never_reaches_the_gate() {
    let mut m = machine();
    ready(&mut m, "0.2.0");
    m.note_exit_in_progress();
    let mut gate = Gate::default();
    assert_eq!(
        m.request_install("0.2.0", &mut gate).unwrap_err(),
        Refusal::ExitInProgress
    );
    assert_eq!(gate.calls, 0);
    assert_eq!(m.begin_check().unwrap_err(), Refusal::ExitInProgress);
    assert_eq!(
        m.begin_download("0.2.0").unwrap_err(),
        Refusal::ExitInProgress
    );

    let mut fresh = machine();
    fresh.note_exit_in_progress();
    assert_eq!(fresh.begin_check().unwrap_err(), Refusal::ExitInProgress);
}

#[test]
fn an_in_flight_operation_may_still_settle_after_exit_begins() {
    let mut m = machine();
    let ticket = m.begin_check().unwrap();
    m.note_exit_in_progress();
    assert_eq!(
        m.finish_check(ticket, CheckOutcome::NoUpdate),
        Settle::Applied,
        "settling is bookkeeping, not new work"
    );
}

// Same vectors as tests/releaseOverlay.test.mjs: the overlay generator and the runtime must agree on what a public
// key is, otherwise a build could ship an updater that is silently disabled (or, worse, accept a key it should not).
fn key_file(line: &str, comment: &str) -> String {
    base64_encode(format!("{comment}\n{line}\n").as_bytes())
}

fn key_body(extra: usize, prefix: [u8; 2]) -> Vec<u8> {
    let mut bytes = prefix.to_vec();
    bytes.extend((0..extra).map(|index| ((index * 7 + 3) % 256) as u8));
    bytes
}

#[test]
fn public_key_rule_matches_the_overlay_generator_vectors() {
    const COMMENT: &str = "untrusted comment: minisign public key: 0123456789ABCDEF";
    let with = |key: &str| {
        UpdaterConfig::from_plugin_config(Some(
            &json!({"pubkey": key, "endpoints": ["https://updates.example.com/x"]}),
        ))
    };
    assert!(with(&key_file(&base64_encode(&key_body(40, *b"Ed")), COMMENT)).is_ok());
    let rejected = [
        (
            "41 bytes",
            key_file(&base64_encode(&key_body(39, *b"Ed")), COMMENT),
        ),
        (
            "43 bytes",
            key_file(&base64_encode(&key_body(41, *b"Ed")), COMMENT),
        ),
        (
            "wrong algorithm",
            key_file(&base64_encode(&key_body(40, *b"Xd")), COMMENT),
        ),
        (
            "key line missing",
            base64_encode(format!("{COMMENT}\n").as_bytes()),
        ),
        (
            "comment missing",
            base64_encode(format!("{}\n", base64_encode(&key_body(40, *b"Ed"))).as_bytes()),
        ),
        (
            "secret key comment",
            key_file(
                &base64_encode(&key_body(40, *b"Ed")),
                "untrusted comment: rsign encrypted SECRET key",
            ),
        ),
        ("key line not base64", key_file(&"!".repeat(56), COMMENT)),
    ];
    for (name, key) in rejected {
        assert_eq!(with(&key), Err(DisabledReason::InvalidPublicKey), "{name}");
    }
}

#[test]
fn the_plugins_dangerous_switches_disable_the_updater() {
    for key in [
        "dangerousInsecureTransportProtocol",
        "dangerousAcceptInvalidCerts",
        "dangerousAcceptInvalidHostnames",
    ] {
        let mut config =
            json!({"pubkey": pubkey(), "endpoints": ["https://updates.example.com/x"]});
        config[key] = json!(true);
        assert_eq!(
            UpdaterConfig::from_plugin_config(Some(&config)),
            Err(DisabledReason::InsecureEndpoint),
            "{key} must never be honoured by a shipped build"
        );
    }
}
