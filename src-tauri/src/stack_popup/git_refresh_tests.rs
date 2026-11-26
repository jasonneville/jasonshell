//! RS-13 acceptance for the one-pass status refresh in `git_status.rs`: the new
//! implementation must produce exactly the model of the old sequential one, in
//! real repositories, with a fraction of the `git.exe` spawns.
//!
//! The old implementation stays in `git_status.rs` as
//! `stack_git_status_sequential` and is the oracle here.
use super::refresh_acceptance::{commands, reset_work};
use super::*;
use std::path::{Path, PathBuf};
use std::process::Command;

struct Sandbox(PathBuf);

impl Sandbox {
    fn new() -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "jasonshell-git-refresh-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&root).unwrap();
        Self(root)
    }

    fn init(&self, name: &str) -> PathBuf {
        let path = self.0.join(name);
        std::fs::create_dir_all(&path).unwrap();
        git(&path, &["init", "-b", "main"]);
        git(&path, &["config", "user.email", "fixture@example.invalid"]);
        git(&path, &["config", "user.name", "Fixture"]);
        git(&path, &["config", "commit.gpgsign", "false"]);
        git(&path, &["config", "core.autocrlf", "false"]);
        path
    }

    fn repo(&self, name: &str) -> PathBuf {
        let path = self.init(name);
        write(&path, "tracked.txt", "before\n");
        write(&path, "other.txt", "other\n");
        git(&path, &["add", "."]);
        git(&path, &["commit", "-m", "fixture"]);
        path
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn git(path: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(path)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "fixture git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

fn write(repo: &Path, relative: &str, content: &str) {
    let path = repo.join(relative);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::write(path, content).unwrap();
}

fn json(status: &Option<StackGitStatus>) -> serde_json::Value {
    serde_json::to_value(status).unwrap()
}

/// The new status must equal the old sequential model, field for field.
fn assert_matches_legacy(path: &Path) -> StackGitStatus {
    let path = path.to_str().unwrap();
    let new = stack_git_status_for_path(path).expect("new status");
    let old = stack_git_status_sequential(path).expect("legacy status");
    assert_eq!(json(&new), json(&old), "status model diverged for {path}");
    new.expect("repository status")
}

#[test]
fn busy_working_tree_with_upstream_matches_the_sequential_model() {
    let sandbox = Sandbox::new();
    let repo = sandbox.repo("busy");
    git(
        &repo,
        &[
            "config",
            "remote.origin.url",
            "git@github.com:fixture/repo.git",
        ],
    );
    git(&repo, &["checkout", "-q", "-b", "topic", "--track", "main"]);
    write(&repo, "topic.txt", "topic\n");
    git(&repo, &["add", "topic.txt"]);
    git(&repo, &["commit", "-m", "topic"]);
    git(&repo, &["checkout", "-q", "main"]);
    write(&repo, "main.txt", "main\n");
    git(&repo, &["add", "main.txt"]);
    git(&repo, &["commit", "-m", "main"]);
    git(&repo, &["checkout", "-q", "topic"]);

    write(&repo, "tracked.txt", "after\nmore\n");
    git(&repo, &["mv", "other.txt", "renamed other.txt"]);
    write(&repo, "renamed other.txt", "other\nplus\n");
    write(&repo, "staged new.txt", "one\ntwo\n");
    git(&repo, &["add", "staged new.txt"]);
    write(&repo, "caf\u{e9}/\u{4e2d}\u{6587}.txt", "unicode\n");
    write(&repo, "dir/with space.txt", "space\n");
    std::fs::remove_file(repo.join("topic.txt")).unwrap();

    let status = assert_matches_legacy(&repo);
    assert_eq!(status.branch, "topic");
    assert_eq!((status.ahead, status.behind), (Some(1), Some(1)));
    assert_eq!(
        status.remote_repository_url.as_deref(),
        Some("https://github.com/fixture/repo/tree/topic")
    );
    assert!(status.untracked >= 2 && status.deleted >= 1);
    // A subdirectory of the repository is the same repository.
    let nested = assert_matches_legacy(&repo.join("dir"));
    assert_eq!(nested.repository_root, status.repository_root);
}

#[test]
fn detached_head_has_no_branch_or_counts() {
    let sandbox = Sandbox::new();
    let repo = sandbox.repo("detached");
    git(&repo, &["checkout", "-q", "--detach"]);
    write(&repo, "tracked.txt", "changed\n");
    let status = assert_matches_legacy(&repo);
    assert_eq!(status.branch, "");
    assert_eq!((status.ahead, status.behind), (None, None));
    assert_eq!(status.modified, 1);
}

#[test]
fn unborn_branch_reports_its_name_and_untracked_files() {
    let sandbox = Sandbox::new();
    let repo = sandbox.init("unborn");
    write(&repo, "first.txt", "first\n");
    git(&repo, &["add", "first.txt"]);
    write(&repo, "second.txt", "second\n");
    let status = assert_matches_legacy(&repo);
    assert_eq!(status.branch, "main");
    assert_eq!((status.ahead, status.behind), (None, None));
    assert_eq!(status.added, 1);
    assert_eq!(status.untracked, 1);
}

#[test]
fn repository_without_upstream_or_remote_has_nullable_enrichment() {
    let sandbox = Sandbox::new();
    let repo = sandbox.repo("plain");
    let status = assert_matches_legacy(&repo);
    assert_eq!((status.ahead, status.behind), (None, None));
    assert!(status.remote_repository_url.is_none());
    assert!(status.entries.is_empty());
}

#[test]
fn linked_worktree_reports_its_own_root_and_branch() {
    let sandbox = Sandbox::new();
    let repo = sandbox.repo("main-tree");
    let linked = sandbox.0.join("linked");
    git(
        &repo,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "linked",
            linked.to_str().unwrap(),
        ],
    );
    write(&linked, "tracked.txt", "linked change\n");
    let status = assert_matches_legacy(&linked);
    assert_eq!(status.branch, "linked");
    let main_tree = assert_matches_legacy(&repo);
    assert_eq!(main_tree.branch, "main");
    assert_ne!(status.repository_root, main_tree.repository_root);
}

#[test]
fn merge_conflicts_are_counted_like_before() {
    let sandbox = Sandbox::new();
    let repo = sandbox.repo("conflict");
    git(&repo, &["checkout", "-q", "-b", "side"]);
    write(&repo, "tracked.txt", "side\n");
    git(&repo, &["commit", "-qam", "side"]);
    git(&repo, &["checkout", "-q", "main"]);
    write(&repo, "tracked.txt", "main\n");
    git(&repo, &["commit", "-qam", "main"]);
    let merge = Command::new("git")
        .arg("-C")
        .arg(&repo)
        .args(["merge", "side"])
        .output()
        .unwrap();
    assert!(!merge.status.success(), "fixture merge must conflict");
    let status = assert_matches_legacy(&repo);
    assert_eq!(status.conflicts, 1);
}

fn repo_with_module(sandbox: &Sandbox) -> PathBuf {
    let repo = sandbox.repo("with-module");
    let source = sandbox.repo("module-source");
    git(
        &repo,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            source.to_str().unwrap(),
            "module",
        ],
    );
    git(&repo, &["commit", "-qm", "add module"]);
    repo
}

#[test]
fn changed_submodule_commit_is_reported() {
    let sandbox = Sandbox::new();
    let repo = repo_with_module(&sandbox);
    write(
        &repo,
        "module/tracked.txt",
        "next commit
",
    );
    git(&repo.join("module"), &["add", "tracked.txt"]);
    git(
        &repo.join("module"),
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "commit",
            "-qm",
            "next",
        ],
    );
    let status = assert_matches_legacy(&repo);
    assert!(status
        .entries
        .iter()
        .any(|entry| entry.relative_path == "module"));
}

#[test]
fn work_tree_only_edit_inside_submodule_is_not_reported_by_automatic_status() {
    // Accepted trade-off: automatic status uses --ignore-submodules=dirty so a
    // submodule's own (possibly hostile) config is never consulted for re-hashing.
    let sandbox = Sandbox::new();
    let repo = repo_with_module(&sandbox);
    write(
        &repo,
        "module/tracked.txt",
        "dirty submodule
",
    );
    let status = assert_matches_legacy(&repo);
    assert!(!status
        .entries
        .iter()
        .any(|entry| entry.relative_path == "module"));
}

#[test]
fn v2_overflow_falls_back_to_the_sequential_read_with_the_same_model() {
    let sandbox = Sandbox::new();
    let repo = sandbox.repo("overflow");
    for index in 0..40 {
        write(
            &repo,
            &format!("tracked/file-{index}.txt"),
            "x
",
        );
    }
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-qm", "many"]);
    for index in 0..40 {
        write(
            &repo,
            &format!("tracked/file-{index}.txt"),
            "changed
",
        );
    }
    let path = repo.to_str().unwrap();
    let expected = json(&stack_git_status_sequential(path).unwrap());
    // A cap far below the v2 output, but above what the v1 read and the numstat reads need.
    super::STDOUT_CAP_OVERRIDE.with(|cap| cap.set(Some(3_000)));
    reset_work();
    let status = stack_git_status_for_path(path);
    let spawned = commands();
    super::STDOUT_CAP_OVERRIDE.with(|cap| cap.set(None));
    let status = status.expect("fallback must succeed").expect("repository");
    assert!(
        spawned
            .iter()
            .any(|args| args.iter().any(|arg| arg == "--porcelain=v2")),
        "v2 was tried first: {}",
        spawned_text(&spawned)
    );
    assert!(
        spawned
            .iter()
            .any(|args| args.iter().any(|arg| arg == "--porcelain=v1")),
        "then v1"
    );
    assert_eq!(json(&Some(status)), expected);
}

#[test]
fn not_a_repository_and_missing_folder_are_none() {
    let sandbox = Sandbox::new();
    assert!(stack_git_status_for_path(sandbox.0.to_str().unwrap())
        .unwrap()
        .is_none());
    assert!(
        stack_git_status_for_path(sandbox.0.join("missing").to_str().unwrap())
            .unwrap()
            .is_none()
    );
}

fn spawned_text(commands: &[Vec<String>]) -> String {
    commands
        .iter()
        .map(|args| args.join(" "))
        .collect::<Vec<_>>()
        .join(" | ")
}

#[test]
fn warm_refresh_needs_at_most_three_git_spawns() {
    let sandbox = Sandbox::new();
    let repo = sandbox.repo("spawns");
    git(
        &repo,
        &[
            "config",
            "remote.origin.url",
            "https://github.com/fixture/repo.git",
        ],
    );
    write(&repo, "tracked.txt", "changed\n");
    let path = repo.to_str().unwrap();

    reset_work();
    stack_git_status_for_path(path).unwrap().unwrap();
    let cold = commands();
    assert!(
        cold.len() <= 6,
        "cold refresh should need identity + 3 + remote probes: {}",
        spawned_text(&cold)
    );

    reset_work();
    let warm_status = stack_git_status_for_path(path).unwrap().unwrap();
    let warm = commands();
    assert!(
        warm.len() <= 3,
        "warm refresh must be status + two numstat reads: {}",
        spawned_text(&warm)
    );
    assert_eq!(
        warm.iter()
            .filter(|args| args.first().map(String::as_str) == Some("status")
                && args.iter().any(|arg| arg == "--porcelain=v2"))
            .count(),
        1
    );
    assert_eq!(
        warm.iter()
            .filter(|args| args.first().map(String::as_str) == Some("diff"))
            .count(),
        2
    );
    assert!(warm_status.remote_repository_url.is_some());

    reset_work();
    stack_git_status_sequential(path).unwrap().unwrap();
    assert!(
        commands().len() >= 7,
        "the oracle still spawns the old sequence: {}",
        spawned_text(&commands())
    );
}

#[test]
fn remote_url_follows_config_edits_without_waiting_for_the_ttl() {
    let sandbox = Sandbox::new();
    let repo = sandbox.repo("remote-edits");
    let path = repo.to_str().unwrap();
    assert!(stack_git_status_for_path(path)
        .unwrap()
        .unwrap()
        .remote_repository_url
        .is_none());

    git(
        &repo,
        &[
            "config",
            "remote.origin.url",
            "https://github.com/fixture/first.git",
        ],
    );
    let first = stack_git_status_for_path(path).unwrap().unwrap();
    assert_eq!(
        first.remote_repository_url.as_deref(),
        Some("https://github.com/fixture/first/tree/main")
    );

    git(
        &repo,
        &[
            "config",
            "remote.origin.url",
            "https://github.com/fixture/second-longer.git",
        ],
    );
    let second = stack_git_status_for_path(path).unwrap().unwrap();
    assert_eq!(
        second.remote_repository_url.as_deref(),
        Some("https://github.com/fixture/second-longer/tree/main")
    );

    git(&repo, &["config", "--unset", "remote.origin.url"]);
    assert!(stack_git_status_for_path(path)
        .unwrap()
        .unwrap()
        .remote_repository_url
        .is_none());
}

#[test]
fn identity_follows_a_repository_created_inside_a_cached_folder() {
    let sandbox = Sandbox::new();
    let repo = sandbox.repo("outer");
    let inner = repo.join("inner");
    std::fs::create_dir_all(&inner).unwrap();
    let inner_path = inner.to_str().unwrap();
    let outer = stack_git_status_for_path(inner_path).unwrap().unwrap();
    assert_eq!(
        PathBuf::from(&outer.repository_root),
        std::fs::canonicalize(&repo).unwrap()
    );

    git(&inner, &["init", "-b", "inner"]);
    let after = stack_git_status_for_path(inner_path).unwrap().unwrap();
    assert_eq!(
        PathBuf::from(&after.repository_root),
        std::fs::canonicalize(&inner).unwrap()
    );
    assert_eq!(after.branch, "inner");
}

#[test]
fn branch_switch_is_visible_on_the_next_refresh() {
    let sandbox = Sandbox::new();
    let repo = sandbox.repo("switch");
    let path = repo.to_str().unwrap();
    assert_eq!(
        stack_git_status_for_path(path).unwrap().unwrap().branch,
        "main"
    );
    git(&repo, &["checkout", "-q", "-b", "other"]);
    assert_eq!(
        stack_git_status_for_path(path).unwrap().unwrap().branch,
        "other"
    );
}

#[test]
#[ignore = "opt-in measurement of this checkout; run alone with --nocapture"]
fn measure_status_spawns_and_latency_on_this_checkout() {
    let checkout = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let path = checkout.to_str().unwrap();
    for sample in 0..5 {
        reset_work();
        let started = std::time::Instant::now();
        stack_git_status_sequential(path).unwrap().unwrap();
        let old_us = started.elapsed().as_micros();
        let old_spawns = commands().len();

        reset_work();
        let started = std::time::Instant::now();
        stack_git_status_for_path(path).unwrap().unwrap();
        let new_us = started.elapsed().as_micros();
        let new_spawns = commands().len();
        eprintln!(
            "STACK_GIT_STATUS sample={sample} old_spawns={old_spawns} old_us={old_us} new_spawns={new_spawns} new_us={new_us}"
        );
    }
}
