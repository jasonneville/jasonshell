//! Crate-wide lock poisoning policy (audit RS-12 / WIN-30).
//!
//! JasonShell is a shell: one panicking worker must never turn every later command, on the UI thread included, into a
//! panic or a permanently failing feature. The policy is therefore:
//!
//! * Default: take the guard with [`LockExt::lock_or_recover`] / [`RwLockExt::read_or_recover`] /
//!   [`RwLockExt::write_or_recover`]. A poisoned lock yields the inner guard (`PoisonError::into_inner`) and logs one
//!   `tracing::warn!` per call site naming the site (`#[track_caller]`).
//! * Only state whose invariants can be left half-updated by a panic between two writes may keep an explicit error
//!   instead, with a comment saying why. Those sites are listed in [`EXPLICIT_POISON_ALLOWLIST`] and the guard tests
//!   at the bottom of this file fail when a new `.expect("…poison…")` / `lock().unwrap()` appears anywhere else.
//!
//! Recovery is safe for the converted sites because their state is plain data that is revalidated on use (generation
//! counters, registries, geometry snapshots) and every transition is a short, panic-free field update.
use std::{
    collections::HashSet,
    panic::Location,
    sync::{Mutex, MutexGuard, OnceLock, RwLock, RwLockReadGuard, RwLockWriteGuard},
};

/// Locks that deliberately keep an explicit poison error instead of recovering (path suffix, reason).
/// Keep this empty unless recovering would expose a half-updated invariant.
#[cfg(test)]
pub(crate) const EXPLICIT_POISON_ALLOWLIST: &[(&str, &str)] = &[
    (
        "stack_popup/text_document/feasibility/backing.rs",
        "quota accounting: a panic mid-charge could leave the byte budget wrong; typed protocol error is the contract",
    ),
    (
        "stack_popup/text_document/feasibility/scheduler.rs",
        "actor state machine: a half-applied transition must fail the actor with a typed protocol error",
    ),
];

fn warn_once(kind: &'static str, site: &'static Location<'static>) {
    static SEEN: OnceLock<Mutex<HashSet<(&'static str, u32, u32)>>> = OnceLock::new();
    let seen = SEEN.get_or_init(|| Mutex::new(HashSet::new()));
    // The warn-set itself recovers: it only holds site keys.
    let mut seen = seen.lock().unwrap_or_else(|poison| poison.into_inner());
    if seen.insert((site.file(), site.line(), site.column())) {
        tracing::warn!(
            target: "jasonshell::sync",
            lock_kind = kind,
            site = %site,
            "recovered a poisoned lock after a panic on another thread"
        );
    }
}

/// `std::thread::spawn` with a mandatory name (audit RS-09), so crash dumps and ETW traces show
/// `jasonshell-<purpose>` instead of an anonymous thread. Like `thread::spawn`, it panics only when the OS cannot
/// create a thread. Use `thread::Builder::new().name(..)` directly where spawn failure must be handled.
pub(crate) fn spawn_named<F, T>(name: &'static str, work: F) -> std::thread::JoinHandle<T>
where
    F: FnOnce() -> T + Send + 'static,
    T: Send + 'static,
{
    debug_assert!(
        name.starts_with("jasonshell-"),
        "thread names are jasonshell-<purpose>"
    );
    std::thread::Builder::new()
        .name(name.to_owned())
        .spawn(work)
        .expect("the OS could not create a thread")
}

/// Fallible [`spawn_named`] for call sites that set state before spawning (a `running`/`refreshing` flag, an
/// owner record) and must restore it, or report the error, when the OS cannot create the thread.
pub(crate) fn try_spawn_named<F, T>(
    name: &'static str,
    work: F,
) -> std::io::Result<std::thread::JoinHandle<T>>
where
    F: FnOnce() -> T + Send + 'static,
    T: Send + 'static,
{
    debug_assert!(
        name.starts_with("jasonshell-"),
        "thread names are jasonshell-<purpose>"
    );
    std::thread::Builder::new()
        .name(name.to_owned())
        .spawn(work)
}

/// `Mutex` extension: take the guard even when a previous holder panicked.
pub(crate) trait LockExt<T: ?Sized> {
    #[track_caller]
    fn lock_or_recover(&self) -> MutexGuard<'_, T>;
}

impl<T: ?Sized> LockExt<T> for Mutex<T> {
    #[track_caller]
    fn lock_or_recover(&self) -> MutexGuard<'_, T> {
        match self.lock() {
            Ok(guard) => guard,
            Err(poison) => {
                warn_once("mutex", Location::caller());
                poison.into_inner()
            }
        }
    }
}

/// `RwLock` extension: take either guard even when a previous writer panicked.
#[allow(dead_code)]
pub(crate) trait RwLockExt<T: ?Sized> {
    #[track_caller]
    fn read_or_recover(&self) -> RwLockReadGuard<'_, T>;
    #[track_caller]
    fn write_or_recover(&self) -> RwLockWriteGuard<'_, T>;
}

impl<T: ?Sized> RwLockExt<T> for RwLock<T> {
    #[track_caller]
    fn read_or_recover(&self) -> RwLockReadGuard<'_, T> {
        match self.read() {
            Ok(guard) => guard,
            Err(poison) => {
                warn_once("rwlock-read", Location::caller());
                poison.into_inner()
            }
        }
    }

    #[track_caller]
    fn write_or_recover(&self) -> RwLockWriteGuard<'_, T> {
        match self.write() {
            Ok(guard) => guard,
            Err(poison) => {
                warn_once("rwlock-write", Location::caller());
                poison.into_inner()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        path::{Path, PathBuf},
        sync::Arc,
        thread,
    };

    fn poisoned_mutex() -> Arc<Mutex<Vec<u32>>> {
        let mutex = Arc::new(Mutex::new(vec![1]));
        let worker = Arc::clone(&mutex);
        let _ = thread::spawn(move || {
            let mut guard = worker.lock().unwrap();
            guard.push(2);
            panic!("poison the mutex on purpose");
        })
        .join();
        assert!(mutex.is_poisoned(), "fixture must be poisoned");
        mutex
    }

    #[test]
    fn mutex_lock_or_recover_returns_the_state_after_a_panic() {
        let mutex = poisoned_mutex();
        assert!(mutex.lock().is_err());
        let mut guard = mutex.lock_or_recover();
        assert_eq!(*guard, vec![1, 2]);
        guard.push(3);
        drop(guard);
        assert_eq!(*mutex.lock_or_recover(), vec![1, 2, 3]);
    }

    #[test]
    fn mutex_lock_or_recover_is_plain_lock_when_healthy() {
        let mutex = Mutex::new(7u8);
        assert_eq!(*mutex.lock_or_recover(), 7);
    }

    #[test]
    fn rwlock_helpers_recover_after_a_writer_panics() {
        let lock = Arc::new(RwLock::new(10u32));
        let worker = Arc::clone(&lock);
        let _ = thread::spawn(move || {
            let mut guard = worker.write().unwrap();
            *guard = 11;
            panic!("poison the rwlock on purpose");
        })
        .join();
        assert!(lock.is_poisoned());
        assert_eq!(*lock.read_or_recover(), 11);
        *lock.write_or_recover() = 12;
        assert_eq!(*lock.read_or_recover(), 12);
    }

    // ------------------------------------------------------------ source guards

    fn src_dir() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src")
    }

    fn is_test_path(path: &Path) -> bool {
        let rel = path.to_string_lossy().replace('\\', "/");
        let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
        stem.ends_with("_tests")
            || stem.ends_with("_test")
            || stem == "tests"
            || stem == "sync_ext"
            || rel.contains("/tests/")
            || rel.contains("_tests/")
    }

    fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
        for entry in fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                collect(&path, out);
            } else if path.extension().is_some_and(|e| e == "rs") && !is_test_path(&path) {
                out.push(path);
            }
        }
    }

    /// Production part of a source file: everything before the first `#[cfg(test)]` that gates a `mod`.
    /// Line endings are normalized so CRLF checkouts scan identically.
    pub(crate) fn production_lines(text: &str) -> Vec<String> {
        let lines: Vec<String> = text
            .replace("\r\n", "\n")
            .lines()
            .map(str::to_owned)
            .collect();
        for (index, line) in lines.iter().enumerate() {
            if line.trim() != "#[cfg(test)]" {
                continue;
            }
            let next = lines[index + 1..]
                .iter()
                .map(|l| l.trim())
                .find(|l| !l.starts_with("#[") && !l.is_empty());
            if next.is_some_and(|l| l.starts_with("mod ") || l.starts_with("pub mod ")) {
                return lines[..index].to_vec();
            }
        }
        lines
    }

    pub(crate) fn production_sources() -> Vec<(String, Vec<String>)> {
        let mut files = Vec::new();
        collect(&src_dir(), &mut files);
        files
            .into_iter()
            .map(|path| {
                let rel = path
                    .strip_prefix(src_dir())
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                let text = fs::read_to_string(&path).unwrap();
                (rel, production_lines(&text))
            })
            .collect()
    }

    fn is_comment(line: &str) -> bool {
        line.trim_start().starts_with("//")
    }

    fn is_banned_lock_call(line: &str) -> bool {
        if is_comment(line) {
            return false;
        }
        let compact: String = line.split_whitespace().collect();
        (compact.contains("lock().expect(") && compact.to_ascii_lowercase().contains("poison"))
            || compact.contains(".lock().unwrap()")
            || compact.contains(".read().unwrap()")
            || compact.contains(".write().unwrap()")
            || (compact.contains(".expect(\"") && compact.to_ascii_lowercase().contains("poison"))
            || (compact.contains(".map_err(|_|") && compact.to_ascii_lowercase().contains("poison"))
    }

    // ------------------------------------------------------------ RS-12: fail-soft lock sites

    /// Modules that deliberately keep "poisoned means skip / fail closed" (path fragment, reason).
    const FAIL_SOFT_ALLOWLIST: &[(&str, &str)] = &[
        (
            "snipping/",
            "screen-capture coordinators fail closed (typed `Inactive`/skip) rather than continue on a state machine a panic may have half-updated",
        ),
        (
            "stack_popup/text_document/feasibility/",
            "protocol state machines fail with typed errors (see EXPLICIT_POISON_ALLOWLIST)",
        ),
    ];

    /// Per-file count of fail-soft lock sites not yet converted to `lock_or_recover`. A ratchet in both directions:
    /// a count may not rise, a file may not appear that is not listed, and a count higher than the real one must be
    /// tightened (so converted sites cannot be silently re-introduced under a stale allowance).
    const FAIL_SOFT_BACKLOG: &[(&str, usize)] = &[
        ("appbar.rs", 6),
        ("diagnostics.rs", 3),
        ("explorer.rs", 4),
        ("graceful_exit.rs", 3),
        ("observability/logging.rs", 1),
        ("observability/stall.rs", 1),
        ("observability/stats.rs", 3),
        ("process_manager/native_runtime.rs", 9),
        ("process_manager/volume_probe.rs", 6),
        ("process_manager.rs", 5),
        ("search/providers/apps.rs", 2),
        // Orphan files (their `mod` lines are gone); pending deletion, kept only until the delete is permitted.
        ("search_sources/apps.rs", 2),
        ("search_sources/everything_ffi.rs", 3),
        ("search_sources/index.rs", 4),
        ("search_sources/windows_search.rs", 3),
        ("shutdown_workers.rs", 4),
        ("speech_runtime.rs", 85),
        ("stack_popup/folder_watch.rs", 15),
        ("stack_popup/git_refresh.rs", 6),
        ("stack_popup/popup_window.rs", 6),
        ("stack_popup/terminal.rs", 13),
        ("task_preview.rs", 1),
        ("task_windows/attention.rs", 6),
        ("task_windows/diagnostics.rs", 10),
        ("task_windows/icons.rs", 4),
        ("task_windows/native_hooks.rs", 10),
        ("task_windows/notifications.rs", 9),
        ("task_windows/windows.rs", 4),
        ("ui_state.rs", 2),
    ];

    /// Source lines (1-based) that take a `Mutex`/`RwLock` guard and treat poisoning as "skip / default / error":
    /// `.ok()`, `.is_ok*`, `.is_err()`, `.map(..)`, `.map_err(..)` (any message), `.unwrap_or*`, `let .. else`,
    /// `if let` / `while let` / `else if let`, and `match m.lock() { Ok(..) / Err(..) }`.
    fn fail_soft_lock_sites(lines: &[String]) -> Vec<usize> {
        let compact = |l: &String| -> String { l.split_whitespace().collect() };
        let mut hits = Vec::new();
        for (index, line) in lines.iter().enumerate() {
            if is_comment(line) {
                continue;
            }
            let here = compact(line);
            let Some(at) = ["lock()", "read()", "write()"]
                .iter()
                .filter_map(|needle| {
                    here.find(&format!(".{needle}"))
                        .map(|p| (p, needle.len() + 1))
                })
                .min()
            else {
                continue;
            };
            let after: String = here[at.0 + at.1..].to_owned()
                + &lines[index + 1..lines.len().min(index + 3)]
                    .iter()
                    .map(compact)
                    .collect::<String>();
            let skip_shape = [
                ".ok()",
                ".is_ok",
                ".is_err()",
                ".map(",
                ".map_err(",
                ".unwrap_or(",
                ".unwrap_or_default()",
                "else{",
            ]
            .iter()
            .any(|prefix| after.starts_with(prefix));
            let before = &here[..at.0];
            let if_let = [
                "ifletOk(",
                "ifletSome(",
                "whileletOk(",
                "whileletSome(",
                "elseifletOk(",
                "elseifletSome(",
                "}elseifletOk(",
            ]
            .iter()
            .any(|prefix| before.contains(prefix) || here.starts_with(prefix))
                && after.starts_with('{');
            let match_arms = before.contains("match")
                && (after.starts_with("{Ok(")
                    || after.starts_with("{Err(")
                    || after.starts_with("{Err(_)"));
            if skip_shape || if_let || match_arms {
                hits.push(index + 1);
            }
        }
        hits
    }

    #[test]
    fn fail_soft_detector_matches_the_known_shapes() {
        let l = |s: &str| production_lines(s);
        for bad in [
            "let Ok(mut s) = m.lock() else { return };",
            "if let Ok(mut s) = m.lock() {",
            "} else if let Ok(mut s) = m.lock() {",
            "while let Ok(mut s) = m.lock() {",
            "let x = m.lock().ok()?;",
            "let r = m\r\n    .lock()\r\n    .ok()\r\n    .and_then(f);",
            "m.lock().is_ok_and(|g| g.x)",
            "m.lock().map(|g| g.x).unwrap_or(0)",
            "let g = m.lock().map_err(|_| \"Failed to lock x\")?;",
            "let g = m\r\n    .lock()\r\n    .map_err(|e| e.to_string())?;",
            "let g = match m.lock() {\r\n    Ok(g) => g,\r\n    Err(_) => return,\r\n};",
            "let n = m.lock().unwrap_or_default();",
            "if let Ok(g) = m.read() {",
        ] {
            assert!(!fail_soft_lock_sites(&l(bad)).is_empty(), "missed: {bad}");
        }
        for good in [
            "let mut s = m.lock_or_recover();",
            "let g = m.lock().unwrap_or_else(|p| p.into_inner());",
            "match m.try_lock() { Ok(_) => {} }",
            "// if let Ok(s) = m.lock() {",
            "let g = m.write_or_recover();",
        ] {
            assert!(
                fail_soft_lock_sites(&l(good)).is_empty(),
                "false positive: {good}"
            );
        }
    }

    #[test]
    fn fail_soft_lock_sites_never_exceed_the_ratchet() {
        let mut problems = Vec::new();
        let mut actual_counts = std::collections::BTreeMap::new();
        for (rel, lines) in production_sources() {
            let sites = fail_soft_lock_sites(&lines);
            if sites.is_empty()
                || FAIL_SOFT_ALLOWLIST
                    .iter()
                    .any(|(fragment, _)| rel.contains(fragment))
            {
                continue;
            }
            actual_counts.insert(rel.clone(), sites.len());
            match FAIL_SOFT_BACKLOG.iter().find(|(file, _)| *file == rel) {
                None => problems.push(format!(
                    "(\"{rel}\", {}), // not in the backlog; use lock_or_recover:{}",
                    sites.len(),
                    sites
                        .iter()
                        .map(|n| format!("\n    {rel}:{n}: {}", lines[n - 1].trim()))
                        .collect::<String>()
                )),
                Some((_, allowed)) if sites.len() > *allowed => problems.push(format!(
                    "{rel}: {} fail-soft sites > ratchet {allowed}",
                    sites.len()
                )),
                Some((_, allowed)) if sites.len() < *allowed => problems.push(format!(
                    "{rel}: ratchet {allowed} is stale, tighten it to {}",
                    sites.len()
                )),
                Some(_) => {}
            }
        }
        for (file, allowed) in FAIL_SOFT_BACKLOG {
            if !actual_counts.contains_key(*file) {
                problems.push(format!(
                    "{file}: ratchet {allowed} but no sites remain, remove the entry"
                ));
            }
        }
        assert!(
            problems.is_empty(),
            "fail-soft lock ratchet:\n{}",
            problems.join("\n")
        );
    }

    // ------------------------------------------------------------ RS-09: named threads

    /// Files whose threads are still unnamed (path suffix, reason). Remove entries as the owning lane names them.
    const UNNAMED_THREAD_ALLOWLIST: &[(&str, &str)] = &[
        (
            "search/phase0_harness.rs",
            "cfg(test)-only module (declared under #[cfg(test)] in search/mod.rs)",
        ),
        (
            "search/phase3_harness.rs",
            "cfg(test)-only module (declared under #[cfg(test)] in search/mod.rs)",
        ),
        (
            "stack_popup/git_status.rs",
            "std::thread::scope fan-out owned by the SEC-03 git lane; name via Builder::spawn_scoped there",
        ),
    ];

    /// Files whose `.name(..)` argument is a variable: every literal that feeds it is checked at the call sites by
    /// the helper-literal rule below.
    const DYNAMIC_THREAD_NAME_FILES: &[&str] =
        &["graceful_exit.rs", "shutdown_workers.rs", "ipc/workers.rs"];

    /// Helpers that forward their first argument to `Builder::name`.
    const NAME_FORWARDING_CALLS: &[&str] = &["spawn_waiting(", "spawn_named(", "ComWorker::new("];

    fn thread_policy_violations(rel: &str, lines: &[String]) -> Vec<(usize, String)> {
        let compact = |l: &String| -> String { l.split_whitespace().collect() };
        let dynamic_names_allowed = DYNAMIC_THREAD_NAME_FILES.iter().any(|f| rel.ends_with(f));
        let mut hits = Vec::new();
        for (index, line) in lines.iter().enumerate() {
            if is_comment(line) {
                continue;
            }
            let n = index + 1;
            let here = compact(line);
            if line.contains("thread::spawn(") {
                hits.push((n, "unnamed thread::spawn".to_owned()));
            }
            if line.contains("thread::scope(") {
                hits.push((
                    n,
                    "thread::scope spawns are unnamed; use Builder::name().spawn_scoped".to_owned(),
                ));
            }
            // `use std::thread::spawn;` / `use std::thread::{self, spawn}` hide unqualified unnamed spawns.
            if here.starts_with("usestd::thread::spawn")
                || here.starts_with("usestd::thread::Builder")
            {
                hits.push((
                    n,
                    "import of thread::spawn/Builder; call it qualified".to_owned(),
                ));
            }
            if here.contains("thread::{") {
                let window: String = lines[index..lines.len().min(index + 4)]
                    .iter()
                    .map(compact)
                    .collect();
                let list = window
                    .split("thread::{")
                    .nth(1)
                    .and_then(|rest| rest.split('}').next())
                    .unwrap_or("");
                if list
                    .split(',')
                    .any(|item| item == "spawn" || item == "Builder" || item == "scope")
                {
                    hits.push((
                        n,
                        "import of thread::spawn/Builder/scope; call it qualified".to_owned(),
                    ));
                }
            }
            if here.contains("thread::Builder::new()")
                || (here.contains("Builder::new()") && here.contains("thread"))
            {
                let window: String = lines[index..lines.len().min(index + 8)]
                    .iter()
                    .map(compact)
                    .collect();
                let chain = window.split("Builder::new()").nth(1).unwrap_or("");
                match (chain.find(".name("), chain.find(".spawn")) {
                    (Some(name), Some(spawn)) if name < spawn => {
                        let arg = &chain[name + ".name(".len()..spawn];
                        let literal = arg.starts_with('"') || arg.starts_with("format!(\"");
                        if literal
                            && !(arg.starts_with("\"jasonshell-")
                                || arg.starts_with("format!(\"jasonshell-"))
                        {
                            hits.push((n, "thread name lacks the jasonshell- prefix".to_owned()));
                        } else if !literal && !dynamic_names_allowed {
                            hits.push((
                                n,
                                "thread name must be a jasonshell- literal (or list the file in DYNAMIC_THREAD_NAME_FILES)"
                                    .to_owned(),
                            ));
                        }
                    }
                    (_, Some(_)) => hits.push((n, "unnamed thread::Builder spawn".to_owned())),
                    _ => {}
                }
            }
            for call in NAME_FORWARDING_CALLS {
                let Some(at) = here.find(call) else { continue };
                let rest: String = here[at + call.len()..].to_owned()
                    + &lines[index + 1..lines.len().min(index + 2)]
                        .iter()
                        .map(compact)
                        .collect::<String>();
                if rest.starts_with('"') && !rest.starts_with("\"jasonshell-") {
                    hits.push((
                        n,
                        format!("{call} name literal lacks the jasonshell- prefix"),
                    ));
                }
            }
        }
        hits
    }

    #[test]
    fn thread_policy_detector_matches_the_known_shapes() {
        let check = |rel: &str, s: &str| thread_policy_violations(rel, &production_lines(s));
        for bad in [
            "let h = std::thread::spawn(move || {});",
            "let h = thread::spawn(|| {});",
            "let h = std::thread::Builder::new().spawn(|| {});",
            "let h = std::thread::Builder::new().name(\"worker\".into()).spawn(|| {});",
            "let h = std::thread::Builder::new().name(name.into()).spawn(|| {});",
            "std::thread::scope(|s| { s.spawn(|| {}); });",
            "use std::thread::spawn;",
            "use std::thread::{self, spawn};",
            "use std::thread::{\r\n    self,\r\n    Builder,\r\n};",
            "let w = spawn_named(\"worker\", || {});",
        ] {
            assert!(!check("x.rs", bad).is_empty(), "missed: {bad}");
        }
        for good in [
            "let h = std::thread::Builder::new()\r\n    .name(\"jasonshell-x\".into())\r\n    .spawn(|| {});",
            "let h = std::thread::Builder::new().name(format!(\"jasonshell-x-{n}\")).spawn(|| {});",
            "let w = spawn_named(\"jasonshell-worker\", || {});",
            "use std::thread::{self, JoinHandle};",
            "// thread::spawn(f) is banned",
        ] {
            assert!(check("x.rs", good).is_empty(), "false positive: {good}");
        }
        assert!(check(
            "graceful_exit.rs",
            "let h = std::thread::Builder::new().name(name.into()).spawn(|| {});"
        )
        .is_empty());
    }

    #[test]
    fn every_production_thread_is_named_with_the_jasonshell_prefix() {
        let mut offenders = Vec::new();
        for (rel, lines) in production_sources() {
            if UNNAMED_THREAD_ALLOWLIST
                .iter()
                .any(|(suffix, _)| rel.ends_with(suffix))
            {
                continue;
            }
            for (line_no, reason) in thread_policy_violations(&rel, &lines) {
                offenders.push(format!(
                    "{rel}:{line_no}: {reason}: {}",
                    lines[line_no - 1].trim()
                ));
            }
        }
        assert!(
            offenders.is_empty(),
            "name threads with thread::Builder::new().name(\"jasonshell-<purpose>\") or sync_ext::spawn_named:\n{}",
            offenders.join("\n")
        );
    }

    #[test]
    fn production_lines_handles_crlf_and_cuts_at_test_module() {
        let text =
            "fn a() {}\r\n#[cfg(test)]\r\nmod tests {\r\n  fn b() { m.lock().unwrap(); }\r\n}\r\n";
        let lines = production_lines(text);
        assert_eq!(lines, vec!["fn a() {}".to_string()]);
        let keep = "#[cfg(test)]\nfn helper() {}\nfn prod() { m.lock().unwrap(); }\n";
        assert_eq!(production_lines(keep).len(), 3);
    }

    #[test]
    fn banned_lock_call_detector_matches_the_known_bad_shapes() {
        assert!(is_banned_lock_call(
            "let g = s.lock().expect(\"state is poisoned\");"
        ));
        assert!(is_banned_lock_call("let g = s.lock().unwrap();"));
        assert!(is_banned_lock_call(
            "    .map_err(|_| \"state is poisoned\".to_string())?;"
        ));
        assert!(!is_banned_lock_call("// s.lock().unwrap() is banned"));
        assert!(!is_banned_lock_call("let g = s.lock_or_recover();"));
    }

    #[test]
    fn no_production_lock_unwrap_or_poison_expect_outside_the_allowlist() {
        let mut offenders = Vec::new();
        for (rel, lines) in production_sources() {
            if EXPLICIT_POISON_ALLOWLIST
                .iter()
                .any(|(suffix, _)| rel.ends_with(suffix))
            {
                continue;
            }
            for (index, line) in lines.iter().enumerate() {
                if is_banned_lock_call(line) {
                    offenders.push(format!("{rel}:{}: {}", index + 1, line.trim()));
                }
            }
        }
        assert!(
            offenders.is_empty(),
            "use LockExt::lock_or_recover (crate::sync_ext) instead of poison panics:\n{}",
            offenders.join("\n")
        );
    }
}
