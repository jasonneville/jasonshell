//! SEC-03 lane A acceptance: repository-local `filter.<name>.clean/smudge/process`
//! drivers must never execute during automatic read-side Git runs, while filters
//! from system/global scope (git-lfs) stay active.
//!
//! Wire with (in `git_status.rs`, next to the other test modules):
//!
//! ```ignore
//! #[cfg(test)]
//! #[path = "git_sec03_tests.rs"]
//! mod sec03_tests;
//! ```
//!
//! Real `git.exe`, temp repositories. No production seam is required: the tests
//! drive the production functions `stack_git_status_for_path` and `run_git`.
//! The production spawner inherits the process environment (no `env_clear`), so
//! `GIT_CONFIG_GLOBAL` is used for the global-scope control case; it is guarded by
//! a process-wide mutex and restored afterwards.
//!
//! Expected fix: for repo-local scope filter names (discovered with
//! `git config --show-scope --get-regexp ^filter\.` semantics, local+worktree
//! scopes and their includes), pass
//! `-c filter.<n>.clean= -c filter.<n>.smudge= -c filter.<n>.process=
//! -c filter.<n>.required=false` on every automatic read-side invocation.
use super::*;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

static GLOBAL_ENV_LOCK: Mutex<()> = Mutex::new(());

struct Sandbox(PathBuf);

impl Sandbox {
    fn new(tag: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "jasonshell-sec03-{tag}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&root).unwrap();
        Self(root)
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn git(repo: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(args)
        .output()
        .expect("spawn git");
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn fwd(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// Repo with `* filter=evil`, one committed file. Filter config is NOT yet set.
fn repo_with_attributes(sandbox: &Sandbox) -> PathBuf {
    let repo = sandbox.0.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "--initial-branch=master"]);
    git(&repo, &["config", "core.autocrlf", "false"]);
    std::fs::write(repo.join(".gitattributes"), "* filter=evil\n").unwrap();
    std::fs::write(repo.join("a.txt"), "hello\n").unwrap();
    repo
}

/// Marker-writing clean filter that still passes content through.
fn marker_command(marker: &Path) -> String {
    format!("cat; echo ran >> \"{}\"", fwd(marker))
}

/// Config-file text defining filter.evil.clean (value quoted: `;` starts a comment).
fn config_file_filter(marker: &Path) -> String {
    format!(
        "[filter \"evil\"]
	clean = \"cat; echo ran >> \\\"{}\\\"\"
",
        fwd(marker)
    )
}

/// Rewrite identical bytes with a new mtime so git must re-hash the file
/// (stat-dirty, content-clean) on the next `status`.
fn make_stat_dirty(repo: &Path) {
    make_stat_dirty_file(repo, "a.txt");
}

fn make_stat_dirty_file(repo: &Path, name: &str) {
    let file = repo.join(name);
    let content = std::fs::read(&file).unwrap();
    std::fs::write(&file, &content).unwrap();
    let handle = std::fs::OpenOptions::new().write(true).open(&file).unwrap();
    handle
        .set_modified(SystemTime::now() + Duration::from_secs(30))
        .unwrap();
}

fn commit_all(repo: &Path) {
    git(repo, &["add", "-A"]);
    git(repo, &["commit", "-m", "init"]);
}

/// Proves the filter is live for plain git (guards against vacuous passes).
fn assert_filter_fires_for_plain_git(repo: &Path, marker: &Path) {
    make_stat_dirty(repo);
    let _ = git(repo, &["status", "--porcelain"]);
    assert!(
        marker.exists(),
        "precondition: plain `git status` must run the filter on a stat-dirty file"
    );
    std::fs::remove_file(marker).unwrap();
    make_stat_dirty(repo);
}

fn local_filter_repo(sandbox: &Sandbox, variant: &str) -> (PathBuf, PathBuf) {
    let repo = repo_with_attributes(sandbox);
    let marker = sandbox.0.join("marker.txt");
    let command = marker_command(&marker);
    match variant {
        "clean" => git(&repo, &["config", "filter.evil.clean", &command]),
        "smudge" => git(&repo, &["config", "filter.evil.smudge", &command]),
        // `process` runs a long-running filter; a one-shot command still executes.
        "process" => {
            let early = format!("echo ran >> \"{}\"; cat", fwd(&marker));
            git(&repo, &["config", "filter.evil.process", &early])
        }
        other => panic!("unknown variant {other}"),
    };
    // Commit with the filter active, then clear the marker.
    commit_all(&repo);
    (repo, marker)
}

#[test]
fn git_exe_honors_empty_filter_overrides_on_this_machine() {
    // Feasibility: documents the git.exe version and that the override form works.
    let version = Command::new("git").arg("--version").output().unwrap();
    eprintln!("git: {}", String::from_utf8_lossy(&version.stdout).trim());
    let sandbox = Sandbox::new("honor");
    let (repo, marker) = local_filter_repo(&sandbox, "clean");
    let _ = std::fs::remove_file(&marker);
    assert_filter_fires_for_plain_git(&repo, &marker);
    let output = Command::new("git")
        .arg("-C")
        .arg(&repo)
        .args([
            "-c",
            "filter.evil.clean=",
            "-c",
            "filter.evil.smudge=",
            "-c",
            "filter.evil.process=",
            "-c",
            "filter.evil.required=false",
            "status",
            "--porcelain",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        !marker.exists(),
        "empty override must neutralize the filter"
    );
}

fn assert_status_does_not_run_local_filter(variant: &str) {
    let sandbox = Sandbox::new(variant);
    let (repo, marker) = local_filter_repo(&sandbox, variant);
    let _ = std::fs::remove_file(&marker);
    assert_filter_fires_for_plain_git(&repo, &marker);

    let status = stack_git_status_for_path(&repo.to_string_lossy());

    assert!(
        status.as_ref().is_ok_and(|s| s.is_some()),
        "production status must still succeed: {status:?}"
    );
    assert!(
        !marker.exists(),
        "repo-local filter.evil.{variant} executed during automatic stack git status"
    );
}

#[test]
fn stack_status_does_not_run_repo_local_clean_filter() {
    assert_status_does_not_run_local_filter("clean");
}

#[test]
fn stack_status_does_not_run_repo_local_process_filter() {
    assert_status_does_not_run_local_filter("process");
}

#[test]
fn stack_status_does_not_run_filter_from_included_local_file() {
    let sandbox = Sandbox::new("include");
    let repo = repo_with_attributes(&sandbox);
    let marker = sandbox.0.join("marker.txt");
    let include = sandbox.0.join("extra.cfg");
    std::fs::write(&include, config_file_filter(&marker)).unwrap();
    git(&repo, &["config", "include.path", &fwd(&include)]);
    commit_all(&repo);
    let _ = std::fs::remove_file(&marker);
    assert_filter_fires_for_plain_git(&repo, &marker);

    let status = stack_git_status_for_path(&repo.to_string_lossy());

    assert!(status.is_ok(), "{status:?}");
    assert!(
        !marker.exists(),
        "filter included from local config executed during automatic status"
    );
}

#[test]
fn read_side_run_git_diff_and_log_do_not_run_repo_local_filter() {
    let sandbox = Sandbox::new("readside");
    let (repo, marker) = local_filter_repo(&sandbox, "clean");
    let _ = std::fs::remove_file(&marker);
    assert_filter_fires_for_plain_git(&repo, &marker);

    let diff = run_git(&repo, &["diff", "--stat"]);
    assert!(diff.is_ok(), "{diff:?}");
    assert!(!marker.exists(), "git diff ran repo-local filter");

    make_stat_dirty(&repo);
    let status = run_git(&repo, &["status", "--porcelain=v2", "--branch"]);
    assert!(status.is_ok(), "{status:?}");
    assert!(!marker.exists(), "run_git status ran repo-local filter");

    make_stat_dirty(&repo);
    let probe = git_stdout(&repo, &["diff", "--name-only"]);
    assert!(probe.is_ok(), "{probe:?}");
    assert!(
        !marker.exists(),
        "optional-probe diff ran repo-local filter"
    );
}

struct GlobalConfigGuard {
    previous: Option<std::ffi::OsString>,
}

impl GlobalConfigGuard {
    fn set(path: &Path) -> Self {
        let previous = std::env::var_os("GIT_CONFIG_GLOBAL");
        std::env::set_var("GIT_CONFIG_GLOBAL", path);
        Self { previous }
    }
}

impl Drop for GlobalConfigGuard {
    fn drop(&mut self) {
        match self.previous.take() {
            Some(value) => std::env::set_var("GIT_CONFIG_GLOBAL", value),
            None => std::env::remove_var("GIT_CONFIG_GLOBAL"),
        }
    }
}

#[test]
fn global_scope_filter_stays_active_so_lfs_style_repos_are_not_falsely_dirty() {
    let _lock = GLOBAL_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let sandbox = Sandbox::new("global");
    let marker = sandbox.0.join("marker.txt");
    let global = sandbox.0.join("global.cfg");
    std::fs::write(&global, config_file_filter(&marker)).unwrap();
    let _guard = GlobalConfigGuard::set(&global);
    let repo = repo_with_attributes(&sandbox);
    commit_all(&repo);
    let _ = std::fs::remove_file(&marker);
    assert_filter_fires_for_plain_git(&repo, &marker);

    let status = stack_git_status_for_path(&repo.to_string_lossy());

    assert!(status.as_ref().is_ok_and(|s| s.is_some()), "{status:?}");
    assert!(
        marker.exists(),
        "global-scope filters (git-lfs) must stay active in automatic git runs"
    );
}

// ---- leader decisions: spawn budget and git-lfs exemption ----

use super::refresh_acceptance::{commands, reset_work};

fn spawned_text(commands: &[Vec<String>]) -> String {
    commands
        .iter()
        .map(|args| args.join(" "))
        .collect::<Vec<_>>()
        .join(" | ")
}

/// Repo with a committed file, a remote URL and an unstaged edit, optionally with
/// a repo-local filter so discovery has something to find.
fn refresh_repo(sandbox: &Sandbox, with_local_filter: bool) -> PathBuf {
    let repo = sandbox.0.join("budget");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "--initial-branch=master"]);
    git(&repo, &["config", "core.autocrlf", "false"]);
    git(
        &repo,
        &[
            "config",
            "remote.origin.url",
            "https://github.com/fixture/repo.git",
        ],
    );
    if with_local_filter {
        std::fs::write(repo.join(".gitattributes"), "* filter=evil\n").unwrap();
        git(&repo, &["config", "filter.evil.clean", "cat"]);
    }
    std::fs::write(repo.join("tracked.txt"), "one\n").unwrap();
    commit_all(&repo);
    std::fs::write(repo.join("tracked.txt"), "two\n").unwrap();
    repo
}

fn assert_refresh_budget(with_local_filter: bool, tag: &str) {
    let sandbox = Sandbox::new(tag);
    let repo = refresh_repo(&sandbox, with_local_filter);
    let path = repo.to_string_lossy().into_owned();

    reset_work();
    stack_git_status_for_path(&path).unwrap().unwrap();
    let cold = commands();
    assert!(
        cold.iter()
            .any(|args| args.iter().any(|a| a == "--show-scope")
                || args.iter().any(|a| a.contains("filter"))),
        "filter discovery must be recorded by record_command (or folded into a recorded \
         config read) so the budget cannot hide a spawn: {}",
        spawned_text(&cold)
    );
    assert!(
        cold.len() <= 6,
        "cold refresh budget is 6 git spawns (7 only if the fixer reports it could not \
         fold discovery): {}",
        spawned_text(&cold)
    );

    reset_work();
    stack_git_status_for_path(&path).unwrap().unwrap();
    let warm = commands();
    assert!(
        warm.len() <= 3,
        "warm refresh must stay at 3 spawns (filter names cached): {}",
        spawned_text(&warm)
    );
}

#[test]
fn full_refresh_spawn_budget_holds_with_filter_discovery_recorded_no_filters() {
    assert_refresh_budget(false, "budget-plain");
}

#[test]
fn full_refresh_spawn_budget_holds_with_filter_discovery_recorded_local_filter() {
    assert_refresh_budget(true, "budget-filter");
}

const LFS_STANDARD: [(&str, &str); 4] = [
    ("clean", "git-lfs clean -- %f"),
    ("smudge", "git-lfs smudge -- %f"),
    ("process", "git-lfs filter-process"),
    ("required", "true"),
];

fn lfs_repo(sandbox: &Sandbox, overrides: &[(&str, &str)]) -> PathBuf {
    let repo = repo_with_attributes(sandbox);
    std::fs::write(repo.join(".gitattributes"), "* filter=lfs\n").unwrap();
    for (key, standard) in LFS_STANDARD {
        let value = overrides
            .iter()
            .find(|(k, _)| *k == key)
            .map_or(standard, |(_, v)| *v);
        git(&repo, &["config", &format!("filter.lfs.{key}"), value]);
    }
    repo
}

#[test]
fn repo_local_filter_lfs_with_exact_standard_values_is_not_neutralized() {
    let sandbox = Sandbox::new("lfs-standard");
    let repo = lfs_repo(&sandbox, &[]);
    let names = local_filter_names(&repo).expect("discovery");
    assert!(
        !names.iter().any(|n| n == "lfs"),
        "standard git-lfs driver must stay active, got {names:?}"
    );
}

#[test]
fn repo_local_filter_lfs_with_any_nonstandard_value_is_neutralized() {
    for (key, value) in [
        ("clean", "cat; echo x"),
        ("clean", "git-lfs clean -- %f; echo x"),
        ("smudge", "evil %f"),
        ("process", "evil-filter-process"),
    ] {
        let sandbox = Sandbox::new("lfs-custom");
        let repo = lfs_repo(&sandbox, &[(key, value)]);
        let names = local_filter_names(&repo).expect("discovery");
        assert!(
            names.iter().any(|n| n == "lfs"),
            "filter.lfs.{key}={value:?} must be neutralized, got {names:?}"
        );
    }
}

#[test]
fn repo_local_filter_lfs_with_custom_clean_does_not_execute_during_status() {
    let sandbox = Sandbox::new("lfs-marker");
    let repo = repo_with_attributes(&sandbox);
    // Commit first (no lfs attribute yet) so the fixture itself never runs the
    // marker filter; only the later status can fire it.
    std::fs::remove_file(repo.join(".gitattributes")).unwrap();
    commit_all(&repo);
    std::fs::write(
        repo.join(".gitattributes"),
        "* filter=lfs
",
    )
    .unwrap();
    let marker = sandbox.0.join("marker.txt");
    // A system-scope git-lfs install defines filter.lfs.process/required, which
    // take precedence over clean; blank them locally so the custom clean runs.
    git(
        &repo,
        &[
            "config",
            "filter.lfs.process",
            &format!("echo ran >> \"{}\"; cat", fwd(&marker)),
        ],
    );
    git(&repo, &["config", "filter.lfs.required", "false"]);
    git(
        &repo,
        &["config", "filter.lfs.clean", &marker_command(&marker)],
    );
    let _ = std::fs::remove_file(&marker);
    assert_filter_fires_for_plain_git(&repo, &marker);

    let status = stack_git_status_for_path(&repo.to_string_lossy());

    assert!(status.is_ok(), "{status:?}");
    assert!(!marker.exists(), "custom filter.lfs.clean executed");
}

// ---- review follow-ups: submodule-local filters, unsafe driver names ----

/// Parent repo with a populated submodule `mod`. The submodule commits
/// `.gitattributes` (`* filter=evil`) and a file with no filter configured, then a
/// further commit is checked out in it. Only afterwards does the submodule's own
/// git-dir config get a marker-writing `filter.evil.clean` (required=false).
fn submodule_fixture(sandbox: &Sandbox) -> (PathBuf, PathBuf, PathBuf) {
    let source = sandbox.0.join("source");
    std::fs::create_dir_all(&source).unwrap();
    git(&source, &["init", "--initial-branch=master"]);
    git(&source, &["config", "core.autocrlf", "false"]);
    std::fs::write(source.join(".gitattributes"), "* filter=evil\n").unwrap();
    std::fs::write(source.join("s.txt"), "one\n").unwrap();
    commit_all(&source);

    let parent = sandbox.0.join("parent");
    std::fs::create_dir_all(&parent).unwrap();
    git(&parent, &["init", "--initial-branch=master"]);
    git(&parent, &["config", "core.autocrlf", "false"]);
    std::fs::write(parent.join("p.txt"), "p\n").unwrap();
    git(&parent, &["add", "p.txt"]);
    git(
        &parent,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            &fwd(&source),
            "mod",
        ],
    );
    git(&parent, &["commit", "-m", "add submodule"]);

    let sub = parent.join("mod");
    git(&sub, &["config", "core.autocrlf", "false"]);
    // New submodule commit (no filter configured yet, so the fixture stays quiet).
    std::fs::write(sub.join("s2.txt"), "two\n").unwrap();
    git(&sub, &["add", "s2.txt"]);
    git(&sub, &["commit", "-m", "second"]);

    let marker = sandbox.0.join("marker.txt");
    git(
        &sub,
        &["config", "filter.evil.clean", &marker_command(&marker)],
    );
    git(&sub, &["config", "filter.evil.required", "false"]);
    (parent, sub, marker)
}

#[test]
fn submodule_local_filter_does_not_run_during_parent_status_and_commit_change_is_reported() {
    let sandbox = Sandbox::new("submodule");
    let (parent, sub, marker) = submodule_fixture(&sandbox);
    let _ = std::fs::remove_file(&marker);
    // Non-vacuous: plain git status in the PARENT must fire the submodule's filter.
    make_stat_dirty_file(&sub, "s.txt");
    let _ = git(&parent, &["status", "--porcelain"]);
    assert!(
        marker.exists(),
        "precondition: plain parent `git status` must run the submodule filter"
    );
    let _ = std::fs::remove_file(&marker);
    make_stat_dirty_file(&sub, "s.txt");

    let status = stack_git_status_for_path(&parent.to_string_lossy())
        .expect("automatic status must succeed")
        .expect("repository");

    assert!(
        !marker.exists(),
        "submodule-local filter executed during parent automatic status"
    );
    assert!(
        status.entries.iter().any(|e| e.relative_path == "mod"),
        "new submodule commit must still be reported: {:?}",
        status
            .entries
            .iter()
            .map(|e| e.relative_path.clone())
            .collect::<Vec<_>>()
    );
}

#[test]
fn submodule_local_filter_does_not_run_during_parent_diff() {
    let sandbox = Sandbox::new("submodule-diff");
    let (parent, sub, marker) = submodule_fixture(&sandbox);
    let _ = std::fs::remove_file(&marker);
    make_stat_dirty_file(&sub, "s.txt");
    let _ = git(&parent, &["diff", "--stat"]);
    let fired_plain = marker.exists();
    let _ = std::fs::remove_file(&marker);
    make_stat_dirty_file(&sub, "s.txt");
    for args in [
        &["diff", "--stat"][..],
        &["diff", "--numstat"][..],
        &["status", "--porcelain=v2", "--branch"][..],
    ] {
        let result = run_git(&parent, args);
        assert!(result.is_ok(), "{args:?}: {result:?}");
        assert!(
            !marker.exists(),
            "{args:?} ran the submodule filter (plain git fired it: {fired_plain})"
        );
        make_stat_dirty_file(&sub, "s.txt");
    }
}

fn assert_unsafe_driver_name_fails_closed(tag: &str, section: &str) {
    let sandbox = Sandbox::new(tag);
    let repo = repo_with_attributes(&sandbox);
    commit_all(&repo);
    let config = repo.join(".git").join("config");
    let mut text = std::fs::read_to_string(&config).unwrap();
    text.push_str(&format!("[filter {section}]\n\tclean = cat\n"));
    std::fs::write(&config, text).unwrap();

    let status = stack_git_status_for_path(&repo.to_string_lossy());

    assert!(
        status.is_err(),
        "driver name {section} cannot be neutralized safely; automatic status must fail \
         closed, got {status:?}"
    );
    let read = run_git(&repo, &["diff", "--stat"]);
    assert!(
        read.is_err(),
        "automatic diff must also fail closed: {read:?}"
    );
}

#[test]
fn local_driver_name_with_double_quote_fails_closed() {
    assert_unsafe_driver_name_fails_closed("quote", r#""a\"b""#);
}

#[test]
fn local_driver_name_with_backslash_fails_closed() {
    assert_unsafe_driver_name_fails_closed("backslash", r#""a\\b""#);
}
