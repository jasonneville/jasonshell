//! Helpers for the one-pass Git status refresh (RS-13).
//!
//! The full status refresh used to spawn 7-8 `git.exe` processes one after the
//! other (`rev-parse`, `branch --show-current`, `status`, two `diff --numstat`,
//! `rev-list`, two `config --get`). It now needs three, run concurrently:
//!
//! * `status --porcelain=v2 --branch -z`: branch, upstream, ahead/behind and
//!   the file entries in one scan ([`parse_porcelain_v2`]);
//! * the two `diff --numstat` reads;
//!
//! while repository identity (`rev-parse`) and the remote URL (`config --get`)
//! come from small per-repository caches that are validated against file stamps
//! (`.git` entry, `HEAD`, `config`) and a short time-to-live:
//!
//! * a stale identity self-heals within [`IDENTITY_TTL`] even when a stamp is
//!   not enough (a `.git` created in a parent directory);
//! * a config that uses `include`/`includeIf` can change without its own stamp
//!   moving, so it is re-read after [`INCLUDE_CONFIG_TTL`].
//!
//! Nothing here runs Git: the caller supplies already-fetched output, so the
//! hardened runner (trusted binary, `GIT_OPTIONAL_LOCKS=0`, timeouts, kill tree,
//! truncation errors) stays the single place that spawns.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

/// A repository identity is re-resolved at least this often.
const IDENTITY_TTL: Duration = Duration::from_secs(10);
/// Remote URLs are re-read at least this often.
const REMOTE_TTL: Duration = Duration::from_secs(30);
/// Same, when the config pulls in other files whose changes are not stamped.
const INCLUDE_CONFIG_TTL: Duration = Duration::from_secs(2);
/// Bound on cached repositories; the whole cache is dropped when it is exceeded.
const MAX_CACHED_REPOSITORIES: usize = 64;

/// What `git status --porcelain=v2 --branch -z` says, reduced to the shape the
/// existing v1-based model builder consumes.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct ParsedStatusV2 {
    /// Current branch; empty when detached (what `branch --show-current` printed).
    pub branch: String,
    /// `(ahead, behind)`; `(None, None)` without an upstream or when it is gone.
    pub ahead_behind: (Option<usize>, Option<usize>),
    /// The file entries re-encoded as `--porcelain=v1 -z`, byte for byte what the
    /// old `status` call produced (`XY path\0`, renames/copies `XY new\0old\0`).
    pub porcelain_v1: Vec<u8>,
}

/// The bytes after the `count`-th space of `record`.
fn rest_after_spaces(record: &[u8], count: usize) -> Option<&[u8]> {
    let mut seen = 0;
    for (index, byte) in record.iter().enumerate() {
        if *byte == b' ' {
            seen += 1;
            if seen == count {
                return record.get(index + 1..);
            }
        }
    }
    None
}

fn push_v1_entry(out: &mut Vec<u8>, xy: &[u8], path: &[u8]) {
    for byte in xy {
        // v2 marks "unmodified" with '.', v1 with ' '.
        out.push(if *byte == b'.' { b' ' } else { *byte });
    }
    out.push(b' ');
    out.extend_from_slice(path);
    out.push(0);
}

/// Parse `git status --porcelain=v2 --branch -z --untracked-files=all` output.
pub(super) fn parse_porcelain_v2(output: &[u8]) -> ParsedStatusV2 {
    let mut parsed = ParsedStatusV2 {
        branch: String::new(),
        ahead_behind: (None, None),
        porcelain_v1: Vec::new(),
    };
    let fields = output.split(|byte| *byte == 0).collect::<Vec<_>>();
    let mut index = 0;
    while index < fields.len() {
        let record = fields[index];
        index += 1;
        if record.is_empty() {
            continue;
        }
        if let Some(header) = record.strip_prefix(b"# ") {
            let header = String::from_utf8_lossy(header);
            if let Some(head) = header.strip_prefix("branch.head ") {
                parsed.branch = if head == "(detached)" {
                    String::new()
                } else {
                    head.to_string()
                };
            } else if let Some(counts) = header.strip_prefix("branch.ab ") {
                let mut parts = counts.split_whitespace();
                let ahead = parts
                    .next()
                    .and_then(|value| value.strip_prefix('+'))
                    .and_then(|value| value.parse::<usize>().ok());
                let behind = parts
                    .next()
                    .and_then(|value| value.strip_prefix('-'))
                    .and_then(|value| value.parse::<usize>().ok());
                if let (Some(ahead), Some(behind)) = (ahead, behind) {
                    parsed.ahead_behind = (Some(ahead), Some(behind));
                }
            }
            continue;
        }
        match record.first() {
            // `1 XY sub mH mI mW hH hI path`
            Some(b'1') if record.len() > 4 => {
                if let Some(path) = rest_after_spaces(record, 8) {
                    push_v1_entry(&mut parsed.porcelain_v1, &record[2..4], path);
                }
            }
            // `2 XY sub mH mI mW hH hI Xscore path` NUL `origPath`
            Some(b'2') if record.len() > 4 => {
                let original = fields.get(index).copied();
                index += 1;
                if let (Some(path), Some(original)) = (rest_after_spaces(record, 9), original) {
                    push_v1_entry(&mut parsed.porcelain_v1, &record[2..4], path);
                    parsed.porcelain_v1.extend_from_slice(original);
                    parsed.porcelain_v1.push(0);
                }
            }
            // `u XY sub m1 m2 m3 mW h1 h2 h3 path`
            Some(b'u') if record.len() > 4 => {
                if let Some(path) = rest_after_spaces(record, 10) {
                    push_v1_entry(&mut parsed.porcelain_v1, &record[2..4], path);
                }
            }
            // `? path`
            Some(b'?') if record.len() > 2 => {
                parsed.porcelain_v1.extend_from_slice(b"?? ");
                parsed.porcelain_v1.extend_from_slice(&record[2..]);
                parsed.porcelain_v1.push(0);
            }
            // `! path` (ignored) is never requested; anything else is unknown.
            _ => {}
        }
    }
    parsed
}

/// Where a repository lives, as `rev-parse` reports it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct RepoIdentity {
    pub toplevel: PathBuf,
    pub git_dir: PathBuf,
    pub common_dir: PathBuf,
}

/// `(modified, length, is_dir)` of a path, `None` when it is absent.
type FileStamp = Option<(SystemTime, u64, bool)>;

fn stamp(path: &Path) -> FileStamp {
    let metadata = fs::symlink_metadata(path).ok()?;
    Some((
        metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH),
        metadata.len(),
        metadata.is_dir(),
    ))
}

struct IdentityEntry {
    identity: RepoIdentity,
    stamps: Vec<FileStamp>,
    checked_at: Instant,
}

fn identity_stamps(folder: &Path, identity: &RepoIdentity) -> Vec<FileStamp> {
    vec![
        // A nested repository or a replaced `.git` changes what Git discovers.
        stamp(&folder.join(".git")),
        // A worktree's `.git` is a file; repairing or moving it rewrites it.
        stamp(&identity.toplevel.join(".git")),
        stamp(&identity.git_dir.join("HEAD")),
        stamp(&identity.common_dir.join("HEAD")),
    ]
}

fn identities() -> &'static Mutex<HashMap<PathBuf, IdentityEntry>> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, IdentityEntry>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The cached identity for `folder` when its stamps still match and it is young.
pub(super) fn cached_identity(folder: &Path) -> Option<RepoIdentity> {
    let cache = identities().lock().ok()?;
    let entry = cache.get(folder)?;
    if entry.checked_at.elapsed() > IDENTITY_TTL
        || identity_stamps(folder, &entry.identity) != entry.stamps
        || !entry.identity.toplevel.is_dir()
    {
        return None;
    }
    Some(entry.identity.clone())
}

pub(super) fn store_identity(folder: &Path, identity: RepoIdentity) {
    let Ok(mut cache) = identities().lock() else {
        return;
    };
    if cache.len() >= MAX_CACHED_REPOSITORIES {
        cache.clear();
    }
    let stamps = identity_stamps(folder, &identity);
    cache.insert(
        folder.to_path_buf(),
        IdentityEntry {
            identity,
            stamps,
            checked_at: Instant::now(),
        },
    );
}

/// Split `rev-parse --path-format=absolute --git-common-dir --show-toplevel
/// --absolute-git-dir` output into its three lines.
pub(super) fn parse_identity_lines(output: &str) -> Option<[&str; 3]> {
    let mut lines = output.lines();
    let common = lines.next().filter(|value| !value.is_empty())?;
    let toplevel = lines.next().filter(|value| !value.is_empty())?;
    let git_dir = lines.next().filter(|value| !value.is_empty())?;
    Some([common, toplevel, git_dir])
}

struct RemoteEntry {
    /// Raw `remote.origin.url` and `remote.upstream.url`, in that order.
    urls: [Option<String>; 2],
    stamps: Vec<FileStamp>,
    checked_at: Instant,
    ttl: Duration,
}

fn remotes() -> &'static Mutex<HashMap<PathBuf, RemoteEntry>> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, RemoteEntry>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Config files that can contribute `remote.*.url`.
fn config_files(identity: &RepoIdentity) -> Vec<PathBuf> {
    let mut files = vec![
        identity.common_dir.join("config"),
        identity.git_dir.join("config.worktree"),
    ];
    if let Some(home) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")) {
        files.push(PathBuf::from(home).join(".gitconfig"));
    }
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME") {
        files.push(PathBuf::from(xdg).join("git").join("config"));
    }
    files
}

fn config_uses_includes(files: &[PathBuf]) -> bool {
    files.iter().any(|file| {
        // Config files are small; an unreadable one is treated as "may include".
        match fs::read(file) {
            Ok(bytes) => String::from_utf8_lossy(&bytes)
                .to_ascii_lowercase()
                .contains("include"),
            Err(error) => error.kind() != std::io::ErrorKind::NotFound,
        }
    })
}

/// The cached `[origin, upstream]` URLs while the config stamps hold.
pub(super) fn cached_remote_urls(identity: &RepoIdentity) -> Option<[Option<String>; 2]> {
    let cache = remotes().lock().ok()?;
    let entry = cache.get(&identity.common_dir)?;
    let files = config_files(identity);
    if entry.checked_at.elapsed() > entry.ttl
        || files.iter().map(|file| stamp(file)).collect::<Vec<_>>() != entry.stamps
    {
        return None;
    }
    Some(entry.urls.clone())
}

/// Remember conclusive `[origin, upstream]` lookups (absent keys included).
pub(super) fn store_remote_urls(identity: &RepoIdentity, urls: [Option<String>; 2]) {
    let Ok(mut cache) = remotes().lock() else {
        return;
    };
    if cache.len() >= MAX_CACHED_REPOSITORIES {
        cache.clear();
    }
    let files = config_files(identity);
    let ttl = if config_uses_includes(&files) {
        INCLUDE_CONFIG_TTL
    } else {
        REMOTE_TTL
    };
    let stamps = files.iter().map(|file| stamp(file)).collect();
    cache.insert(
        identity.common_dir.clone(),
        RemoteEntry {
            urls,
            stamps,
            checked_at: Instant::now(),
            ttl,
        },
    );
}

struct FilterEntry {
    /// Filter driver names defined in repository-local or worktree config scope.
    names: Vec<String>,
    stamps: Vec<FileStamp>,
    checked_at: Instant,
    ttl: Duration,
}

fn local_filters() -> &'static Mutex<HashMap<PathBuf, FilterEntry>> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, FilterEntry>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Serializes cold discovery per repository so concurrent automatic runs on the
/// same repository share one probe while a slow repository cannot stall others.
/// The map holds weak handles and drops dead ones on every access, so it stays
/// bounded by the number of in-flight discoveries.
pub(super) fn filter_discovery_lock(identity: &RepoIdentity) -> std::sync::Arc<Mutex<()>> {
    use std::sync::{Arc, Weak};
    static LOCKS: OnceLock<Mutex<HashMap<PathBuf, Weak<Mutex<()>>>>> = OnceLock::new();
    let mut locks = LOCKS
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    locks.retain(|_, lock| lock.strong_count() > 0);
    if let Some(lock) = locks.get(&identity.common_dir).and_then(Weak::upgrade) {
        return lock;
    }
    let lock = Arc::new(Mutex::new(()));
    locks.insert(identity.common_dir.clone(), Arc::downgrade(&lock));
    lock
}

/// The cached repo-local filter driver names while the config stamps hold
/// (same keys and TTL rules as the remote-URL cache).
pub(super) fn cached_local_filters(identity: &RepoIdentity) -> Option<Vec<String>> {
    let cache = local_filters().lock().ok()?;
    let entry = cache.get(&identity.common_dir)?;
    let files = config_files(identity);
    if entry.checked_at.elapsed() > entry.ttl
        || files.iter().map(|file| stamp(file)).collect::<Vec<_>>() != entry.stamps
    {
        return None;
    }
    Some(entry.names.clone())
}

/// Remember a conclusive discovery (an empty list included).
pub(super) fn store_local_filters(identity: &RepoIdentity, names: Vec<String>) {
    let Ok(mut cache) = local_filters().lock() else {
        return;
    };
    if cache.len() >= MAX_CACHED_REPOSITORIES {
        cache.clear();
    }
    let files = config_files(identity);
    let ttl = if config_uses_includes(&files) {
        INCLUDE_CONFIG_TTL
    } else {
        REMOTE_TTL
    };
    let stamps = files.iter().map(|file| stamp(file)).collect();
    cache.insert(
        identity.common_dir.clone(),
        FilterEntry {
            names,
            stamps,
            checked_at: Instant::now(),
            ttl,
        },
    );
}

/// Config regex shared by the one-spawn discovery of filter drivers and remote URLs.
pub(super) const CONFIG_DISCOVERY_PATTERN: &str =
    r"^(filter\..+\.(clean|smudge|process|required)|remote\.(origin|upstream)\.url)$";

/// What the combined config read yields.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct DiscoveredConfig {
    /// Repository-local/worktree filter drivers to neutralize.
    pub filter_names: Vec<String>,
    /// Raw `remote.origin.url` / `remote.upstream.url` (last value wins, any scope).
    pub remote_urls: [Option<String>; 2],
}

/// The values git-lfs writes with `git lfs install`; a local driver named `lfs`
/// that carries exactly these is trusted rather than neutralized.
pub(super) fn is_standard_lfs_value(variable: &str, value: &str) -> bool {
    matches!(
        (variable, value),
        ("clean", "git-lfs clean -- %f")
            | ("smudge", "git-lfs smudge -- %f")
            | ("process", "git-lfs filter-process")
            | ("required", "true")
    )
}

/// Parse `git config -z --show-scope --get-regexp <CONFIG_DISCOVERY_PATTERN>`
/// output (`scope NUL key [NL value] NUL` records). Any malformed record or
/// unsafe driver name is an error so the caller fails closed.
pub(super) fn parse_discovered_config(output: &[u8]) -> Result<DiscoveredConfig, String> {
    const MALFORMED: &str = "Git configuration discovery output was malformed";
    let mut fields: Vec<&[u8]> = output.split(|byte| *byte == 0).collect();
    if fields.last().is_some_and(|last| last.is_empty()) {
        fields.pop();
    }
    if fields.len() % 2 != 0 {
        return Err(MALFORMED.to_string());
    }
    // (driver name, every local value is a standard lfs value)
    let mut drivers: Vec<(String, bool)> = Vec::new();
    let mut remote_urls: [Option<String>; 2] = [None, None];
    for pair in fields.chunks(2) {
        let scope = std::str::from_utf8(pair[0]).map_err(|_| MALFORMED.to_string())?;
        let record = std::str::from_utf8(pair[1]).map_err(|_| MALFORMED.to_string())?;
        let (key, value) = record.split_once('\n').unwrap_or((record, ""));
        if let Some(rest) = key.strip_prefix("remote.") {
            let slot = match rest {
                "origin.url" => 0,
                "upstream.url" => 1,
                _ => return Err(MALFORMED.to_string()),
            };
            remote_urls[slot] = Some(value.trim().to_string());
            continue;
        }
        // `filter.<name>.<variable>`: the name may itself contain dots.
        let Some((name, variable)) = key
            .strip_prefix("filter.")
            .and_then(|rest| rest.rsplit_once('.'))
            .filter(|(name, variable)| {
                !name.is_empty() && matches!(*variable, "clean" | "smudge" | "process" | "required")
            })
        else {
            return Err(MALFORMED.to_string());
        };
        if !matches!(scope, "local" | "worktree") {
            continue;
        }
        if name
            .chars()
            .any(|ch| ch.is_whitespace() || ch.is_control() || matches!(ch, '=' | '"' | '\\'))
        {
            return Err("Git filter driver name is not safe to neutralize".to_string());
        }
        let standard = name == "lfs" && is_standard_lfs_value(variable, value);
        match drivers.iter_mut().find(|(existing, _)| existing == name) {
            Some((_, all_standard)) => *all_standard &= standard,
            None => drivers.push((name.to_string(), standard)),
        }
    }
    Ok(DiscoveredConfig {
        filter_names: drivers
            .into_iter()
            .filter(|(_, trusted)| !trusted)
            .map(|(name, _)| name)
            .collect(),
        remote_urls,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovery_keeps_local_and_worktree_filters_and_reads_remote_urls() {
        let output = b"system\0filter.lfs.clean\ngit-lfs clean -- %f\0local\0filter.evil.clean\ncat; x\0local\0filter.evil.smudge\ny\0worktree\0filter.a.b.process\nz\0global\0filter.g.clean\nq\0global\0remote.origin.url\nhttps://g/r.git\0local\0remote.origin.url\nhttps://x/y.git\n\0local\0remote.upstream.url\nhttps://u/v.git\0";
        let found = parse_discovered_config(output).unwrap();
        assert_eq!(
            found.filter_names,
            vec!["evil".to_string(), "a.b".to_string()]
        );
        assert_eq!(
            found.remote_urls,
            [
                Some("https://x/y.git".to_string()),
                Some("https://u/v.git".to_string())
            ]
        );
        let empty = parse_discovered_config(b"").unwrap();
        assert!(empty.filter_names.is_empty());
        assert_eq!(empty.remote_urls, [None, None]);
    }

    #[test]
    fn local_lfs_driver_is_trusted_only_with_every_standard_value() {
        let standard = b"local\0filter.lfs.clean\ngit-lfs clean -- %f\0local\0filter.lfs.smudge\ngit-lfs smudge -- %f\0local\0filter.lfs.process\ngit-lfs filter-process\0local\0filter.lfs.required\ntrue\0";
        assert!(parse_discovered_config(standard)
            .unwrap()
            .filter_names
            .is_empty());
        for bad in [
            &b"local\0filter.lfs.clean\nevil.exe %f\0"[..],
            b"local\0filter.lfs.clean\ngit-lfs clean -- %f\0local\0filter.lfs.smudge\nsh -c x\0",
            b"local\0filter.lfs.process\ngit-lfs filter-process --x\0",
            b"local\0filter.lfs.required\nfalse\0",
            b"local\0filter.lfs.clean\0",
            b"local\0filter.LFS.clean\ngit-lfs clean -- %f\0",
        ] {
            assert_eq!(
                parse_discovered_config(bad).unwrap().filter_names.len(),
                1,
                "{bad:?}"
            );
        }
    }

    #[test]
    fn discovery_fails_closed_on_unsafe_or_malformed_records() {
        for bad in [
            &b"local\0filter.a b.clean\nx\0"[..],
            b"local\0filter.a=b.clean\nx\0",
            b"local\0filter.a\tb.clean\nx\0",
            b"local\0filter.a\nb.clean\nx\0",
            b"local\0filter.evil.clean\nx\0local\0",
            b"local\0remote.other.url\nx\0",
        ] {
            assert!(parse_discovered_config(bad).is_err(), "{bad:?}");
        }
        // Unsafe names in non-local scopes are not ours to neutralize.
        assert!(parse_discovered_config(b"global\0filter.a b.clean\nx\0")
            .unwrap()
            .filter_names
            .is_empty());
    }

    fn nul(parts: &[&str]) -> Vec<u8> {
        let mut out = Vec::new();
        for part in parts {
            out.extend_from_slice(part.as_bytes());
            out.push(0);
        }
        out
    }

    #[test]
    fn branch_headers_map_to_branch_and_ahead_behind() {
        let parsed = parse_porcelain_v2(&nul(&[
            "# branch.oid abc",
            "# branch.head feature/x",
            "# branch.upstream origin/feature/x",
            "# branch.ab +3 -2",
        ]));
        assert_eq!(parsed.branch, "feature/x");
        assert_eq!(parsed.ahead_behind, (Some(3), Some(2)));
        assert!(parsed.porcelain_v1.is_empty());
    }

    #[test]
    fn detached_head_has_an_empty_branch_and_no_counts() {
        let parsed = parse_porcelain_v2(&nul(&["# branch.oid abc", "# branch.head (detached)"]));
        assert_eq!(parsed.branch, "");
        assert_eq!(parsed.ahead_behind, (None, None));
    }

    #[test]
    fn unborn_branch_keeps_its_name() {
        let parsed = parse_porcelain_v2(&nul(&["# branch.oid (initial)", "# branch.head main"]));
        assert_eq!(parsed.branch, "main");
        assert_eq!(parsed.ahead_behind, (None, None));
    }

    #[test]
    fn entries_are_reencoded_as_v1_with_blank_for_unmodified() {
        let parsed = parse_porcelain_v2(&nul(&[
            "1 .M N... 100644 100644 100644 aaa bbb dir/with space.txt",
            "1 A. N... 000000 100644 100644 000 bbb new.txt",
            "? untracked.txt",
            "! ignored.txt",
        ]));
        assert_eq!(
            parsed.porcelain_v1,
            nul(&[" M dir/with space.txt", "A  new.txt", "?? untracked.txt"])
        );
    }

    #[test]
    fn rename_and_copy_keep_new_then_original_path() {
        let parsed = parse_porcelain_v2(&nul(&[
            "2 R. N... 100644 100644 100644 aaa bbb R100 new name.txt",
            "old name.txt",
            "2 C. N... 100644 100644 100644 aaa bbb C75 copy.txt",
            "source.txt",
            "? after.txt",
        ]));
        assert_eq!(
            parsed.porcelain_v1,
            nul(&[
                "R  new name.txt",
                "old name.txt",
                "C  copy.txt",
                "source.txt",
                "?? after.txt"
            ])
        );
    }

    #[test]
    fn unmerged_entries_keep_their_conflict_codes() {
        let parsed = parse_porcelain_v2(&nul(&[
            "u UU N... 100644 100644 100644 100644 a b c conflicted file.txt",
            "u AA N... 000000 100644 100644 100644 a b c both.txt",
        ]));
        assert_eq!(
            parsed.porcelain_v1,
            nul(&["UU conflicted file.txt", "AA both.txt"])
        );
    }

    #[test]
    fn newline_and_unicode_paths_survive_nul_framing() {
        let parsed = parse_porcelain_v2(&nul(&[
            "1 .M N... 100644 100644 100644 a b line\nbreak.txt",
            "? caf\u{e9}/\u{4e2d}\u{6587}.txt",
        ]));
        assert_eq!(
            parsed.porcelain_v1,
            nul(&[" M line\nbreak.txt", "?? caf\u{e9}/\u{4e2d}\u{6587}.txt"])
        );
    }

    #[test]
    fn non_utf8_paths_are_preserved_byte_for_byte() {
        let mut record = b"? ".to_vec();
        record.extend_from_slice(&[b'a', 0xff, 0xfe, b'.', b't']);
        record.push(0);
        let parsed = parse_porcelain_v2(&record);
        let mut expected = b"?? ".to_vec();
        expected.extend_from_slice(&[b'a', 0xff, 0xfe, b'.', b't']);
        expected.push(0);
        assert_eq!(parsed.porcelain_v1, expected);
    }

    #[test]
    fn truncated_records_are_skipped_not_panicked_on() {
        let parsed = parse_porcelain_v2(&nul(&[
            "1 .M",
            "2 R. N...",
            "u UU",
            "?",
            "# branch.ab +x -y",
        ]));
        assert!(parsed.porcelain_v1.is_empty());
        assert_eq!(parsed.ahead_behind, (None, None));
    }

    #[test]
    fn identity_lines_require_all_three_values() {
        assert_eq!(
            parse_identity_lines("C:/r/.git\nC:/r\nC:/r/.git\n"),
            Some(["C:/r/.git", "C:/r", "C:/r/.git"])
        );
        assert_eq!(parse_identity_lines("C:/r/.git\nC:/r\n"), None);
        assert_eq!(parse_identity_lines("C:/r/.git\n\nC:/r/.git\n"), None);
    }
}
