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
//!
//! Two trust kinds: risk that was fully inspected is remembered per
//! (common dir, fingerprint). Risk that could not be fully inspected (too many
//! hooks or submodules, links, foreign git dirs) is never remembered: confirming
//! it records a one-shot grant that covers only the next matching action.

use super::git_status::{self, GitCommandError, GitRunMode};
use crate::ipc::error::IpcError;
use crate::sync_ext::LockExt;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const TOKEN_TTL: Duration = Duration::from_secs(120);
const MAX_PENDING_TOKENS: usize = 256;
const MAX_HOOK_BYTES: u64 = 4 * 1024 * 1024;
const MAX_HOOK_FILES: usize = 256;
const MAX_REASON_PART_CHARS: usize = 64;
/// A one-shot grant covers exactly the next action, started within this window.
const GRANT_TTL: Duration = Duration::from_secs(10);
const MAX_GRANTS: usize = 64;
/// One budget for the whole assessment (hooks dir, every module, embedded git dirs).
const MAX_ASSESS_ENTRIES: usize = 4096;
const MAX_ASSESS_BYTES: u64 = 64 * 1024 * 1024;
/// Reasons that mean part of the repository could not be inspected: never remembered.
const UNINSPECTABLE_REASONS: [&str; 3] = [
    "submodules:too-many",
    "submodules:uninspectable",
    "hooks:too-many-files",
];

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

impl RepoRisk {
    fn is_uninspectable(&self) -> bool {
        self.reasons
            .iter()
            .any(|reason| UNINSPECTABLE_REASONS.contains(&reason.as_str()))
    }
}

struct PendingToken {
    common_dir: String,
    fingerprint: String,
    issued: Instant,
    sequence: u64,
}

struct Grant {
    common_dir: String,
    fingerprint: String,
    issued: Instant,
}

#[derive(Default)]
struct TrustState {
    pending: HashMap<String, PendingToken>,
    trusted: HashSet<(String, String)>,
    /// One-shot grants for uninspectable repositories (consumed by the next matching action).
    grants: Vec<Grant>,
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
    /// Signed offset in nanoseconds from the real clock.
    static CLOCK_OFFSET: std::cell::Cell<i128> = const { std::cell::Cell::new(0) };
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
    CLOCK_OFFSET.with(|cell| cell.set(cell.get().saturating_add(by.as_nanos() as i128)));
}

/// Moves the test clock backwards (cancels real elapsed time); `now()` saturates at the real
/// clock when the instant would not be representable.
#[cfg(test)]
pub(crate) fn rewind_clock_for_tests(by: Duration) {
    CLOCK_OFFSET.with(|cell| cell.set(cell.get().saturating_sub(by.as_nanos() as i128)));
}

fn now() -> Instant {
    #[cfg(test)]
    {
        let base = Instant::now();
        let offset = CLOCK_OFFSET.with(|cell| cell.get());
        let magnitude = Duration::from_nanos(offset.unsigned_abs().min(u64::MAX as u128) as u64);
        if offset >= 0 {
            base + magnitude
        } else {
            base.checked_sub(magnitude).unwrap_or(base)
        }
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
    /// `false` for a bare `key` line (Git boolean true), `true` for `key =` and `key = value`.
    has_value: bool,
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
        let (key, value, has_value) = match record.split_once('\n') {
            Some((key, value)) => (key, value, true),
            None => (record, "", false),
        };
        entries.push(ConfigEntry {
            scope,
            key,
            value,
            has_value,
        });
    }
    Ok(entries)
}

/// Whether a recursion-style submodule setting is on (anything that is not a Git boolean false).
fn is_recursion_enabled(entry: &ConfigEntry<'_>) -> bool {
    if !entry.has_value {
        return true;
    }
    let value = entry.value.trim().to_ascii_lowercase();
    if matches!(value.as_str(), "" | "false" | "no" | "off") {
        return false;
    }
    value.parse::<i64>().map_or(true, |number| number != 0)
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

/// Shared budget for one assessment: every directory entry read and every byte read counts,
/// `.sample` files included. Once exhausted all further reading stops.
struct Budget {
    entries: usize,
    bytes: u64,
    exhausted: bool,
}

impl Budget {
    fn new() -> Self {
        Self {
            entries: MAX_ASSESS_ENTRIES,
            bytes: MAX_ASSESS_BYTES,
            exhausted: false,
        }
    }

    /// Charges one directory entry; `false` once the budget is spent.
    fn take_entry(&mut self) -> bool {
        if self.exhausted {
            return false;
        }
        if self.entries == 0 {
            self.exhausted = true;
            return false;
        }
        self.entries -= 1;
        true
    }

    /// Charges `count` entries at once (the cost of one git spawn); `false` once the budget is spent.
    fn take_entries(&mut self, count: usize) -> bool {
        (0..count).all(|_| self.take_entry())
    }

    /// Reads at most `MAX_HOOK_BYTES` (and the remaining byte budget) of a file.
    fn read(&mut self, path: &Path) -> Option<Vec<u8>> {
        self.read_checked(path).map(|(buffer, _)| buffer)
    }

    /// Like `read`, also reporting whether the buffer is a strict prefix of the file (the read
    /// hit the cap, or the file is longer than the bytes read).
    fn read_checked(&mut self, path: &Path) -> Option<(Vec<u8>, bool)> {
        if self.exhausted {
            return None;
        }
        let file = std::fs::File::open(path).ok()?;
        let limit = MAX_HOOK_BYTES.min(self.bytes);
        let length = file.metadata().ok()?.len();
        let mut buffer = Vec::new();
        file.take(limit).read_to_end(&mut buffer).ok()?;
        let incomplete = buffer.len() as u64 >= limit || length > buffer.len() as u64;
        self.bytes = self.bytes.saturating_sub(buffer.len() as u64);
        if self.bytes == 0 {
            self.exhausted = true;
        }
        Some((buffer, incomplete))
    }
}

/// How a directory entry may be treated while walking a repository.
#[derive(Clone, Copy, PartialEq, Eq)]
enum LinkClass {
    /// Plain file or directory.
    Ordinary,
    /// Cloud sync placeholder: an ordinary item that may just be unhydrated.
    Cloud,
    /// Symlink, junction, mount point, other reparse data, or an unclassifiable entry: never followed.
    Unsafe,
}

/// Classifies `path` (whose non-following `metadata` the caller already holds) by reparse tag.
/// Fails closed: an entry whose tag cannot be read is `Unsafe`.
fn link_class(path: &Path, metadata: &std::fs::Metadata) -> LinkClass {
    use super::reparse::{reparse_kind_of_path, ReparseKind};
    if metadata.file_type().is_symlink() {
        return LinkClass::Unsafe;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0 {
            return LinkClass::Ordinary;
        }
    }
    match reparse_kind_of_path(path) {
        Ok(ReparseKind::None) => LinkClass::Ordinary,
        Ok(ReparseKind::Cloud) => LinkClass::Cloud,
        Ok(ReparseKind::NameSurrogate | ReparseKind::Data) | Err(_) => LinkClass::Unsafe,
    }
}

fn is_unsafe_link(path: &Path, metadata: &std::fs::Metadata) -> bool {
    link_class(path, metadata) == LinkClass::Unsafe
}

/// Regular, non-`.sample` files of the hooks directory with their contents
/// hashed (never executed). Mode bits are not consulted: on Windows every file
/// is "executable" to Git's shell.
#[derive(Default)]
struct HookScan {
    hooks: BTreeMap<String, String>,
    /// Digest of the names beyond `MAX_HOOK_FILES`; `Some` means the directory was too big to hash fully.
    overflow: Option<String>,
    /// A hook file was longer than the read cap, so its tail is not covered by its digest.
    oversize: bool,
}

fn scan_hooks(dir: &Path, budget: &mut Budget) -> HookScan {
    let mut scan = HookScan::default();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return scan;
    };
    let mut overflow_names: Vec<String> = Vec::new();
    // `.sample` files are filtered before the cap so padding cannot push a real hook out of view.
    for entry in entries.flatten() {
        if !budget.take_entry() {
            break;
        }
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
        if let Some((buffer, incomplete)) = budget.read_checked(&path) {
            hasher.update(&buffer);
            scan.oversize |= incomplete;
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

/// Lower-cased, separator-normalized components of a path (verbatim `\\?\` prefix dropped).
fn lexical_components(path: &Path) -> Vec<String> {
    let text = path.to_string_lossy();
    let text = if cfg!(windows) {
        text.replace('\\', "/")
    } else {
        text.into_owned()
    };
    text.trim_start_matches("//?/")
        .split('/')
        .filter(|part| !part.is_empty() && *part != ".")
        .map(str::to_lowercase)
        .collect()
}

/// Lower-cased components of the canonical form of `path`, or `None` when it cannot be resolved.
fn canonical_components(path: &Path) -> Option<Vec<String>> {
    Some(lexical_components(&std::fs::canonicalize(path).ok()?))
}

fn has_prefix(target: &[String], root: &[String]) -> bool {
    !root.is_empty() && target.len() >= root.len() && target[..root.len()] == root[..]
}

/// Whether `dir` resolves (canonically, case-insensitively, component-wise) inside one of `roots`.
/// Unresolvable directories hold nothing Git could run.
fn canonical_inside(dir: &Path, roots: &[&Path]) -> bool {
    let Some(target) = canonical_components(dir) else {
        return false;
    };
    roots
        .iter()
        .filter_map(|root| canonical_components(root))
        .any(|root| has_prefix(&target, &root))
}

/// Whether an absolute hooks directory lies inside the work tree or common git dir, either as
/// written (lexically) or after resolving links.
fn hooks_dir_in_repo(dir: &Path, toplevel: &Path, common_dir: &Path) -> bool {
    let lexical = lexical_components(dir);
    [toplevel, common_dir]
        .into_iter()
        .any(|root| has_prefix(&lexical, &lexical_components(root)))
        || canonical_inside(dir, &[toplevel, common_dir])
}

/// Whether a relative path climbs above its base through `..` (lexically, links not consulted).
fn relative_escapes_toplevel(relative: &Path) -> bool {
    let mut depth = 0i32;
    for component in relative.components() {
        match component {
            Component::Normal(_) => depth += 1,
            Component::ParentDir => {
                depth -= 1;
                if depth < 0 {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

const TOO_MANY_SUBMODULES: &str = "submodules:too-many";
const UNINSPECTABLE_SUBMODULES: &str = "submodules:uninspectable";
const TOO_MANY_HOOK_FILES: &str = "hooks:too-many-files";
const MAX_MODULE_DIRS: usize = 64;
const MAX_MODULE_DEPTH: usize = 4;
const MAX_MODULE_NESTING: usize = 4;

#[derive(Default)]
struct SubmoduleScan {
    any: bool,
    too_many: bool,
    uninspectable: bool,
}

/// Entries charged to the shared budget for one git spawn made while inspecting a repository.
const SPAWN_COST: usize = 16;

/// Whether the git-dir config at `<git_dir>/config`, as Git itself parses it (`config -z --file`
/// does not follow includes, so an include shows up as a key), hands Git a hooks directory or
/// includes more config. Fails closed: any spawn failure or truncated output counts as a redirect.
///
/// Git judges exactly `content` (the bytes that were read and hashed), piped over stdin, so
/// content past the read cap can neither be missed nor inherit a cached verdict. A prefix of the
/// file (`incomplete`) is never judged: unknown means redirect, uncached.
fn config_file_redirects(git_dir: &Path, content: &[u8], incomplete: bool) -> bool {
    if incomplete {
        return true;
    }
    let key: [u8; 32] = Sha256::digest(content).into();
    if let Some(verdict) = verdict_cache_get(&key) {
        return verdict;
    }
    #[cfg(test)]
    CONFIG_REDIRECT_SPAWNS.with(|count| count.set(count.get() + 1));
    let listing = git_status::run_git_command(
        git_dir,
        &["config", "-z", "--file", "-", "--list"],
        Some(content.to_vec()),
        GitRunMode::Read,
    );
    let output = match listing {
        Ok(output) if !output.stdout_truncated => output,
        // Failures are never cached.
        _ => return true,
    };
    let verdict = output.stdout.split(|byte| *byte == 0).any(|record| {
        let Ok(record) = std::str::from_utf8(record) else {
            return true;
        };
        let key = record
            .split_once('\n')
            .map_or(record, |(key, _)| key)
            .to_ascii_lowercase();
        key == "include.path"
            || key == "core.hookspath"
            || (key.starts_with("includeif.") && key.ends_with(".path"))
    });
    verdict_cache_put(key, verdict);
    verdict
}

const VERDICT_CACHE_CAP: usize = 512;

/// Process-wide LRU of redirect verdicts keyed by the SHA-256 of the config bytes (front = newest).
static VERDICT_CACHE: Mutex<VecDeque<([u8; 32], bool)>> = Mutex::new(VecDeque::new());

fn verdict_cache_get(key: &[u8; 32]) -> Option<bool> {
    let mut cache = VERDICT_CACHE.lock_or_recover();
    let index = cache.iter().position(|(cached, _)| cached == key)?;
    let entry = cache.remove(index)?;
    cache.push_front(entry);
    Some(entry.1)
}

fn verdict_cache_put(key: [u8; 32], verdict: bool) {
    let mut cache = VERDICT_CACHE.lock_or_recover();
    if let Some(index) = cache.iter().position(|(cached, _)| *cached == key) {
        cache.remove(index);
    }
    cache.push_front((key, verdict));
    cache.truncate(VERDICT_CACHE_CAP);
}

#[cfg(test)]
thread_local! {
    static CONFIG_REDIRECT_SPAWNS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Test seam: verdict spawns made by the calling thread (cache hits do not count).
#[cfg(test)]
pub(crate) fn config_redirect_spawns_for_tests() -> usize {
    CONFIG_REDIRECT_SPAWNS.with(|count| count.get())
}

/// Raw `git ls-files -s -z` bytes to the paths of gitlink (mode 160000) records.
pub(super) fn parse_index_gitlinks(bytes: &[u8]) -> Result<Vec<String>, String> {
    let mut paths = Vec::new();
    // Records: `<mode> <object> <stage>\t<path>`.
    for record in bytes.split(|byte| *byte == 0) {
        if record.is_empty() {
            continue;
        }
        let Some(tab) = record.iter().position(|byte| *byte == b'\t') else {
            return Err("index record without a path separator".to_string());
        };
        if !record[..tab].starts_with(b"160000 ") {
            continue;
        }
        let path = std::str::from_utf8(&record[tab + 1..])
            .map_err(|_| "gitlink path is not valid UTF-8".to_string())?;
        paths.push(path.to_string());
    }
    Ok(paths)
}

/// Stdout cap for the index listing: far above the general cap so a large monorepo index is
/// still inspected; truncation at this cap stays uninspectable.
const INDEX_STDOUT_CAP_BYTES: usize = 128 * 1024 * 1024;

/// Folds `<git_dir>/config` into the digest and judges it for redirects.
fn fold_git_config(
    git_dir: &Path,
    budget: &mut Budget,
    hasher: &mut Sha256,
    scan: &mut SubmoduleScan,
) {
    let config = git_dir.join("config");
    let Ok(metadata) = std::fs::symlink_metadata(&config) else {
        return;
    };
    let class = link_class(&config, &metadata);
    if class == LinkClass::Unsafe || !metadata.is_file() {
        scan.uninspectable = true;
        return;
    }
    match budget.read_checked(&config) {
        Some((buffer, incomplete)) => {
            hasher.update(b"config\0");
            hasher.update(&buffer);
            hasher.update(b"\0");
            if !budget.take_entries(SPAWN_COST) {
                return;
            }
            if config_file_redirects(git_dir, &buffer, incomplete) {
                scan.uninspectable = true;
            }
        }
        // Unreadable (including an unhydrated Cloud placeholder): the verdict is unknown, so fail
        // closed. Name and size still feed the fingerprint for Cloud items.
        None => {
            if class == LinkClass::Cloud {
                hasher.update(b"config-cloud\0");
                hasher.update(metadata.len().to_le_bytes());
                hasher.update(b"\0");
            }
            if !budget.exhausted {
                scan.uninspectable = true;
            }
        }
    }
}

/// Folds one git dir (config bytes and hooks) into the fingerprint digest. Links are never followed.
fn fold_git_dir(
    git_dir: &Path,
    label: &str,
    budget: &mut Budget,
    hasher: &mut Sha256,
    scan: &mut SubmoduleScan,
) {
    hasher.update(b"module\0");
    hasher.update(label.as_bytes());
    hasher.update(b"\0");
    // A `commondir` file makes Git read config and hooks from another directory.
    if std::fs::symlink_metadata(git_dir.join("commondir")).is_ok() {
        scan.uninspectable = true;
    }
    fold_git_config(git_dir, budget, hasher, scan);
    if budget.exhausted {
        return;
    }
    let hooks = git_dir.join("hooks");
    if let Ok(metadata) = std::fs::symlink_metadata(&hooks) {
        if is_unsafe_link(&hooks, &metadata) {
            scan.uninspectable = true;
            return;
        }
        let HookScan {
            hooks: found,
            overflow,
            oversize,
        } = scan_hooks(&hooks, budget);
        if oversize {
            scan.uninspectable = true;
        }
        for (hook, digest) in &found {
            hasher.update(b"mhook\0");
            hasher.update(hook.as_bytes());
            hasher.update(b"\0");
            hasher.update(digest.as_bytes());
            hasher.update(b"\0");
        }
        if let Some(digest) = overflow {
            hasher.update(b"mhook-overflow\0");
            hasher.update(digest.as_bytes());
            hasher.update(b"\0");
        }
    }
}

/// Bounded walk of `<common_dir>/modules` (never executes anything, never follows links).
/// A module git dir is a directory holding `config` or `HEAD`; it is hashed, then its own
/// `modules` directory (nested submodules) is walked within the same budget.
fn scan_modules(
    modules: &Path,
    budget: &mut Budget,
    hasher: &mut Sha256,
    scan: &mut SubmoduleScan,
) {
    let Ok(root_metadata) = std::fs::symlink_metadata(modules) else {
        return;
    };
    if is_unsafe_link(modules, &root_metadata) {
        scan.any = true;
        scan.uninspectable = true;
        return;
    }
    if !root_metadata.is_dir() {
        return;
    }
    let mut visited = 0usize;
    // (directory, name relative to its modules root, depth below that root, module nesting level)
    let mut stack: Vec<(PathBuf, String, usize, usize)> =
        vec![(modules.to_path_buf(), String::new(), 0, 0)];
    while let Some((dir, relative, depth, nesting)) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut children: Vec<(String, PathBuf)> = Vec::new();
        for entry in entries.flatten() {
            if !budget.take_entry() {
                scan.any = true;
                scan.too_many = true;
                return;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            let Ok(metadata) = entry.metadata() else {
                scan.any = true;
                scan.uninspectable = true;
                continue;
            };
            if is_unsafe_link(&entry.path(), &metadata) {
                scan.any = true;
                scan.uninspectable = true;
                continue;
            }
            if metadata.is_dir() {
                children.push((name, entry.path()));
            }
        }
        children.sort();
        for (name, path) in children {
            scan.any = true;
            visited += 1;
            if visited > MAX_MODULE_DIRS {
                scan.too_many = true;
                return;
            }
            let child_relative = if relative.is_empty() {
                name
            } else {
                format!("{relative}/{name}")
            };
            let is_module = std::fs::symlink_metadata(path.join("config")).is_ok()
                || std::fs::symlink_metadata(path.join("HEAD")).is_ok();
            if is_module {
                fold_git_dir(&path, &child_relative, budget, hasher, scan);
                if budget.exhausted {
                    scan.too_many = true;
                    return;
                }
                let nested = path.join("modules");
                if let Ok(metadata) = std::fs::symlink_metadata(&nested) {
                    if is_unsafe_link(&nested, &metadata) {
                        scan.uninspectable = true;
                    } else if metadata.is_dir() {
                        if nesting + 1 < MAX_MODULE_NESTING {
                            stack.push((
                                nested,
                                format!("{child_relative}/modules"),
                                0,
                                nesting + 1,
                            ));
                        } else {
                            scan.too_many = true;
                        }
                    }
                }
            } else if depth + 1 < MAX_MODULE_DEPTH {
                stack.push((path, child_relative, depth + 1, nesting));
            } else {
                // Deeper than the walk goes: cannot be inspected.
                scan.too_many = true;
            }
        }
    }
}

fn parse_gitfile(bytes: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(bytes);
    let first = text.lines().next()?;
    let target = first.strip_prefix("gitdir:")?.trim();
    (!target.is_empty()).then(|| target.to_string())
}

/// Reads the top-level `.gitmodules` (one hardened `git config -z --file` spawn) and adds the
/// submodule paths it names.
fn collect_gitmodules_paths(
    toplevel: &Path,
    budget: &mut Budget,
    hasher: &mut Sha256,
    scan: &mut SubmoduleScan,
    submodule_paths: &mut BTreeSet<String>,
) {
    let file = toplevel.join(".gitmodules");
    let Ok(metadata) = std::fs::symlink_metadata(&file) else {
        return;
    };
    scan.any = true;
    hasher.update(b"gitmodules\0");
    if is_unsafe_link(&file, &metadata) || !metadata.is_file() {
        scan.uninspectable = true;
        return;
    }
    if let Some(buffer) = budget.read(&file) {
        hasher.update(&buffer);
        hasher.update(b"\0");
    }
    if !budget.take_entries(SPAWN_COST) {
        return;
    }
    // Relative to the work tree (`-C <toplevel>`): git rejects the verbatim `\\?\` form of the path.
    let listing = git_status::run_git_command(
        toplevel,
        &["config", "-z", "--file", ".gitmodules", "--list"],
        None,
        GitRunMode::Read,
    );
    let output = match listing {
        Ok(output) if !output.stdout_truncated => output,
        _ => {
            scan.uninspectable = true;
            return;
        }
    };
    for record in output.stdout.split(|byte| *byte == 0) {
        let Ok(record) = std::str::from_utf8(record) else {
            scan.uninspectable = true;
            continue;
        };
        if let Some((key, value)) = record.split_once('\n') {
            let key = key.to_ascii_lowercase();
            if key.starts_with("submodule.") && key.ends_with(".path") {
                submodule_paths.insert(value.to_string());
            }
        }
    }
}

/// Adds every gitlink (mode 160000) path of the index, so submodules are found even when the
/// work tree has no `.gitmodules`. One Read-mode `git ls-files -s -z` spawn.
fn collect_index_gitlinks(
    toplevel: &Path,
    budget: &mut Budget,
    scan: &mut SubmoduleScan,
    submodule_paths: &mut BTreeSet<String>,
) {
    if !budget.take_entries(SPAWN_COST) {
        return;
    }
    let listing = git_status::run_git_command_capped(
        toplevel,
        &["ls-files", "-s", "-z"],
        None,
        GitRunMode::Read,
        INDEX_STDOUT_CAP_BYTES,
    );
    let output = match listing {
        Ok(output) if !output.stdout_truncated => output,
        _ => {
            scan.uninspectable = true;
            return;
        }
    };
    match parse_index_gitlinks(&output.stdout) {
        Ok(paths) => {
            if !paths.is_empty() {
                scan.any = true;
            }
            submodule_paths.extend(paths);
        }
        Err(_) => scan.uninspectable = true,
    }
}

/// Inspects the git dir of every checked-out submodule path named by `.gitmodules` or the index.
fn scan_gitmodules(
    toplevel: &Path,
    common_dir: &Path,
    budget: &mut Budget,
    hasher: &mut Sha256,
    scan: &mut SubmoduleScan,
) {
    let mut submodule_paths: BTreeSet<String> = BTreeSet::new();
    collect_gitmodules_paths(toplevel, budget, hasher, scan, &mut submodule_paths);
    if budget.exhausted {
        return;
    }
    collect_index_gitlinks(toplevel, budget, scan, &mut submodule_paths);
    if budget.exhausted {
        return;
    }
    let modules_root = canonical_components(&common_dir.join("modules"));
    for path in submodule_paths {
        if !budget.take_entry() {
            return;
        }
        let relative = Path::new(&path);
        if path.is_empty()
            || relative
                .components()
                .any(|component| !matches!(component, Component::Normal(_)))
        {
            scan.uninspectable = true;
            continue;
        }
        let dir = toplevel.join(relative);
        let Ok(metadata) = std::fs::symlink_metadata(&dir) else {
            // Not checked out: nothing on disk to run.
            continue;
        };
        if is_unsafe_link(&dir, &metadata)
            || !metadata.is_dir()
            || !canonical_inside(&dir, &[toplevel])
        {
            scan.uninspectable = true;
            continue;
        }
        let dot_git = dir.join(".git");
        let Ok(dot_git_metadata) = std::fs::symlink_metadata(&dot_git) else {
            continue;
        };
        if is_unsafe_link(&dot_git, &dot_git_metadata) {
            scan.uninspectable = true;
        } else if dot_git_metadata.is_dir() {
            fold_git_dir(&dot_git, &format!("embedded:{path}"), budget, hasher, scan);
            if !budget.exhausted {
                // A legacy embedded git dir carries its own nested modules.
                scan_modules(&dot_git.join("modules"), budget, hasher, scan);
            }
        } else if dot_git_metadata.is_file() {
            let covered = budget
                .read(&dot_git)
                .and_then(|bytes| parse_gitfile(&bytes))
                .map(|target| {
                    let target = Path::new(&target);
                    if target.is_absolute() {
                        target.to_path_buf()
                    } else {
                        dir.join(target)
                    }
                })
                .and_then(|target| canonical_components(&target))
                .is_some_and(|target| {
                    modules_root
                        .as_ref()
                        .is_some_and(|root| has_prefix(&target, root) && target.len() > root.len())
                });
            if !covered {
                scan.uninspectable = true;
            }
        } else {
            scan.uninspectable = true;
        }
        if budget.exhausted {
            return;
        }
    }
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
    let mut config_submodules = false;
    // Git's last-wins `core.hooksPath` across every scope (list order is system, global, local, ...).
    let mut effective_hooks_path: Option<(&str, &str)> = None;
    for entry in &entries {
        if entry.key.eq_ignore_ascii_case("core.hookspath") {
            effective_hooks_path = Some((entry.scope, entry.value));
        }
        if !matches!(entry.scope, "local" | "worktree") {
            continue;
        }
        let key_lower = entry.key.to_ascii_lowercase();
        if matches!(
            key_lower.as_str(),
            "submodule.recurse" | "push.recursesubmodules" | "fetch.recursesubmodules"
        ) {
            config_submodules |= is_recursion_enabled(entry);
        } else if key_lower.starts_with("submodule.") {
            config_submodules = true;
        }
        if let Some(reason_key) = risky_config_key(entry.key, entry.value) {
            reasons.insert(format!("config:{reason_key}"));
            risky_values.insert((entry.key.to_string(), entry.value.to_string()));
        }
    }

    let hooks_dir = match effective_hooks_path {
        None => Some(identity.common_dir.join("hooks")),
        Some((scope, value)) => {
            let dir = hooks_directory(&identity.toplevel, &identity.common_dir, Some(value));
            // Local/worktree values and relative values (resolved against the work tree) are
            // always scanned; an absolute global path only when it lies inside the repository.
            let hooks_value = Path::new(value.trim());
            let plain_relative = hooks_value.components().all(|component| {
                matches!(
                    component,
                    Component::Normal(_) | Component::CurDir | Component::ParentDir
                )
            });
            if matches!(scope, "local" | "worktree")
                || (plain_relative && !relative_escapes_toplevel(hooks_value))
                || (!plain_relative
                    && hooks_dir_in_repo(&dir, &identity.toplevel, &identity.common_dir))
            {
                Some(dir)
            } else {
                // The user's own hooks outside the repository.
                None
            }
        }
    };
    let mut budget = Budget::new();
    let HookScan {
        hooks,
        overflow,
        oversize: hooks_oversize,
    } = hooks_dir
        .as_deref()
        .map(|dir| scan_hooks(dir, &mut budget))
        .unwrap_or_default();
    let hooks_exhausted = budget.exhausted;

    let mut submodules = SubmoduleScan {
        any: config_submodules,
        ..SubmoduleScan::default()
    };
    let mut submodule_hasher = Sha256::new();
    if !hooks_exhausted {
        scan_gitmodules(
            &identity.toplevel,
            &identity.common_dir,
            &mut budget,
            &mut submodule_hasher,
            &mut submodules,
        );
        if !budget.exhausted {
            scan_modules(
                &identity.common_dir.join("modules"),
                &mut budget,
                &mut submodule_hasher,
                &mut submodules,
            );
        }
        if budget.exhausted {
            submodules.too_many = true;
        }
    }
    if submodules.any || submodules.too_many || submodules.uninspectable {
        reasons.insert("submodules".to_string());
    }
    if submodules.too_many {
        reasons.insert(TOO_MANY_SUBMODULES.to_string());
    }
    if submodules.uninspectable {
        reasons.insert(UNINSPECTABLE_SUBMODULES.to_string());
    }
    for name in hooks.keys() {
        reasons.insert(format!("hooks:{}", sanitize_reason_part(name)));
    }
    if overflow.is_some() || hooks_exhausted || hooks_oversize {
        reasons.insert(TOO_MANY_HOOK_FILES.to_string());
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
    hasher.update(b"modules\0");
    hasher.update(format!("{:x}", submodule_hasher.finalize()).as_bytes());
    hasher.update(b"\0");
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
/// repository has no risk, the user already trusted its current (fully
/// inspected) fingerprint, or an unexpired one-shot grant for it is consumed.
pub(super) fn require_trusted(cwd: &Path) -> Result<GateDecision, IpcError> {
    // A grant must be unexpired when the action starts; the assessment below can be slow.
    let started = now();
    let risk = match assess_if_repository(cwd) {
        Ok(Some(risk)) => risk,
        // Not a repository: Git itself reports that.
        Ok(None) => return Ok(GateDecision { common_dir: None }),
        Err(message) => return Err(IpcError::internal(message)),
    };
    if risk.reasons.is_empty() {
        return Ok(GateDecision::for_risk(&risk));
    }
    let allowed = {
        let mut state = lock_state();
        if risk.is_uninspectable() {
            // The matching grant is spent whether or not it is still fresh; other
            // repositories' grants are never touched.
            match state.grants.iter().position(|grant| {
                grant.common_dir == risk.common_dir && grant.fingerprint == risk.fingerprint
            }) {
                Some(index) => {
                    let grant = state.grants.remove(index);
                    started.saturating_duration_since(grant.issued) <= GRANT_TTL
                }
                None => false,
            }
        } else {
            state
                .trusted
                .contains(&(risk.common_dir.clone(), risk.fingerprint.clone()))
        }
    };
    if allowed {
        return Ok(GateDecision::for_risk(&risk));
    }
    let token = issue_token(&risk)?;
    Err(trust_required_error(&risk, token))
}

/// Proof that `require_trusted` passed (consuming any one-shot grant) for one
/// user action. Not `Clone`/`Copy` and not constructible outside this module,
/// so the only way to hold one is a successful gate in the same call stack.
/// Follow-on spawns of that same action borrow it instead of re-gating, and
/// only for the repository (canonical common git dir) it was issued for.
#[must_use = "a gate decision authorizes follow-on spawns of this action"]
#[derive(Debug)]
pub(super) struct GateDecision {
    /// `None` when the gated folder was not inside a repository.
    common_dir: Option<String>,
}

impl GateDecision {
    fn for_risk(risk: &RepoRisk) -> Self {
        Self {
            common_dir: Some(risk.common_dir.clone()),
        }
    }

    /// Whether this decision was issued for the repository `cwd` currently resolves to.
    /// Resolution failures never match.
    pub(super) fn covers(&self, cwd: &Path) -> bool {
        match git_status::fresh_repo_identity(cwd) {
            Ok(Some(identity)) => {
                self.common_dir.as_deref() == Some(&*identity.common_dir.to_string_lossy())
            }
            Ok(None) => self.common_dir.is_none(),
            Err(_) => false,
        }
    }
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
    let current = now();
    let fresh = current.saturating_duration_since(pending.issued) <= TOKEN_TTL
        && pending.common_dir == risk.common_dir
        && pending.fingerprint == risk.fingerprint;
    if !fresh {
        return Err(IpcError::stale(STALE_MESSAGE));
    }
    if risk.is_uninspectable() {
        // Never remembered: the grant covers only the next matching action.
        // A newer grant for the same pair replaces the old one; the oldest are dropped at the cap.
        state.grants.retain(|grant| {
            !(grant.common_dir == risk.common_dir && grant.fingerprint == risk.fingerprint)
        });
        while state.grants.len() >= MAX_GRANTS {
            state.grants.remove(0);
        }
        state.grants.push(Grant {
            common_dir: risk.common_dir,
            fingerprint: risk.fingerprint,
            issued: current,
        });
    } else {
        state.trusted.insert((risk.common_dir, risk.fingerprint));
    }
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
