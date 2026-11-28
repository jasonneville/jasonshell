//! SEC-03: repository trust gate for user-triggered Git actions.
//!
//! A repository can carry executable behavior (hooks, helper programs named in
//! local config) and can live on media the user does not control (removable or
//! network drives). Automatic reads never run any of it (see the hardening in
//! `git_status.rs`), but a user-triggered mutation or remote operation keeps
//! normal hooks. Those actions therefore require an explicit, in-memory trust
//! decision per repository (common git dir) and risk fingerprint.
//!
//! Flow: the gate denies with a single-use, short-lived token bound to the
//! repository and its current fingerprint; the UI shows readable reasons and,
//! on confirmation, calls `trust_repository` with that token. Trust is never
//! persisted and lapses as soon as the fingerprint (risky config values or hook
//! contents) changes.

use super::git_status::{self, GitCommandError, GitRunMode};
use crate::ipc::error::IpcError;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const TOKEN_TTL: Duration = Duration::from_secs(120);
const MAX_PENDING_TOKENS: usize = 256;
const MAX_HOOK_BYTES: u64 = 4 * 1024 * 1024;
const MAX_HOOK_FILES: usize = 256;
const MAX_REASON_PART_CHARS: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DriveKind {
    Fixed,
    Removable,
    Network,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RepoRisk {
    /// Stable reason codes without config values or paths:
    /// `removableDrive`, `networkDrive`, `hooks:<file name>`, `config:<dotted key>`.
    pub reasons: Vec<String>,
    /// Changes whenever the reasons, risky config values or hook contents change.
    pub fingerprint: String,
    /// Canonical common git dir: the identity trust is keyed on.
    pub common_dir: String,
}

struct PendingToken {
    common_dir: String,
    fingerprint: String,
    issued: Instant,
    sequence: u64,
}

#[derive(Default)]
struct TrustState {
    pending: HashMap<String, PendingToken>,
    trusted: HashSet<(String, String)>,
}

fn state() -> &'static Mutex<TrustState> {
    static STATE: OnceLock<Mutex<TrustState>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(TrustState::default()))
}

fn lock_state() -> std::sync::MutexGuard<'static, TrustState> {
    state()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[cfg(test)]
thread_local! {
    static DRIVE_OVERRIDE: std::cell::Cell<Option<DriveKind>> = const { std::cell::Cell::new(None) };
    static CLOCK_OFFSET: std::cell::Cell<Duration> = const { std::cell::Cell::new(Duration::ZERO) };
}

#[cfg(test)]
pub(crate) fn override_drive_kind_for_tests(kind: DriveKind) -> impl Drop {
    struct Restore(Option<DriveKind>);
    impl Drop for Restore {
        fn drop(&mut self) {
            DRIVE_OVERRIDE.with(|cell| cell.set(self.0));
        }
    }
    Restore(DRIVE_OVERRIDE.with(|cell| cell.replace(Some(kind))))
}

#[cfg(test)]
pub(crate) fn advance_clock_for_tests(by: Duration) {
    CLOCK_OFFSET.with(|cell| cell.set(cell.get() + by));
}

fn now() -> Instant {
    #[cfg(test)]
    {
        Instant::now() + CLOCK_OFFSET.with(|cell| cell.get())
    }
    #[cfg(not(test))]
    {
        Instant::now()
    }
}

fn drive_kind(path: &Path) -> DriveKind {
    #[cfg(test)]
    if let Some(kind) = DRIVE_OVERRIDE.with(|cell| cell.get()) {
        return kind;
    }
    real_drive_kind(path)
}

#[cfg(windows)]
fn real_drive_kind(path: &Path) -> DriveKind {
    use std::path::{Component, Prefix};
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::GetDriveTypeW;

    // winbase.h; the constants live behind a feature this crate does not enable.
    const DRIVE_REMOVABLE: u32 = 2;
    const DRIVE_REMOTE: u32 = 4;

    let Ok(absolute) = std::path::absolute(path) else {
        return DriveKind::Network;
    };
    let Some(Component::Prefix(prefix)) = absolute.components().next() else {
        return DriveKind::Fixed;
    };
    match prefix.kind() {
        Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => {
            let root: Vec<u16> = format!("{}:\\", char::from(letter.to_ascii_uppercase()))
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            // SAFETY: `root` is a NUL-terminated UTF-16 buffer alive for the call.
            match unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) } {
                DRIVE_REMOVABLE => DriveKind::Removable,
                DRIVE_REMOTE => DriveKind::Network,
                _ => DriveKind::Fixed,
            }
        }
        // UNC, device and unknown prefixes are not a local fixed volume.
        _ => DriveKind::Network,
    }
}

#[cfg(not(windows))]
fn real_drive_kind(_path: &Path) -> DriveKind {
    DriveKind::Fixed
}

/// One `scope NUL key [NL value] NUL` record of `git config -z --show-scope --list`.
struct ConfigEntry<'a> {
    scope: &'a str,
    key: &'a str,
    value: &'a str,
}

fn parse_config_list(output: &[u8]) -> Result<Vec<ConfigEntry<'_>>, String> {
    const MALFORMED: &str = "Git configuration output was malformed";
    let mut fields: Vec<&[u8]> = output.split(|byte| *byte == 0).collect();
    if fields.last().is_some_and(|last| last.is_empty()) {
        fields.pop();
    }
    if fields.len() % 2 != 0 {
        return Err(MALFORMED.to_string());
    }
    let mut entries = Vec::with_capacity(fields.len() / 2);
    for pair in fields.chunks(2) {
        let scope = std::str::from_utf8(pair[0]).map_err(|_| MALFORMED.to_string())?;
        let record = std::str::from_utf8(pair[1]).map_err(|_| MALFORMED.to_string())?;
        let (key, value) = record.split_once('\n').unwrap_or((record, ""));
        entries.push(ConfigEntry { scope, key, value });
    }
    Ok(entries)
}

/// Unicode format controls (bidi overrides, zero-width and tag characters): invisible text must not
/// be able to disguise a reason shown in the trust prompt.
fn is_format_control(ch: char) -> bool {
    matches!(ch,
        '\u{00AD}' | '\u{061C}' | '\u{180E}' | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}'
        | '\u{2060}'..='\u{206F}' | '\u{FEFF}' | '\u{FFF9}'..='\u{FFFB}' | '\u{E0000}'..='\u{E007F}')
}

/// Names inside a reason code: no path separators, control or format characters, at most 64 chars.
fn sanitize_reason_part(part: &str) -> String {
    part.chars()
        .filter(|ch| !is_format_control(*ch))
        .map(|ch| {
            if matches!(ch, '/' | '\\') || ch.is_control() {
                '_'
            } else {
                ch
            }
        })
        .take(MAX_REASON_PART_CHARS)
        .collect()
}

/// The reason key for a risky local config entry, or `None` when it is benign.
fn risky_config_key(key: &str, value: &str) -> Option<String> {
    let (section, rest) = key.split_once('.')?;
    let (middle, variable) = match rest.rsplit_once('.') {
        Some((middle, variable)) => (Some(middle), variable),
        None => (None, rest),
    };
    let variable_lower = variable.to_ascii_lowercase();
    match (section.to_ascii_lowercase().as_str(), middle) {
        ("core", None)
            if matches!(
                variable_lower.as_str(),
                "hookspath" | "sshcommand" | "askpass" | "gitproxy" | "alternaterefscommand"
            ) =>
        {
            Some(format!("core.{variable_lower}"))
        }
        ("credential", _) if variable_lower == "helper" => {
            // An empty helper only resets the list; it runs nothing.
            (!value.trim().is_empty()).then(|| "credential.helper".to_string())
        }
        ("gpg", None) if variable_lower == "program" => Some("gpg.program".to_string()),
        ("gpg", Some(format)) if variable_lower == "defaultkeycommand" => Some(format!(
            "gpg.{}.defaultkeycommand",
            sanitize_reason_part(format)
        )),
        ("gpg", Some(format)) if variable_lower == "program" => {
            Some(format!("gpg.{}.program", sanitize_reason_part(format)))
        }
        ("remote", Some(name))
            if matches!(variable_lower.as_str(), "uploadpack" | "receivepack") =>
        {
            Some(format!(
                "remote.{}.{variable_lower}",
                sanitize_reason_part(name)
            ))
        }
        ("merge", Some(name)) if variable_lower == "driver" => {
            Some(format!("merge.{}.driver", sanitize_reason_part(name)))
        }
        ("filter", Some(name))
            if matches!(variable_lower.as_str(), "clean" | "smudge" | "process") =>
        {
            if name == "lfs" && super::git_refresh::is_standard_lfs_value(&variable_lower, value) {
                None
            } else {
                Some(format!(
                    "filter.{}.{variable_lower}",
                    sanitize_reason_part(name)
                ))
            }
        }
        _ => None,
    }
}

fn hooks_directory(toplevel: &Path, common_dir: &Path, hooks_path: Option<&str>) -> PathBuf {
    match hooks_path.map(str::trim).filter(|value| !value.is_empty()) {
        Some(value) => {
            let path = Path::new(value);
            if path.is_absolute() {
                path.to_path_buf()
            } else {
                toplevel.join(path)
            }
        }
        None => common_dir.join("hooks"),
    }
}

/// Regular, non-`.sample` files of the hooks directory with their contents
/// hashed (never executed). Mode bits are not consulted: on Windows every file
/// is "executable" to Git's shell.
#[derive(Default)]
struct HookScan {
    hooks: BTreeMap<String, String>,
    /// Digest of the names beyond `MAX_HOOK_FILES`; `Some` means the directory was too big to hash fully.
    overflow: Option<String>,
}

fn scan_hooks(dir: &Path) -> HookScan {
    let mut scan = HookScan::default();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return scan;
    };
    let mut overflow_names: Vec<String> = Vec::new();
    // `.sample` files are filtered before the cap so padding cannot push a real hook out of view.
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.to_ascii_lowercase().ends_with(".sample") {
            continue;
        }
        if scan.hooks.len() >= MAX_HOOK_FILES {
            overflow_names.push(name);
            continue;
        }
        let path = entry.path();
        let Ok(metadata) = std::fs::metadata(&path) else {
            continue;
        };
        if !metadata.is_file() {
            continue;
        }
        let mut hasher = Sha256::new();
        hasher.update(metadata.len().to_le_bytes());
        if let Ok(file) = std::fs::File::open(&path) {
            let mut buffer = Vec::new();
            let _ = file.take(MAX_HOOK_BYTES).read_to_end(&mut buffer);
            hasher.update(&buffer);
        }
        scan.hooks.insert(name, format!("{:x}", hasher.finalize()));
    }
    if !overflow_names.is_empty() {
        overflow_names.sort();
        let mut hasher = Sha256::new();
        for name in &overflow_names {
            hasher.update(name.as_bytes());
            hasher.update(b"\0");
        }
        scan.overflow = Some(format!("{:x}", hasher.finalize()));
    }
    scan
}

/// Pure read-side assessment: spawns only Read-mode git and never runs a hook.
pub(crate) fn assess_repository_risk(repo_root: &Path) -> Result<RepoRisk, String> {
    assess_if_repository(repo_root)?.ok_or_else(|| NOT_REPOSITORY.to_string())
}

const NOT_REPOSITORY: &str = "Git repository unavailable";

/// `Ok(None)` when `repo_root` is not inside a repository.
fn assess_if_repository(repo_root: &Path) -> Result<Option<RepoRisk>, String> {
    let Some(identity) = git_status::fresh_repo_identity(repo_root)? else {
        return Ok(None);
    };
    let output = git_status::run_git_command(
        &identity.toplevel,
        &["config", "-z", "--show-scope", "--list"],
        None,
        GitRunMode::Read,
    )
    .map_err(GitCommandError::into_message)?;
    if output.stdout_truncated {
        return Err("Git configuration was too large to inspect".to_string());
    }
    let entries = parse_config_list(&output.stdout)?;

    let mut reasons: BTreeSet<String> = BTreeSet::new();
    let mut risky_values: BTreeSet<(String, String)> = BTreeSet::new();
    let mut hooks_path: Option<&str> = None;
    for entry in &entries {
        if !matches!(entry.scope, "local" | "worktree") {
            continue;
        }
        if entry.key.eq_ignore_ascii_case("core.hookspath") {
            hooks_path = Some(entry.value);
        }
        if let Some(reason_key) = risky_config_key(entry.key, entry.value) {
            reasons.insert(format!("config:{reason_key}"));
            risky_values.insert((entry.key.to_string(), entry.value.to_string()));
        }
    }

    let HookScan { hooks, overflow } = scan_hooks(&hooks_directory(
        &identity.toplevel,
        &identity.common_dir,
        hooks_path,
    ));
    for name in hooks.keys() {
        reasons.insert(format!("hooks:{}", sanitize_reason_part(name)));
    }
    if overflow.is_some() {
        reasons.insert("hooks:too-many-files".to_string());
    }

    let mut kinds = BTreeSet::new();
    for path in [&identity.toplevel, &identity.common_dir] {
        match drive_kind(path) {
            DriveKind::Fixed => {}
            DriveKind::Removable => {
                kinds.insert("removableDrive");
            }
            DriveKind::Network => {
                kinds.insert("networkDrive");
            }
        }
    }
    reasons.extend(kinds.into_iter().map(str::to_string));

    let mut hasher = Sha256::new();
    for reason in &reasons {
        hasher.update(b"reason\0");
        hasher.update(reason.as_bytes());
        hasher.update(b"\0");
    }
    for (key, value) in &risky_values {
        hasher.update(b"config\0");
        hasher.update(key.as_bytes());
        hasher.update(b"\0");
        hasher.update(value.as_bytes());
        hasher.update(b"\0");
    }
    if let Some(digest) = &overflow {
        hasher.update(b"hook-overflow\0");
        hasher.update(digest.as_bytes());
        hasher.update(b"\0");
    }
    for (name, digest) in &hooks {
        hasher.update(b"hook\0");
        hasher.update(name.as_bytes());
        hasher.update(b"\0");
        hasher.update(digest.as_bytes());
        hasher.update(b"\0");
    }
    Ok(Some(RepoRisk {
        reasons: reasons.into_iter().collect(),
        fingerprint: format!("{:x}", hasher.finalize()),
        common_dir: identity.common_dir.to_string_lossy().into_owned(),
    }))
}

/// 256 bits from the OS CSPRNG (`BCryptGenRandom`); the token is the only proof of a fresh prompt.
fn new_token(common_dir: &str, fingerprint: &str, sequence: u64) -> Result<String, IpcError> {
    let mut bytes = [0u8; 32];
    fill_random(&mut bytes).map_err(|_| {
        IpcError::internal("Secure random generator unavailable; Git action not run")
    })?;
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hasher.update(sequence.to_le_bytes());
    hasher.update(common_dir.as_bytes());
    hasher.update(fingerprint.as_bytes());
    Ok(format!("{:x}", hasher.finalize()))
}

#[cfg(windows)]
fn fill_random(buffer: &mut [u8]) -> Result<(), ()> {
    use windows::Win32::Security::Cryptography::{
        BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG,
    };
    // SAFETY: `buffer` is a valid writable slice for the duration of the call.
    let status = unsafe { BCryptGenRandom(None, buffer, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
    // A failed CSPRNG must never degrade into a guessable token: the caller fails closed.
    if status.is_ok() {
        Ok(())
    } else {
        Err(())
    }
}

#[cfg(not(windows))]
fn fill_random(buffer: &mut [u8]) -> Result<(), ()> {
    use std::hash::{BuildHasher, Hasher};
    for chunk in buffer.chunks_mut(8) {
        let value = std::collections::hash_map::RandomState::new()
            .build_hasher()
            .finish();
        chunk.copy_from_slice(&value.to_le_bytes()[..chunk.len()]);
    }
    Ok(())
}

fn issue_token(risk: &RepoRisk) -> Result<String, IpcError> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(1);
    let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let token = new_token(&risk.common_dir, &risk.fingerprint, sequence)?;
    let mut state = lock_state();
    if state.pending.len() >= MAX_PENDING_TOKENS {
        if let Some(oldest) = state
            .pending
            .iter()
            .min_by_key(|(_, pending)| pending.sequence)
            .map(|(token, _)| token.clone())
        {
            state.pending.remove(&oldest);
        }
    }
    state.pending.insert(
        token.clone(),
        PendingToken {
            common_dir: risk.common_dir.clone(),
            fingerprint: risk.fingerprint.clone(),
            issued: now(),
            sequence,
        },
    );
    Ok(token)
}

fn trust_required_error(risk: &RepoRisk, token: String) -> IpcError {
    IpcError::unauthorized("Repository trust required before running this Git action")
        .with_detail("kind", "repositoryTrustRequired")
        .with_detail("reasons", risk.reasons.join("\n"))
        .with_detail("trustToken", token)
}

/// Gate for user-triggered mutations and remote operations. `Ok` when the
/// repository has no risk or the user already trusted its current fingerprint.
pub(super) fn require_trusted(cwd: &Path) -> Result<(), IpcError> {
    let risk = match assess_if_repository(cwd) {
        Ok(Some(risk)) => risk,
        // Not a repository: Git itself reports that.
        Ok(None) => return Ok(()),
        Err(message) => return Err(IpcError::internal(message)),
    };
    if risk.reasons.is_empty() {
        return Ok(());
    }
    let trusted = lock_state()
        .trusted
        .contains(&(risk.common_dir.clone(), risk.fingerprint.clone()));
    if trusted {
        return Ok(());
    }
    let token = issue_token(&risk)?;
    Err(trust_required_error(&risk, token))
}

const STALE_MESSAGE: &str = "Repository trust request expired; try the action again";

/// `trust_stack_git_repository` core. A token is consumed on first presentation
/// and must match this repository's common git dir and current fingerprint.
pub(crate) fn trust_repository(path: &str, trust_token: &str) -> Result<(), IpcError> {
    let folder = Path::new(path);
    if !folder.is_dir() {
        return Err(IpcError::invalid("Git repository unavailable"));
    }
    let risk = assess_if_repository(folder)
        .map_err(IpcError::internal)?
        .ok_or_else(|| IpcError::invalid(NOT_REPOSITORY))?;
    let mut state = lock_state();
    let Some(pending) = state.pending.remove(trust_token) else {
        return Err(IpcError::stale(STALE_MESSAGE));
    };
    let fresh = now().saturating_duration_since(pending.issued) <= TOKEN_TTL
        && pending.common_dir == risk.common_dir
        && pending.fingerprint == risk.fingerprint;
    if !fresh {
        return Err(IpcError::stale(STALE_MESSAGE));
    }
    state.trusted.insert((risk.common_dir, risk.fingerprint));
    Ok(())
}

/// Whether `error` is the SEC-03 trust denial (as opposed to any other failure).
pub(super) fn is_trust_denial(error: &IpcError) -> bool {
    error.code == crate::ipc::error::IpcErrorCode::Unauthorized
        && error
            .details
            .as_ref()
            .and_then(|details| details.get("kind"))
            .is_some_and(|kind| kind == "repositoryTrustRequired")
}
