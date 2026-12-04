//! SEC-03 repository-trust gate acceptance (RED until implemented).
//!
//! Wiring (one line, in `git_status.rs` beside the other test modules):
//!
//! ```ignore
//! #[cfg(test)]
//! #[path = "git_trust_tests.rs"]
//! mod trust_tests;
//! ```
//!
//! Real `git.exe`, temp repositories, the existing spawn recorder
//! (`refresh_acceptance::commands()`), no production-only fixtures.
//!
//! ## Seams the implementation must provide
//!
//! New production module `stack_popup/git_trust.rs` (declare `mod git_trust;` in
//! `stack_popup.rs`):
//!
//! ```ignore
//! pub(crate) enum DriveKind { Fixed, Removable, Network }
//! pub(crate) struct RepoRisk {
//!     /// Stable reason codes, no config values, no full paths:
//!     ///   removableDrive | networkDrive | hooks:<hook file name> | config:<dotted key>
//!     /// `<dotted key>` is compared case-insensitively here (git lowercases
//!     /// section/variable names; subsection e.g. remote name is kept as is).
//!     pub reasons: Vec<String>,
//!     /// Changes whenever reasons OR the risky config values OR hook file contents change.
//!     pub fingerprint: String,
//! }
//! /// Pure read-side assessment (spawns only Read-mode git; never gated itself).
//! pub(crate) fn assess_repository_risk(repo_root: &Path) -> Result<RepoRisk, String>;
//! /// `trust_stack_git_repository` core. Unknown / expired / reused / wrong-repo
//! /// token => IpcError `stale`.
//! pub(crate) fn trust_repository(path: &str, trust_token: &str) -> Result<(), IpcError>;
//! #[cfg(test)] pub(crate) fn override_drive_kind_for_tests(kind: DriveKind) -> impl Drop; // thread-local, guard restores
//! #[cfg(test)] pub(crate) fn advance_clock_for_tests(by: Duration);                       // thread-local offset added to "now" (TTL ~120s)
//! ```
//!
//! `git_status.rs` user-triggered entry points (`stack_git_commit`,
//! `stack_git_add_paths`, `stack_git_unstage_paths`, `stack_git_revert_paths`,
//! `stack_git_stash`, `stack_git_checkout_branch`, `stack_git_create_branch`,
//! `stack_git_remote_operation`) must return `Result<_, IpcError>` so the
//! `unauthorized` code + details survive. The gate runs inside `run_git_command`
//! for `LocalMutation` and `Remote` modes BEFORE `refresh_acceptance::record_command`
//! so a blocked run is never recorded as (or spawned as) a git command.
use super::sec03_tests::{EnvHold, GLOBAL_ENV_LOCK};
use super::*;
use crate::ipc::error::{IpcError, IpcErrorCode};
use crate::stack_popup::git_trust::{self, DriveKind};
use std::fmt::Debug;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};

struct Sandbox(PathBuf, #[allow(dead_code)] EnvHold);

impl Sandbox {
    fn new(tag: &str) -> Self {
        Self::with(tag, false)
    }

    fn exclusive(tag: &str) -> Self {
        Self::with(tag, true)
    }

    fn with(tag: &str, exclusive: bool) -> Self {
        let hold = if exclusive {
            EnvHold::Exclusive(GLOBAL_ENV_LOCK.write().unwrap_or_else(|e| e.into_inner()))
        } else {
            EnvHold::Shared(GLOBAL_ENV_LOCK.read().unwrap_or_else(|e| e.into_inner()))
        };
        let nanos = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "jasonshell-sec03trust-{tag}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&root).unwrap();
        Self(root, hold)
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
        .env("GIT_TERMINAL_PROMPT", "0")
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

/// Clean repo on a fixed drive with one commit, local identity, no risky config.
fn clean_repo(sandbox: &Sandbox, name: &str) -> PathBuf {
    let repo = sandbox.0.join(name);
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "--initial-branch=master"]);
    git(&repo, &["config", "user.name", "t"]);
    git(&repo, &["config", "user.email", "t@t"]);
    git(&repo, &["config", "core.autocrlf", "false"]);
    std::fs::write(repo.join("a.txt"), "one\n").unwrap();
    git(&repo, &["add", "a.txt"]);
    git(&repo, &["commit", "-m", "init"]);
    repo
}

fn hooks_dir(repo: &Path) -> PathBuf {
    repo.join(".git").join("hooks")
}

/// Executable hook (shebang script) that appends a line to `marker`.
fn write_hook(dir: &Path, name: &str, marker: &Path) {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(
        dir.join(name),
        format!("#!/bin/sh\necho ran >> \"{}\"\nexit 0\n", fwd(marker)),
    )
    .unwrap();
}

fn stage_change(repo: &Path, file: &str, content: &str) {
    std::fs::write(repo.join(file), content).unwrap();
    git(repo, &["add", file]);
}

fn head(repo: &Path) -> String {
    git(repo, &["rev-parse", "HEAD"]).trim().to_string()
}

fn reasons(risk: &git_trust::RepoRisk) -> Vec<String> {
    let mut reasons: Vec<String> = risk
        .reasons
        .iter()
        .map(|r| r.to_ascii_lowercase())
        .collect();
    reasons.sort();
    reasons
}

fn assess(repo: &Path) -> git_trust::RepoRisk {
    git_trust::assess_repository_risk(repo).expect("assess")
}

fn mutation_verbs_spawned() -> Vec<String> {
    refresh_acceptance::commands()
        .into_iter()
        .filter_map(|c| c.first().cloned())
        .filter(|verb| {
            matches!(
                verb.as_str(),
                "add" | "commit" | "restore" | "stash" | "switch" | "push" | "fetch" | "pull"
            )
        })
        .collect()
}

fn expect_trust_required<T: Debug>(result: Result<T, IpcError>) -> IpcError {
    let error = result.expect_err("action must be gated");
    assert_eq!(error.code, IpcErrorCode::Unauthorized, "{error:?}");
    let details = error.details.as_ref().expect("details present");
    assert_eq!(
        details.get("kind").map(String::as_str),
        Some("repositoryTrustRequired"),
        "{error:?}"
    );
    assert!(
        details.get("trustToken").is_some_and(|t| !t.is_empty()),
        "{error:?}"
    );
    error
}

fn token_of(error: &IpcError) -> String {
    error.details.as_ref().unwrap()["trustToken"].clone()
}

fn reasons_of(error: &IpcError) -> Vec<String> {
    let mut reasons: Vec<String> = error.details.as_ref().unwrap()["reasons"]
        .split('\n')
        .map(|r| r.to_ascii_lowercase())
        .collect();
    reasons.sort();
    reasons
}

fn assert_stale(result: Result<(), IpcError>) {
    let error = result.expect_err("token must be rejected");
    assert_eq!(error.code, IpcErrorCode::Stale, "{error:?}");
}

fn folder(repo: &Path) -> String {
    repo.to_string_lossy().into_owned()
}

fn commit_request(repo: &Path, message: &str) -> StackGitCommitRequest {
    StackGitCommitRequest {
        folder_path: folder(repo),
        message: message.to_string(),
        paths: vec!["a.txt".to_string()],
    }
}

fn stage_request(repo: &Path) -> StackGitStageRequest {
    StackGitStageRequest {
        folder_path: folder(repo),
        paths: vec!["a.txt".to_string()],
    }
}

/// Repo whose only risk is a local `core.sshCommand`.
fn ssh_risky_repo(sandbox: &Sandbox, name: &str) -> PathBuf {
    let repo = clean_repo(sandbox, name);
    git(
        &repo,
        &["config", "core.sshCommand", "ssh -i SECRET_KEY_VALUE"],
    );
    repo
}

// ---------------------------------------------------------------- assessment

#[test]
fn clean_fixed_drive_repo_has_no_risk_despite_system_and_global_credential_helpers() {
    // This machine (and every Git for Windows install) defines credential.helper in
    // system/global scope: only local/worktree scope may count.
    let sandbox = Sandbox::new("clean");
    let repo = clean_repo(&sandbox, "r");
    std::fs::write(
        hooks_dir(&repo).join("pre-commit.sample"),
        "#!/bin/sh\nexit 1\n",
    )
    .unwrap();
    let risk = assess(&repo);
    assert!(risk.reasons.is_empty(), "{:?}", risk.reasons);
}

#[test]
fn each_local_config_key_is_a_risk_reason() {
    // (git config key, value, expected reason code)
    let rows: &[(&str, &str, &str)] = &[
        ("core.hooksPath", "hooks-elsewhere", "config:core.hookspath"),
        ("core.sshCommand", "ssh -i k", "config:core.sshcommand"),
        ("credential.helper", "store", "config:credential.helper"),
        ("core.askPass", "tool", "config:core.askpass"),
        ("gpg.program", "gpg2", "config:gpg.program"),
        ("gpg.ssh.program", "ssh-keygen", "config:gpg.ssh.program"),
        ("gpg.x509.program", "gpgsm", "config:gpg.x509.program"),
        (
            "remote.origin.uploadpack",
            "x",
            "config:remote.origin.uploadpack",
        ),
        (
            "remote.origin.receivepack",
            "x",
            "config:remote.origin.receivepack",
        ),
        ("merge.drv.driver", "x %O %A %B", "config:merge.drv.driver"),
        ("filter.evil.clean", "cat", "config:filter.evil.clean"),
        ("filter.evil.smudge", "cat", "config:filter.evil.smudge"),
        ("filter.evil.process", "cat", "config:filter.evil.process"),
    ];
    for (key, value, expected) in rows {
        let sandbox = Sandbox::new("cfg");
        let repo = clean_repo(&sandbox, "r");
        git(&repo, &["config", key, value]);
        let found = reasons(&assess(&repo));
        assert!(
            found.iter().any(|r| r == expected),
            "{key}: expected {expected} in {found:?}"
        );
    }
}

#[test]
fn empty_credential_helper_is_not_a_risk() {
    let sandbox = Sandbox::new("emptycred");
    let repo = clean_repo(&sandbox, "r");
    git(&repo, &["config", "credential.helper", ""]);
    assert!(assess(&repo).reasons.is_empty());
}

#[test]
fn reasons_never_contain_config_values_or_full_paths() {
    let sandbox = Sandbox::new("noleak");
    let repo = ssh_risky_repo(&sandbox, "r");
    git(
        &repo,
        &["config", "credential.helper", "SECRET_HELPER_VALUE"],
    );
    write_hook(&hooks_dir(&repo), "pre-push", &sandbox.0.join("m.txt"));
    let joined = assess(&repo).reasons.join("\n");
    assert!(!joined.contains("SECRET"), "{joined}");
    assert!(!joined.contains("jasonshell-sec03trust"), "{joined}");
    assert!(!joined.contains('\\') && !joined.contains('/'), "{joined}");
}

#[test]
fn git_lfs_standard_filter_values_are_exempt_but_custom_lfs_values_are_not() {
    let sandbox = Sandbox::new("lfs");
    let repo = clean_repo(&sandbox, "std");
    git(
        &repo,
        &["config", "filter.lfs.clean", "git-lfs clean -- %f"],
    );
    git(
        &repo,
        &["config", "filter.lfs.smudge", "git-lfs smudge -- %f"],
    );
    git(
        &repo,
        &["config", "filter.lfs.process", "git-lfs filter-process"],
    );
    git(&repo, &["config", "filter.lfs.required", "true"]);
    assert!(
        assess(&repo).reasons.is_empty(),
        "{:?}",
        assess(&repo).reasons
    );

    let custom = clean_repo(&sandbox, "custom");
    git(
        &custom,
        &["config", "filter.lfs.clean", "git-lfs clean -- %f"],
    );
    git(&custom, &["config", "filter.lfs.smudge", "evil-smudge %f"]);
    assert!(reasons(&assess(&custom)).contains(&"config:filter.lfs.smudge".to_string()));
}

#[test]
fn values_pulled_in_through_include_path_from_local_config_count() {
    let sandbox = Sandbox::new("include");
    let repo = clean_repo(&sandbox, "r");
    let extra = sandbox.0.join("extra.cfg");
    std::fs::write(&extra, "[core]\n\tsshCommand = \"ssh -i included\"\n").unwrap();
    git(&repo, &["config", "include.path", &fwd(&extra)]);
    assert!(reasons(&assess(&repo)).contains(&"config:core.sshcommand".to_string()));
}

#[test]
fn worktree_scope_config_counts() {
    let sandbox = Sandbox::new("wtcfg");
    let repo = clean_repo(&sandbox, "r");
    git(&repo, &["config", "extensions.worktreeConfig", "true"]);
    git(
        &repo,
        &["config", "--worktree", "core.sshCommand", "ssh -i wt"],
    );
    assert!(reasons(&assess(&repo)).contains(&"config:core.sshcommand".to_string()));
}

#[test]
fn executable_hook_is_a_risk_but_sample_hooks_are_not() {
    let sandbox = Sandbox::new("hook");
    let repo = clean_repo(&sandbox, "r");
    let marker = sandbox.0.join("m.txt");
    write_hook(&hooks_dir(&repo), "pre-commit.sample", &marker);
    assert!(assess(&repo).reasons.is_empty());
    write_hook(&hooks_dir(&repo), "pre-commit", &marker);
    assert_eq!(
        reasons(&assess(&repo)),
        vec!["hooks:pre-commit".to_string()]
    );
    assert!(!marker.exists(), "assessment must never run a hook");
}

#[test]
fn hooks_in_core_hooks_path_directory_count() {
    let sandbox = Sandbox::new("hookspath");
    let repo = clean_repo(&sandbox, "r");
    let custom = sandbox.0.join("custom-hooks");
    write_hook(&custom, "pre-push", &sandbox.0.join("m.txt"));
    git(&repo, &["config", "core.hooksPath", &fwd(&custom)]);
    let found = reasons(&assess(&repo));
    assert!(
        found.contains(&"config:core.hookspath".to_string()),
        "{found:?}"
    );
    assert!(found.contains(&"hooks:pre-push".to_string()), "{found:?}");
}

#[test]
fn linked_worktree_sees_hooks_of_the_common_git_dir() {
    let sandbox = Sandbox::new("linked");
    let repo = clean_repo(&sandbox, "r");
    write_hook(&hooks_dir(&repo), "commit-msg", &sandbox.0.join("m.txt"));
    let linked = sandbox.0.join("linked");
    git(&repo, &["worktree", "add", "-b", "side", &fwd(&linked)]);
    assert_eq!(
        reasons(&assess(&linked)),
        vec!["hooks:commit-msg".to_string()]
    );
}

#[test]
fn removable_and_network_drives_are_risks_on_their_own() {
    let sandbox = Sandbox::new("drive");
    let repo = clean_repo(&sandbox, "r");
    {
        let _guard = git_trust::override_drive_kind_for_tests(DriveKind::Removable);
        assert_eq!(reasons(&assess(&repo)), vec!["removabledrive".to_string()]);
    }
    {
        let _guard = git_trust::override_drive_kind_for_tests(DriveKind::Network);
        assert_eq!(reasons(&assess(&repo)), vec!["networkdrive".to_string()]);
    }
    {
        let _guard = git_trust::override_drive_kind_for_tests(DriveKind::Fixed);
        assert!(assess(&repo).reasons.is_empty());
    }
    assert!(
        assess(&repo).reasons.is_empty(),
        "guard must restore the real classifier"
    );
}

#[test]
fn fingerprint_is_stable_and_tracks_config_value_hook_content_and_new_hooks() {
    let sandbox = Sandbox::new("fp");
    let repo = ssh_risky_repo(&sandbox, "r");
    let base = assess(&repo).fingerprint;
    assert_eq!(base, assess(&repo).fingerprint, "stable across calls");
    git(&repo, &["config", "core.sshCommand", "ssh -i OTHER"]);
    let after_config = assess(&repo).fingerprint;
    assert_ne!(base, after_config, "config value change");
    let marker = sandbox.0.join("m.txt");
    write_hook(&hooks_dir(&repo), "pre-commit", &marker);
    let with_hook = assess(&repo).fingerprint;
    assert_ne!(after_config, with_hook, "new hook");
    std::fs::write(
        hooks_dir(&repo).join("pre-commit"),
        "#!/bin/sh\necho different-body\nexit 0\n",
    )
    .unwrap();
    assert_ne!(with_hook, assess(&repo).fingerprint, "hook content change");
}

// ---------------------------------------------------------------- gate

#[test]
fn risky_repo_commit_is_refused_with_trust_details_and_git_is_not_spawned() {
    let sandbox = Sandbox::new("gatecommit");
    let repo = clean_repo(&sandbox, "r");
    let marker = sandbox.0.join("hook-ran.txt");
    write_hook(&hooks_dir(&repo), "pre-commit", &marker);
    git(
        &repo,
        &["config", "core.sshCommand", "ssh -i SECRET_KEY_VALUE"],
    );
    stage_change(&repo, "a.txt", "two\n");
    let before = head(&repo);
    refresh_acceptance::reset_work();

    let error = expect_trust_required(stack_git_commit(commit_request(&repo, "msg")));

    assert_eq!(
        reasons_of(&error),
        vec![
            "config:core.sshcommand".to_string(),
            "hooks:pre-commit".to_string()
        ]
    );
    let blob = format!("{error:?}");
    assert!(!blob.contains("SECRET_KEY_VALUE"), "{blob}");
    assert_eq!(mutation_verbs_spawned(), Vec::<String>::new());
    assert!(!marker.exists(), "hook must not run");
    assert_eq!(head(&repo), before, "no commit created");
}

#[test]
fn every_user_triggered_local_action_is_gated_without_spawning_the_mutation() {
    let sandbox = Sandbox::new("gateall");
    let repo = ssh_risky_repo(&sandbox, "r");
    stage_change(&repo, "a.txt", "two\n");
    refresh_acceptance::reset_work();

    expect_trust_required(stack_git_add_paths(stage_request(&repo)));
    expect_trust_required(stack_git_unstage_paths(stage_request(&repo)));
    expect_trust_required(stack_git_revert_paths(StackGitRevertRequest {
        folder_path: folder(&repo),
        paths: vec!["a.txt".to_string()],
    }));
    expect_trust_required(stack_git_stash(StackGitStashRequest {
        folder_path: folder(&repo),
        message: Some("wip".to_string()),
        include_untracked: false,
    }));
    expect_trust_required(stack_git_checkout_branch(StackGitBranchRequest {
        folder_path: folder(&repo),
        branch_name: "master".to_string(),
        checkout: None,
        source_branch: None,
        force: None,
        remove_worktree: None,
        worktree_path: None,
    }));
    expect_trust_required(stack_git_create_branch(StackGitBranchRequest {
        folder_path: folder(&repo),
        branch_name: "feature".to_string(),
        checkout: Some(true),
        source_branch: None,
        force: None,
        remove_worktree: None,
        worktree_path: None,
    }));

    assert_eq!(mutation_verbs_spawned(), Vec::<String>::new());
    let branches = git(&repo, &["branch", "--list"]);
    assert!(!branches.contains("feature"), "{branches}");
    assert_eq!(
        git(&repo, &["diff", "--cached", "--name-only"]).trim(),
        "a.txt",
        "index untouched"
    );
}

#[test]
fn remote_actions_are_gated_before_fetch_pull_push_spawn() {
    let sandbox = Sandbox::new("gateremote");
    let repo = ssh_risky_repo(&sandbox, "r");
    let bare = sandbox.0.join("remote.git");
    std::fs::create_dir_all(&bare).unwrap();
    git(&bare, &["init", "--bare"]);
    git(&repo, &["remote", "add", "origin", &fwd(&bare)]);
    refresh_acceptance::reset_work();

    for operation in ["fetch", "pull", "push"] {
        expect_trust_required(stack_git_remote_operation(&folder(&repo), operation));
    }
    assert_eq!(mutation_verbs_spawned(), Vec::<String>::new());
    let remote_heads = git(&bare, &["for-each-ref"]);
    assert!(
        remote_heads.trim().is_empty(),
        "nothing pushed: {remote_heads}"
    );
}

#[test]
fn removable_drive_alone_gates_a_mutation_and_trust_lets_it_run() {
    let sandbox = Sandbox::new("gatedrive");
    let repo = clean_repo(&sandbox, "r");
    let _guard = git_trust::override_drive_kind_for_tests(DriveKind::Removable);
    let error = expect_trust_required(stack_git_add_paths(stage_request(&repo)));
    assert_eq!(reasons_of(&error), vec!["removabledrive".to_string()]);
    git_trust::trust_repository(&folder(&repo), &token_of(&error)).expect("trust");
    stack_git_add_paths(stage_request(&repo)).expect("runs after trust");
}

#[test]
fn network_drive_alone_gates_a_mutation() {
    let sandbox = Sandbox::new("gatenet");
    let repo = clean_repo(&sandbox, "r");
    let _guard = git_trust::override_drive_kind_for_tests(DriveKind::Network);
    let error = expect_trust_required(stack_git_add_paths(stage_request(&repo)));
    assert_eq!(reasons_of(&error), vec!["networkdrive".to_string()]);
}

#[test]
fn automatic_reads_are_never_gated_on_a_risky_repo() {
    let sandbox = Sandbox::new("reads");
    let repo = ssh_risky_repo(&sandbox, "r");
    write_hook(&hooks_dir(&repo), "pre-commit", &sandbox.0.join("m.txt"));
    let _guard = git_trust::override_drive_kind_for_tests(DriveKind::Removable);
    let status = stack_git_status_for_path(&folder(&repo)).expect("status not gated");
    assert!(status.is_some());
    stack_git_log(StackGitLogRequest {
        folder_path: folder(&repo),
        limit: None,
    })
    .expect("log not gated");
}

#[test]
fn no_risk_repo_commits_without_prompt_exactly_as_before() {
    let sandbox = Sandbox::new("passthrough");
    let repo = clean_repo(&sandbox, "r");
    stage_change(&repo, "a.txt", "two\n");
    let before = head(&repo);
    stack_git_commit(commit_request(&repo, "plain")).expect("no prompt");
    assert_ne!(head(&repo), before);
}

// ---------------------------------------------------------------- trust lifecycle

#[test]
fn trust_with_token_runs_the_action_with_hooks_live_and_stops_asking() {
    let sandbox = Sandbox::new("trusted");
    let repo = clean_repo(&sandbox, "r");
    let marker = sandbox.0.join("hook-ran.txt");
    write_hook(&hooks_dir(&repo), "pre-commit", &marker);
    stage_change(&repo, "a.txt", "two\n");

    let error = expect_trust_required(stack_git_commit(commit_request(&repo, "msg")));
    assert!(!marker.exists());
    git_trust::trust_repository(&folder(&repo), &token_of(&error)).expect("trust");

    stack_git_commit(commit_request(&repo, "msg")).expect("commit after trust");
    assert!(marker.exists(), "hooks stay live after explicit trust");

    // Same fingerprint => no second prompt for any later action.
    stage_change(&repo, "a.txt", "three\n");
    stack_git_commit(commit_request(&repo, "again")).expect("still trusted");
}

#[test]
fn token_is_single_use() {
    let sandbox = Sandbox::new("single");
    let repo = ssh_risky_repo(&sandbox, "r");
    let error = expect_trust_required(stack_git_add_paths(stage_request(&repo)));
    let token = token_of(&error);
    git_trust::trust_repository(&folder(&repo), &token).expect("first use");
    assert_stale(git_trust::trust_repository(&folder(&repo), &token));
}

#[test]
fn unknown_token_is_stale_and_does_not_trust() {
    let sandbox = Sandbox::new("wrongtoken");
    let repo = ssh_risky_repo(&sandbox, "r");
    expect_trust_required(stack_git_add_paths(stage_request(&repo)));
    assert_stale(git_trust::trust_repository(
        &folder(&repo),
        "not-a-real-token",
    ));
    expect_trust_required(stack_git_add_paths(stage_request(&repo)));
}

#[test]
fn token_expires_after_the_ttl() {
    let sandbox = Sandbox::new("expiry");
    let repo = ssh_risky_repo(&sandbox, "r");
    let error = expect_trust_required(stack_git_add_paths(stage_request(&repo)));
    git_trust::advance_clock_for_tests(Duration::from_secs(10 * 60));
    assert_stale(git_trust::trust_repository(
        &folder(&repo),
        &token_of(&error),
    ));
    expect_trust_required(stack_git_add_paths(stage_request(&repo)));
}

#[test]
fn token_is_bound_to_its_repository() {
    let sandbox = Sandbox::new("bound");
    let a = ssh_risky_repo(&sandbox, "a");
    let b = ssh_risky_repo(&sandbox, "b");
    let error = expect_trust_required(stack_git_add_paths(stage_request(&a)));
    assert_stale(git_trust::trust_repository(&folder(&b), &token_of(&error)));
    expect_trust_required(stack_git_add_paths(stage_request(&b)));
}

#[test]
fn token_issued_before_the_risk_changed_is_stale() {
    let sandbox = Sandbox::new("tokenfp");
    let repo = ssh_risky_repo(&sandbox, "r");
    let error = expect_trust_required(stack_git_add_paths(stage_request(&repo)));
    git(
        &repo,
        &["config", "core.sshCommand", "ssh -i CHANGED_AFTER_PROMPT"],
    );
    assert_stale(git_trust::trust_repository(
        &folder(&repo),
        &token_of(&error),
    ));
}

#[test]
fn each_denial_issues_a_fresh_token() {
    let sandbox = Sandbox::new("fresh");
    let repo = ssh_risky_repo(&sandbox, "r");
    let first = token_of(&expect_trust_required(stack_git_add_paths(stage_request(
        &repo,
    ))));
    let second = token_of(&expect_trust_required(stack_git_add_paths(stage_request(
        &repo,
    ))));
    assert_ne!(first, second);
}

#[test]
fn trust_is_re_requested_when_the_risk_fingerprint_changes() {
    let sandbox = Sandbox::new("refp");
    let repo = clean_repo(&sandbox, "r");
    let marker = sandbox.0.join("hook-ran.txt");
    write_hook(&hooks_dir(&repo), "pre-commit", &marker);
    stage_change(&repo, "a.txt", "two\n");

    let first = expect_trust_required(stack_git_commit(commit_request(&repo, "m1")));
    let first_token = token_of(&first);
    git_trust::trust_repository(&folder(&repo), &first_token).unwrap();
    stack_git_commit(commit_request(&repo, "m1")).unwrap();

    // A new hook appears after trust.
    write_hook(&hooks_dir(&repo), "commit-msg", &sandbox.0.join("m2.txt"));
    stage_change(&repo, "a.txt", "three\n");
    let second = expect_trust_required(stack_git_commit(commit_request(&repo, "m2")));
    assert!(reasons_of(&second).contains(&"hooks:commit-msg".to_string()));
    assert_ne!(token_of(&second), first_token);
    assert_stale(git_trust::trust_repository(&folder(&repo), &first_token));
    git_trust::trust_repository(&folder(&repo), &token_of(&second)).unwrap();
    stack_git_commit(commit_request(&repo, "m2")).unwrap();

    // Rewriting an already-trusted hook also re-prompts.
    std::fs::write(
        hooks_dir(&repo).join("pre-commit"),
        "#!/bin/sh\nexit 0\n# swapped\n",
    )
    .unwrap();
    stage_change(&repo, "a.txt", "four\n");
    expect_trust_required(stack_git_commit(commit_request(&repo, "m3")));
}

#[test]
fn trust_is_re_requested_when_a_trusted_config_value_changes() {
    let sandbox = Sandbox::new("recfg");
    let repo = ssh_risky_repo(&sandbox, "r");
    let error = expect_trust_required(stack_git_add_paths(stage_request(&repo)));
    git_trust::trust_repository(&folder(&repo), &token_of(&error)).unwrap();
    stack_git_add_paths(stage_request(&repo)).unwrap();
    git(&repo, &["config", "core.sshCommand", "ssh -i SWAPPED"]);
    expect_trust_required(stack_git_add_paths(stage_request(&repo)));
}

#[test]
fn trust_is_per_repository_and_shared_across_linked_worktrees_of_one_common_dir() {
    let sandbox = Sandbox::new("scope");
    let repo = clean_repo(&sandbox, "main");
    write_hook(&hooks_dir(&repo), "pre-commit", &sandbox.0.join("m.txt"));
    let other = ssh_risky_repo(&sandbox, "other");
    let linked = sandbox.0.join("linked");
    git(&repo, &["worktree", "add", "-b", "side", &fwd(&linked)]);

    let error = expect_trust_required(stack_git_add_paths(stage_request(&linked)));
    git_trust::trust_repository(&folder(&linked), &token_of(&error)).unwrap();
    stack_git_add_paths(stage_request(&repo)).expect("same common git dir, same fingerprint");
    expect_trust_required(stack_git_add_paths(stage_request(&other)));
}

#[test]
fn trusting_a_non_repository_path_is_rejected() {
    let sandbox = Sandbox::new("nonrepo");
    let dir = sandbox.0.join("plain");
    std::fs::create_dir_all(&dir).unwrap();
    assert!(git_trust::trust_repository(&folder(&dir), "whatever").is_err());
}

#[test]
fn push_after_trust_executes_repo_hooks_and_reaches_the_remote() {
    let sandbox = Sandbox::new("push");
    let repo = clean_repo(&sandbox, "r");
    let bare = sandbox.0.join("remote.git");
    std::fs::create_dir_all(&bare).unwrap();
    git(&bare, &["init", "--bare"]);
    git(&repo, &["remote", "add", "origin", &fwd(&bare)]);
    let marker = sandbox.0.join("pre-push-ran.txt");
    write_hook(&hooks_dir(&repo), "pre-push", &marker);

    let error = expect_trust_required(stack_git_remote_operation(&folder(&repo), "push"));
    assert!(!marker.exists());
    git_trust::trust_repository(&folder(&repo), &token_of(&error)).unwrap();
    stack_git_remote_operation(&folder(&repo), "push").expect("push after trust");
    assert!(marker.exists(), "pre-push hook is live after trust");
    assert!(!git(&bare, &["for-each-ref"]).trim().is_empty());
}

// ---------------------------------------------------------------- review regressions

fn is_format_or_bidi(c: char) -> bool {
    matches!(c,
        '\u{00AD}' | '\u{061C}' | '\u{180E}' | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}'
        | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{206F}' | '\u{FEFF}' | '\u{FFF9}'..='\u{FFFB}')
        || c.is_control()
}

fn write_many_files(dir: &Path, prefix: &str, ext: &str, count: usize) {
    std::fs::create_dir_all(dir).unwrap();
    for i in 0..count {
        std::fs::write(
            dir.join(format!("{prefix}{i:03}{ext}")),
            "#!/bin/sh\nexit 0\n",
        )
        .unwrap();
    }
}

#[test]
fn many_sample_files_cannot_hide_a_real_hook() {
    let sandbox = Sandbox::new("manysamples");
    let repo = clean_repo(&sandbox, "r");
    write_many_files(&hooks_dir(&repo), "a", ".sample", 300);
    write_hook(&hooks_dir(&repo), "pre-commit", &sandbox.0.join("m.txt"));
    assert_eq!(
        reasons(&assess(&repo)),
        vec!["hooks:pre-commit".to_string()]
    );
    let error = expect_trust_required(stack_git_add_paths(stage_request(&repo)));
    assert_eq!(reasons_of(&error), vec!["hooks:pre-commit".to_string()]);
}

#[test]
fn samples_only_even_when_hundreds_are_not_a_risk() {
    let sandbox = Sandbox::new("onlysamples");
    let repo = clean_repo(&sandbox, "r");
    write_many_files(&hooks_dir(&repo), "a", ".sample", 300);
    assert!(assess(&repo).reasons.is_empty());
}

#[test]
fn more_than_256_non_sample_hook_files_report_too_many_files_and_feed_the_fingerprint() {
    let sandbox = Sandbox::new("toomany");
    let repo = clean_repo(&sandbox, "r");
    write_many_files(&hooks_dir(&repo), "h", "", 300);
    let found = reasons(&assess(&repo));
    assert!(
        found.contains(&"hooks:too-many-files".to_string()),
        "{found:?}"
    );
    let before = assess(&repo).fingerprint;
    std::fs::write(hooks_dir(&repo).join("h999"), "#!/bin/sh\necho changed\n").unwrap();
    assert_ne!(
        before,
        assess(&repo).fingerprint,
        "file beyond the cap still changes the fingerprint"
    );
    let error = expect_trust_required(stack_git_add_paths(stage_request(&repo)));
    assert!(reasons_of(&error).contains(&"hooks:too-many-files".to_string()));
}

fn branch_request(repo: &Path, name: &str) -> StackGitBranchRequest {
    StackGitBranchRequest {
        folder_path: folder(repo),
        branch_name: name.to_string(),
        checkout: None,
        source_branch: None,
        force: Some(true),
        remove_worktree: None,
        worktree_path: None,
    }
}

#[test]
fn delete_branch_is_gated_in_a_risky_untrusted_repo_and_runs_after_trust() {
    let sandbox = Sandbox::new("delbranch");
    let repo = ssh_risky_repo(&sandbox, "r");
    git(&repo, &["branch", "topic"]);
    refresh_acceptance::reset_work();

    let error = expect_trust_required(stack_git_delete_branch(branch_request(&repo, "topic")));
    assert!(
        git(&repo, &["branch", "--list", "topic"]).contains("topic"),
        "branch must survive"
    );
    let spawned: Vec<Vec<String>> = refresh_acceptance::commands();
    assert!(
        !spawned
            .iter()
            .any(|c| c.first().map(String::as_str) == Some("branch")
                && c.iter().any(|a| a == "-d" || a == "-D")),
        "{spawned:?}"
    );
    assert!(
        !spawned
            .iter()
            .any(|c| c.first().map(String::as_str) == Some("worktree")
                && c.get(1).map(String::as_str) == Some("remove")),
        "{spawned:?}"
    );

    // The async wrapper used by the tauri command carries the same typed error.
    let via_async = tauri::async_runtime::block_on(stack_git_delete_branch_async(branch_request(
        &repo, "topic",
    )));
    expect_trust_required(via_async);

    git_trust::trust_repository(&folder(&repo), &token_of(&error)).unwrap();
    stack_git_delete_branch(branch_request(&repo, "topic")).expect("deletes after trust");
    assert!(!git(&repo, &["branch", "--list", "topic"]).contains("topic"));
}

#[test]
fn delete_branch_with_linked_worktree_is_gated_before_worktree_remove() {
    let sandbox = Sandbox::new("delwt");
    let repo = ssh_risky_repo(&sandbox, "r");
    let linked = sandbox.0.join("linked");
    git(&repo, &["worktree", "add", "-b", "side", &fwd(&linked)]);
    let mut request = branch_request(&repo, "side");
    request.remove_worktree = Some(true);
    request.worktree_path = Some(linked.to_string_lossy().into_owned());
    expect_trust_required(stack_git_delete_branch(request));
    assert!(linked.exists(), "worktree directory must survive");
    assert!(git(&repo, &["branch", "--list", "side"]).contains("side"));
}

#[test]
fn retargeted_git_pointer_is_reassessed_not_served_from_the_identity_cache() {
    let sandbox = Sandbox::new("retarget");
    let clean = clean_repo(&sandbox, "clean");
    let hooked = clean_repo(&sandbox, "hooked");
    write_hook(&hooks_dir(&hooked), "pre-commit", &sandbox.0.join("m.txt"));
    let path = sandbox.0.join("pointer");
    std::fs::create_dir_all(&path).unwrap();
    std::fs::write(path.join("a.txt"), "x\n").unwrap();
    let point_at = |target: &Path| {
        std::fs::write(
            path.join(".git"),
            format!("gitdir: {}\n", fwd(&target.join(".git"))),
        )
        .unwrap();
    };

    point_at(&clean);
    stack_git_add_paths(stage_request(&path))
        .expect("clean target: no prompt (primes identity cache)");
    point_at(&hooked);
    let error = expect_trust_required(stack_git_add_paths(stage_request(&path)));
    assert!(
        reasons_of(&error).contains(&"hooks:pre-commit".to_string()),
        "{error:?}"
    );
}

#[test]
fn retargeting_a_trusted_pointer_to_another_repo_does_not_inherit_trust() {
    let sandbox = Sandbox::new("retarget-trusted");
    let first = clean_repo(&sandbox, "first");
    let second = clean_repo(&sandbox, "second");
    write_hook(&hooks_dir(&first), "pre-commit", &sandbox.0.join("m1.txt"));
    write_hook(&hooks_dir(&second), "pre-commit", &sandbox.0.join("m2.txt"));
    let path = sandbox.0.join("pointer");
    std::fs::create_dir_all(&path).unwrap();
    std::fs::write(path.join("a.txt"), "x\n").unwrap();
    std::fs::write(
        path.join(".git"),
        format!("gitdir: {}\n", fwd(&first.join(".git"))),
    )
    .unwrap();
    let error = expect_trust_required(stack_git_add_paths(stage_request(&path)));
    git_trust::trust_repository(&folder(&path), &token_of(&error)).unwrap();
    stack_git_add_paths(stage_request(&path)).expect("trusted first");
    std::fs::write(
        path.join(".git"),
        format!("gitdir: {}\n", fwd(&second.join(".git"))),
    )
    .unwrap();
    expect_trust_required(stack_git_add_paths(stage_request(&path)));
}

#[test]
fn proxy_key_command_and_alternate_refs_keys_are_risk_reasons() {
    let rows: &[(&str, &str, &str)] = &[
        ("core.gitProxy", "proxy-cmd", "config:core.gitproxy"),
        (
            "gpg.ssh.defaultKeyCommand",
            "key-cmd",
            "config:gpg.ssh.defaultkeycommand",
        ),
        (
            "core.alternateRefsCommand",
            "refs-cmd",
            "config:core.alternaterefscommand",
        ),
    ];
    for (key, value, expected) in rows {
        let sandbox = Sandbox::new("newkeys");
        let repo = clean_repo(&sandbox, "r");
        git(&repo, &["config", key, value]);
        let found = reasons(&assess(&repo));
        assert!(found.iter().any(|r| r == expected), "{key}: {found:?}");
        let error = expect_trust_required(stack_git_add_paths(stage_request(&repo)));
        assert!(
            reasons_of(&error).iter().any(|r| r == expected),
            "{key}: {error:?}"
        );
    }
}

#[test]
fn hook_names_are_sanitized_and_bounded_in_reasons() {
    let sandbox = Sandbox::new("sanitize");
    let repo = clean_repo(&sandbox, "r");
    let marker = sandbox.0.join("m.txt");
    write_hook(&hooks_dir(&repo), "pre\u{202E}commit", &marker);
    let long_name = "a".repeat(200);
    write_hook(&hooks_dir(&repo), &long_name, &marker);

    let risk = assess(&repo);
    let hook_reasons: Vec<&String> = risk
        .reasons
        .iter()
        .filter(|r| r.starts_with("hooks:"))
        .collect();
    assert!(hook_reasons.len() >= 2, "{:?}", risk.reasons);
    for reason in &risk.reasons {
        assert!(!reason.chars().any(is_format_or_bidi), "{reason:?}");
        if let Some(name) = reason.strip_prefix("hooks:") {
            assert!(
                name.chars().count() <= 64,
                "{} chars: {reason:?}",
                name.chars().count()
            );
        }
    }
    let error = expect_trust_required(stack_git_add_paths(stage_request(&repo)));
    let joined = error.details.as_ref().unwrap()["reasons"].clone();
    assert!(
        !joined.chars().filter(|c| *c != '\n').any(is_format_or_bidi),
        "{joined:?}"
    );
    assert!(
        joined.split('\n').all(|r| r.chars().count() <= 6 + 64),
        "{joined:?}"
    );
}

// ------------------------------------------- gap G2: global core.hooksPath

use super::sec03_tests::GlobalConfigGuard;

fn global_config(sandbox: &Sandbox, text: &str) -> PathBuf {
    let path = sandbox.0.join("global.cfg");
    std::fs::write(&path, text).unwrap();
    path
}

fn hook_reasons(risk: &git_trust::RepoRisk) -> Vec<String> {
    reasons(risk)
        .into_iter()
        .filter(|r| r.starts_with("hooks:"))
        .collect()
}

#[test]
fn relative_global_hooks_path_inside_the_repo_is_assessed_and_gates_commit() {
    let sandbox = Sandbox::exclusive("g2rel");
    let _guard = GlobalConfigGuard::set(&global_config(
        &sandbox,
        "[core]\n\thooksPath = .githooks\n",
    ));
    let repo = clean_repo(&sandbox, "r");
    let marker = sandbox.0.join("m.txt");
    write_hook(&repo.join(".githooks"), "pre-commit", &marker);
    stage_change(&repo, "a.txt", "two\n");

    assert_eq!(
        hook_reasons(&assess(&repo)),
        vec!["hooks:pre-commit".to_string()]
    );
    let before = head(&repo);
    let error = expect_trust_required(stack_git_commit(commit_request(&repo, "msg")));
    assert!(reasons_of(&error).contains(&"hooks:pre-commit".to_string()));
    assert!(!marker.exists(), "hook must not run");
    assert_eq!(head(&repo), before);
}

#[test]
fn absolute_global_hooks_path_outside_the_repo_adds_no_hook_reasons() {
    let sandbox = Sandbox::exclusive("g2abs");
    let outside = sandbox.0.join("global-hooks");
    write_hook(&outside, "pre-commit", &sandbox.0.join("m.txt"));
    let _guard = GlobalConfigGuard::set(&global_config(
        &sandbox,
        &format!("[core]\n\thooksPath = {}\n", fwd(&outside)),
    ));
    let repo = clean_repo(&sandbox, "r");

    let risk = assess(&repo);
    assert_eq!(
        hook_reasons(&risk),
        Vec::<String>::new(),
        "{:?}",
        risk.reasons
    );
    assert!(risk.reasons.is_empty(), "{:?}", risk.reasons);
}

#[test]
fn relative_global_hooks_path_escaping_the_repo_adds_no_hook_reasons() {
    let sandbox = Sandbox::exclusive("g2esc");
    write_hook(
        &sandbox.0.join("shared-hooks"),
        "pre-commit",
        &sandbox.0.join("m.txt"),
    );
    let _guard = GlobalConfigGuard::set(&global_config(
        &sandbox,
        "[core]\n\thooksPath = ../shared-hooks\n",
    ));
    let repo = clean_repo(&sandbox, "r");
    assert_eq!(hook_reasons(&assess(&repo)), Vec::<String>::new());
}

#[test]
fn absolute_global_hooks_path_inside_the_repo_is_assessed_case_insensitively() {
    let sandbox = Sandbox::exclusive("g2inside");
    let repo_dir = sandbox.0.join("r");
    let inside = repo_dir.join(".githooks");
    let mut text = fwd(&inside);
    if cfg!(windows) {
        text = text.to_ascii_uppercase();
    }
    let _guard = GlobalConfigGuard::set(&global_config(
        &sandbox,
        &format!("[core]\n\thooksPath = {text}\n"),
    ));
    let repo = clean_repo(&sandbox, "r");
    write_hook(&inside, "pre-push", &sandbox.0.join("m.txt"));
    assert_eq!(
        hook_reasons(&assess(&repo)),
        vec!["hooks:pre-push".to_string()]
    );
}

#[test]
fn local_hooks_path_wins_over_a_relative_global_one() {
    let sandbox = Sandbox::exclusive("g2local");
    let _guard = GlobalConfigGuard::set(&global_config(
        &sandbox,
        "[core]\n\thooksPath = .githooks\n",
    ));
    let repo = clean_repo(&sandbox, "r");
    write_hook(
        &repo.join(".githooks"),
        "pre-commit",
        &sandbox.0.join("m.txt"),
    );
    let empty = sandbox.0.join("empty-hooks");
    std::fs::create_dir_all(&empty).unwrap();
    git(&repo, &["config", "core.hooksPath", &fwd(&empty)]);
    let found = reasons(&assess(&repo));
    assert!(
        found.contains(&"config:core.hookspath".to_string()),
        "{found:?}"
    );
    assert_eq!(
        hook_reasons(&assess(&repo)),
        Vec::<String>::new(),
        "{found:?}"
    );
}

// ------------------------------------------- gap G3: submodule git dirs

fn modules_dir(repo: &Path) -> PathBuf {
    repo.join(".git").join("modules")
}

fn module_with_hook(repo: &Path, name: &str, hook: &str, body: &str) -> PathBuf {
    let module = modules_dir(repo).join(name);
    std::fs::create_dir_all(module.join("hooks")).unwrap();
    std::fs::write(module.join("config"), "[core]\n\tbare = false\n").unwrap();
    std::fs::write(module.join("hooks").join(hook), body).unwrap();
    module
}

#[test]
fn repo_without_modules_dir_has_no_submodule_reason() {
    let sandbox = Sandbox::new("g3none");
    let repo = clean_repo(&sandbox, "r");
    assert!(assess(&repo).reasons.is_empty());
}

#[test]
fn empty_modules_dir_has_no_submodule_reason() {
    let sandbox = Sandbox::new("g3empty");
    let repo = clean_repo(&sandbox, "r");
    std::fs::create_dir_all(modules_dir(&repo)).unwrap();
    assert!(assess(&repo).reasons.is_empty());
}

#[test]
fn submodule_git_dir_hook_is_a_submodules_reason_and_gates_commit() {
    let sandbox = Sandbox::new("g3hook");
    let repo = clean_repo(&sandbox, "r");
    let marker = sandbox.0.join("m.txt");
    module_with_hook(
        &repo,
        "sub",
        "post-checkout",
        &format!("#!/bin/sh\necho ran >> \"{}\"\n", fwd(&marker)),
    );
    let found = reasons(&assess(&repo));
    assert!(found.contains(&"submodules".to_string()), "{found:?}");
    assert!(!marker.exists(), "assessment must never run a hook");
    stage_change(&repo, "a.txt", "two\n");
    let error = expect_trust_required(stack_git_commit(commit_request(&repo, "msg")));
    assert!(reasons_of(&error).contains(&"submodules".to_string()));
}

#[test]
fn submodule_hook_edit_changes_fingerprint_and_re_prompts_after_trust() {
    let sandbox = Sandbox::new("g3fp");
    let repo = clean_repo(&sandbox, "r");
    let module = module_with_hook(&repo, "sub", "post-checkout", "#!/bin/sh\nexit 0\n");
    let before = assess(&repo).fingerprint;

    let first = expect_trust_required(stack_git_add_paths(stage_request(&repo)));
    git_trust::trust_repository(&folder(&repo), &token_of(&first)).unwrap();
    stack_git_add_paths(stage_request(&repo)).expect("trusted fingerprint passes");

    std::fs::write(
        module.join("hooks").join("post-checkout"),
        "#!/bin/sh\necho swapped\n",
    )
    .unwrap();
    assert_ne!(
        before,
        assess(&repo).fingerprint,
        "hook edit must change fingerprint"
    );
    expect_trust_required(stack_git_add_paths(stage_request(&repo)));
}

#[test]
fn submodule_config_edit_changes_the_fingerprint() {
    let sandbox = Sandbox::new("g3cfg");
    let repo = clean_repo(&sandbox, "r");
    let module = module_with_hook(&repo, "sub", "post-checkout", "#!/bin/sh\nexit 0\n");
    let before = assess(&repo).fingerprint;
    std::fs::write(
        module.join("config"),
        "[core]\n\tbare = false\n\thooksPath = x\n",
    )
    .unwrap();
    assert_ne!(
        before,
        assess(&repo).fingerprint,
        "modules/**/config bytes feed the fingerprint"
    );
}

// ------------------------------------------- round 2: two trust kinds (one-shot grants)
//
// Inspectable risk (hooks, risky config, readable submodules) is remembered per
// (common dir, fingerprint). Uninspectable state (`*:too-many` from the modules walk,
// `hooks:too-many-files`, `submodules:uninspectable`) is NEVER remembered: `trust_repository`
// records a one-shot grant for (common dir, fingerprint) with a ~10 s TTL, the next
// `require_trusted` for the same pair consumes it, the following action prompts again.

const GRANT_TTL_SECS: u64 = 10;

fn write_modules(repo: &Path, count: usize) {
    for index in 0..count {
        std::fs::create_dir_all(modules_dir(repo).join(format!("m{index:02}"))).unwrap();
    }
}

/// refuse -> trust -> next action runs -> the one after is refused again.
fn assert_one_shot(repo: &Path) {
    let first = expect_trust_required(stack_git_add_paths(stage_request(repo)));
    git_trust::trust_repository(&folder(repo), &token_of(&first)).expect("trust call");
    stack_git_add_paths(stage_request(repo)).expect("one-shot grant lets the next action run");
    expect_trust_required(stack_git_add_paths(stage_request(repo)));
}

fn write_gitmodules(repo: &Path, path: &str) {
    std::fs::write(
        repo.join(".gitmodules"),
        format!("[submodule \"{path}\"]\n\tpath = {path}\n\turl = ../elsewhere.git\n"),
    )
    .unwrap();
}

#[test]
fn more_than_64_module_dirs_report_too_many_and_grant_is_one_shot() {
    let sandbox = Sandbox::new("g3many");
    let repo = clean_repo(&sandbox, "r");
    write_modules(&repo, 65);
    let found = reasons(&assess(&repo));
    assert!(
        found.contains(&"submodules:too-many".to_string()),
        "{found:?}"
    );
    assert_one_shot(&repo);
}

#[test]
fn one_shot_grant_is_not_remembered_by_a_second_trust_round_either() {
    let sandbox = Sandbox::new("g3twice");
    let repo = clean_repo(&sandbox, "r");
    write_modules(&repo, 65);
    assert_one_shot(&repo);
    // A fresh prompt/trust cycle works again (the lockout is gone), and is again single use.
    assert_one_shot(&repo);
}

#[test]
fn one_shot_grant_is_valid_within_its_ttl() {
    let sandbox = Sandbox::new("g3ttlok");
    let repo = clean_repo(&sandbox, "r");
    write_modules(&repo, 65);
    let first = expect_trust_required(stack_git_add_paths(stage_request(&repo)));
    git_trust::trust_repository(&folder(&repo), &token_of(&first)).unwrap();
    git_trust::advance_clock_for_tests(Duration::from_secs(1));
    stack_git_add_paths(stage_request(&repo)).expect("still inside the grant TTL");
}

#[test]
fn expired_one_shot_grant_is_refused_and_a_new_cycle_works() {
    let sandbox = Sandbox::new("g3ttlexp");
    let repo = clean_repo(&sandbox, "r");
    write_modules(&repo, 65);
    let first = expect_trust_required(stack_git_add_paths(stage_request(&repo)));
    git_trust::trust_repository(&folder(&repo), &token_of(&first)).unwrap();
    // Past the ~10 s grant TTL but well inside the 120 s token TTL.
    git_trust::advance_clock_for_tests(Duration::from_secs(GRANT_TTL_SECS + 5));
    let again = expect_trust_required(stack_git_add_paths(stage_request(&repo)));
    git_trust::trust_repository(&folder(&repo), &token_of(&again)).unwrap();
    stack_git_add_paths(stage_request(&repo)).expect("fresh grant");
}

#[test]
fn one_shot_grant_does_not_cover_another_repository() {
    // The grant clock is real time plus a test offset. b's refused action spawns git, which can
    // outlast the grant window under load; rewind the clock by the measured elapsed time so a's
    // grant is judged as if b's refusal were instantaneous. Assertions are unchanged.
    let sandbox = Sandbox::new("g3other");
    let a = clean_repo(&sandbox, "a");
    let b = clean_repo(&sandbox, "b");
    write_modules(&a, 65);
    write_modules(&b, 65);
    let first = expect_trust_required(stack_git_add_paths(stage_request(&a)));
    git_trust::trust_repository(&folder(&a), &token_of(&first)).unwrap();
    let granted = std::time::Instant::now();
    expect_trust_required(stack_git_add_paths(stage_request(&b)));
    git_trust::rewind_clock_for_tests(granted.elapsed());
    stack_git_add_paths(stage_request(&a)).expect("a's grant is still unspent");
}

#[test]
fn hooks_too_many_files_grant_is_one_shot() {
    let sandbox = Sandbox::new("g3hooksmany");
    let repo = clean_repo(&sandbox, "r");
    write_many_files(&hooks_dir(&repo), "h", "", 300);
    assert!(reasons(&assess(&repo)).contains(&"hooks:too-many-files".to_string()));
    assert_one_shot(&repo);
}

#[test]
fn inspectable_risk_is_still_remembered_not_one_shot() {
    let sandbox = Sandbox::new("g3remember");
    let repo = ssh_risky_repo(&sandbox, "r");
    let first = expect_trust_required(stack_git_add_paths(stage_request(&repo)));
    git_trust::trust_repository(&folder(&repo), &token_of(&first)).unwrap();
    stack_git_add_paths(stage_request(&repo)).expect("first run");
    stack_git_add_paths(stage_request(&repo)).expect("remembered trust, second run");
}

// ------------------------------------------- round 2: submodule detection beyond .git/modules

#[test]
fn gitmodules_file_alone_is_a_submodules_reason() {
    let sandbox = Sandbox::new("g3gm");
    let repo = clean_repo(&sandbox, "r");
    write_gitmodules(&repo, "sub");
    let found = reasons(&assess(&repo));
    assert_eq!(
        found,
        vec!["submodules".to_string()],
        "no modules dir, nothing on disk: {found:?}"
    );
}

#[test]
fn local_submodule_config_keys_are_a_submodules_reason() {
    let sandbox = Sandbox::new("g3key");
    let repo = clean_repo(&sandbox, "r");
    git(&repo, &["config", "submodule.sub.url", "../x.git"]);
    assert_eq!(reasons(&assess(&repo)), vec!["submodules".to_string()]);
}

#[test]
fn recursive_submodule_config_is_a_submodules_reason_unless_false() {
    for (key, value) in [
        ("submodule.recurse", "true"),
        ("push.recurseSubmodules", "on-demand"),
        ("push.recurseSubmodules", "check"),
        ("fetch.recurseSubmodules", "true"),
        ("fetch.recurseSubmodules", "on-demand"),
    ] {
        let sandbox = Sandbox::new("g3rec");
        let repo = clean_repo(&sandbox, "r");
        git(&repo, &["config", key, value]);
        assert_eq!(
            reasons(&assess(&repo)),
            vec!["submodules".to_string()],
            "{key}={value}"
        );
    }
    for (key, value) in [
        ("submodule.recurse", "false"),
        ("push.recurseSubmodules", "no"),
        ("fetch.recurseSubmodules", "false"),
    ] {
        let sandbox = Sandbox::new("g3recoff");
        let repo = clean_repo(&sandbox, "r");
        git(&repo, &["config", key, value]);
        assert!(
            assess(&repo).reasons.is_empty(),
            "{key}={value} is not a risk"
        );
    }
}

#[test]
fn embedded_legacy_submodule_git_dir_hook_is_inspected_and_edit_re_prompts() {
    let sandbox = Sandbox::new("g3embed");
    let repo = clean_repo(&sandbox, "r");
    write_gitmodules(&repo, "sub");
    let embedded = repo.join("sub").join(".git");
    std::fs::create_dir_all(embedded.join("hooks")).unwrap();
    std::fs::write(embedded.join("HEAD"), "ref: refs/heads/master\n").unwrap();
    std::fs::write(embedded.join("config"), "[core]\n\tbare = false\n").unwrap();
    std::fs::write(
        embedded.join("hooks").join("pre-push"),
        "#!/bin/sh\nexit 0\n",
    )
    .unwrap();

    let found = reasons(&assess(&repo));
    assert!(found.contains(&"submodules".to_string()), "{found:?}");
    assert!(
        !found.contains(&"submodules:uninspectable".to_string()),
        "{found:?}"
    );
    let before = assess(&repo).fingerprint;

    let first = expect_trust_required(stack_git_add_paths(stage_request(&repo)));
    git_trust::trust_repository(&folder(&repo), &token_of(&first)).unwrap();
    stack_git_add_paths(stage_request(&repo)).expect("trusted");
    stack_git_add_paths(stage_request(&repo)).expect("embedded hook is inspectable, so remembered");

    std::fs::write(
        embedded.join("hooks").join("pre-push"),
        "#!/bin/sh\necho swapped\n",
    )
    .unwrap();
    assert_ne!(before, assess(&repo).fingerprint);
    expect_trust_required(stack_git_add_paths(stage_request(&repo)));

    // Embedded config bytes feed the fingerprint too.
    let after_hook = assess(&repo).fingerprint;
    std::fs::write(embedded.join("config"), "[core]\n\thooksPath = elsewhere\n").unwrap();
    assert_ne!(after_hook, assess(&repo).fingerprint);
}

#[test]
fn submodule_gitfile_pointing_outside_the_modules_dir_is_uninspectable_one_shot() {
    let sandbox = Sandbox::new("g3gitfile");
    let repo = clean_repo(&sandbox, "r");
    write_gitmodules(&repo, "sub");
    std::fs::create_dir_all(repo.join("sub")).unwrap();
    std::fs::write(repo.join("sub").join(".git"), "gitdir: ../elsewhere\n").unwrap();
    let found = reasons(&assess(&repo));
    assert!(found.contains(&"submodules".to_string()), "{found:?}");
    assert!(
        found.contains(&"submodules:uninspectable".to_string()),
        "{found:?}"
    );
    assert_one_shot(&repo);
}

#[test]
fn unparseable_submodule_gitfile_is_uninspectable() {
    let sandbox = Sandbox::new("g3badgit");
    let repo = clean_repo(&sandbox, "r");
    write_gitmodules(&repo, "sub");
    std::fs::create_dir_all(repo.join("sub")).unwrap();
    std::fs::write(repo.join("sub").join(".git"), "this is not a gitfile\n").unwrap();
    let found = reasons(&assess(&repo));
    assert!(
        found.contains(&"submodules:uninspectable".to_string()),
        "{found:?}"
    );
}

#[test]
fn submodule_gitfile_pointing_into_the_modules_dir_is_covered_by_the_walk() {
    let sandbox = Sandbox::new("g3okgit");
    let repo = clean_repo(&sandbox, "r");
    write_gitmodules(&repo, "sub");
    let module = module_with_hook(&repo, "sub", "post-checkout", "#!/bin/sh\nexit 0\n");
    assert!(module.is_dir());
    std::fs::create_dir_all(repo.join("sub")).unwrap();
    std::fs::write(
        repo.join("sub").join(".git"),
        "gitdir: ../.git/modules/sub\n",
    )
    .unwrap();
    let found = reasons(&assess(&repo));
    assert!(found.contains(&"submodules".to_string()), "{found:?}");
    assert!(
        !found.contains(&"submodules:uninspectable".to_string()),
        "{found:?}"
    );
}

#[cfg(windows)]
struct Junction(PathBuf);

#[cfg(windows)]
impl Drop for Junction {
    fn drop(&mut self) {
        // Removes the reparse point only, never its target.
        let _ = std::fs::remove_dir(&self.0);
    }
}

#[cfg(windows)]
fn make_junction(link: &Path, target: &Path) -> Junction {
    std::fs::create_dir_all(link.parent().unwrap()).unwrap();
    let output = Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .output()
        .expect("spawn cmd");
    assert!(
        output.status.success(),
        "mklink /J failed: {}",
        String::from_utf8_lossy(&output.stdout)
    );
    Junction(link.to_path_buf())
}

#[cfg(windows)]
#[test]
fn junction_inside_the_modules_dir_is_uninspectable_never_skipped() {
    let sandbox = Sandbox::new("g3junc");
    let repo = clean_repo(&sandbox, "r");
    let outside = sandbox.0.join("outside-module");
    std::fs::create_dir_all(outside.join("hooks")).unwrap();
    std::fs::write(outside.join("config"), "[core]\n\tbare = false\n").unwrap();
    std::fs::write(
        outside.join("hooks").join("post-checkout"),
        "#!/bin/sh\nexit 0\n",
    )
    .unwrap();
    let _junction = make_junction(&modules_dir(&repo).join("jn"), &outside);
    let found = reasons(&assess(&repo));
    assert!(
        found.contains(&"submodules:uninspectable".to_string()),
        "{found:?}"
    );
    assert_one_shot(&repo);
}

// ------------------------------------------- round 2: nested modules, module hooksPath, depth

#[test]
fn nested_module_hook_edit_changes_the_fingerprint_and_re_prompts() {
    let sandbox = Sandbox::new("g3nest");
    let repo = clean_repo(&sandbox, "r");
    let outer = module_with_hook(&repo, "outer", "post-checkout", "#!/bin/sh\nexit 0\n");
    let inner = outer.join("modules").join("inner");
    std::fs::create_dir_all(inner.join("hooks")).unwrap();
    std::fs::write(inner.join("config"), "[core]\n\tbare = false\n").unwrap();
    std::fs::write(inner.join("hooks").join("pre-push"), "#!/bin/sh\nexit 0\n").unwrap();
    let before = assess(&repo).fingerprint;

    let first = expect_trust_required(stack_git_add_paths(stage_request(&repo)));
    git_trust::trust_repository(&folder(&repo), &token_of(&first)).unwrap();
    stack_git_add_paths(stage_request(&repo)).expect("trusted");

    std::fs::write(
        inner.join("hooks").join("pre-push"),
        "#!/bin/sh\necho swapped\n",
    )
    .unwrap();
    assert_ne!(
        before,
        assess(&repo).fingerprint,
        "nested module hook feeds the fingerprint"
    );
    expect_trust_required(stack_git_add_paths(stage_request(&repo)));
}

#[test]
fn nested_module_config_edit_changes_the_fingerprint() {
    let sandbox = Sandbox::new("g3nestcfg");
    let repo = clean_repo(&sandbox, "r");
    let outer = module_with_hook(&repo, "outer", "post-checkout", "#!/bin/sh\nexit 0\n");
    let inner = outer.join("modules").join("inner");
    std::fs::create_dir_all(&inner).unwrap();
    std::fs::write(inner.join("config"), "[core]\n\tbare = false\n").unwrap();
    let before = assess(&repo).fingerprint;
    std::fs::write(
        inner.join("config"),
        "[core]\n\tbare = false\n\tfsmonitor = x\n",
    )
    .unwrap();
    assert_ne!(before, assess(&repo).fingerprint);
}

#[test]
fn module_config_with_core_hooks_path_is_uninspectable_one_shot() {
    for text in [
        "[core]\n\thooksPath = ../../../hooks-elsewhere\n",
        "[core]\n\thookspath=x\n",
        "[CORE]\n\tHooksPath = x\n",
    ] {
        let sandbox = Sandbox::new("g3modhp");
        let repo = clean_repo(&sandbox, "r");
        let module = module_with_hook(&repo, "sub", "post-checkout", "#!/bin/sh\nexit 0\n");
        std::fs::write(module.join("config"), text).unwrap();
        let found = reasons(&assess(&repo));
        assert!(
            found.contains(&"submodules:uninspectable".to_string()),
            "{text:?}: {found:?}"
        );
        assert_one_shot(&repo);
    }
}

#[test]
fn module_named_with_more_than_four_components_is_too_many() {
    let sandbox = Sandbox::new("g3deep");
    let repo = clean_repo(&sandbox, "r");
    let deep = modules_dir(&repo)
        .join("a")
        .join("b")
        .join("c")
        .join("d")
        .join("e");
    std::fs::create_dir_all(&deep).unwrap();
    std::fs::write(deep.join("config"), "[core]\n\tbare = false\n").unwrap();
    let found = reasons(&assess(&repo));
    assert!(
        found.contains(&"submodules:too-many".to_string()),
        "{found:?}"
    );
}

#[test]
fn module_named_with_exactly_four_components_is_inspected() {
    let sandbox = Sandbox::new("g3four");
    let repo = clean_repo(&sandbox, "r");
    let deep = modules_dir(&repo).join("a").join("b").join("c").join("d");
    std::fs::create_dir_all(&deep).unwrap();
    std::fs::write(deep.join("config"), "[core]\n\tbare = false\n").unwrap();
    assert_eq!(reasons(&assess(&repo)), vec!["submodules".to_string()]);
}

// ------------------------------------------- round 2: global core.hooksPath hardening

#[cfg(windows)]
#[test]
fn relative_global_hooks_path_is_scanned_even_when_the_repo_shipped_dir_is_a_junction_outside() {
    let sandbox = Sandbox::exclusive("g2junc");
    let _guard = GlobalConfigGuard::set(&global_config(
        &sandbox,
        "[core]\n\thooksPath = .githooks\n",
    ));
    let repo = clean_repo(&sandbox, "r");
    let outside = sandbox.0.join("outside-hooks");
    write_hook(&outside, "pre-commit", &sandbox.0.join("m.txt"));
    let _junction = make_junction(&repo.join(".githooks"), &outside);
    assert_eq!(
        hook_reasons(&assess(&repo)),
        vec!["hooks:pre-commit".to_string()]
    );
}

#[cfg(windows)]
#[test]
fn absolute_global_hooks_path_lexically_inside_is_scanned_even_if_it_resolves_outside() {
    let sandbox = Sandbox::exclusive("g2abslex");
    let repo_dir = sandbox.0.join("r");
    let _guard = GlobalConfigGuard::set(&global_config(
        &sandbox,
        &format!(
            "[core]\n\thooksPath = {}\n",
            fwd(&repo_dir.join(".githooks"))
        ),
    ));
    let repo = clean_repo(&sandbox, "r");
    let outside = sandbox.0.join("outside-hooks");
    write_hook(&outside, "pre-commit", &sandbox.0.join("m.txt"));
    let _junction = make_junction(&repo.join(".githooks"), &outside);
    assert_eq!(
        hook_reasons(&assess(&repo)),
        vec!["hooks:pre-commit".to_string()]
    );
}

#[cfg(windows)]
#[test]
fn absolute_global_hooks_path_that_canonically_resolves_inside_is_scanned() {
    let sandbox = Sandbox::exclusive("g2abscanon");
    let repo = clean_repo(&sandbox, "r");
    write_hook(
        &repo.join(".githooks"),
        "pre-push",
        &sandbox.0.join("m.txt"),
    );
    let alias = sandbox.0.join("alias-hooks");
    let _junction = make_junction(&alias, &repo.join(".githooks"));
    let _guard = GlobalConfigGuard::set(&global_config(
        &sandbox,
        &format!("[core]\n\thooksPath = {}\n", fwd(&alias)),
    ));
    assert_eq!(
        hook_reasons(&assess(&repo)),
        vec!["hooks:pre-push".to_string()]
    );
}

// ------------------------------------------- round 2: one total assessment budget
//
// Assumed budget constants (production): 4096 directory entries and 64 MiB of read bytes for the
// WHOLE assessment (hooks dir + every module). Every `read_dir` entry counts, `.sample` included.
// No test-only budget override seam exists, so the byte budget is not exercised.

#[test]
fn thousands_of_sample_entries_exhaust_the_entry_budget_and_report_too_many_files() {
    let sandbox = Sandbox::new("g3budget");
    let repo = clean_repo(&sandbox, "r");
    write_many_files(&hooks_dir(&repo), "s", ".sample", 4100);
    let found = reasons(&assess(&repo));
    assert!(
        found.contains(&"hooks:too-many-files".to_string()),
        "{found:?}"
    );
    assert_one_shot(&repo);
}

#[test]
fn entry_budget_is_shared_across_modules_not_per_module() {
    let sandbox = Sandbox::new("g3sharedbudget");
    let repo = clean_repo(&sandbox, "r");
    for name in ["one", "two"] {
        let module = module_with_hook(&repo, name, "post-checkout", "#!/bin/sh\nexit 0\n");
        // 2100 entries each: under 4096 alone, over it together.
        write_many_files(&module.join("hooks"), "s", ".sample", 2100);
    }
    let found = reasons(&assess(&repo));
    assert!(
        found.contains(&"submodules:too-many".to_string()),
        "{found:?}"
    );
    assert_one_shot(&repo);
}

// ------------------------------------------- round 2b: one gate decision per user action
//
// An uninspectable-repo grant is single use, so an action that spawns several gated git commands
// must consume it once and carry that decision through its follow-on spawns.
// Audit (git_status.rs): only `stack_git_delete_branch` gates more than once per action:
// explicit `require_trusted` (~1339), `worktree remove` (~1262), force-fallback `worktree prune`
// (~1311) and `branch -d/-D` (~1372). Even without `remove_worktree` it gates twice (explicit
// check + branch delete). add/commit/unstage/revert/stash(push|apply|pop|drop)/switch/create-branch/
// fetch/pull/push each spawn exactly one gated command.

fn delete_request(repo: &Path, branch: &str, linked: Option<&Path>) -> StackGitBranchRequest {
    let mut request = branch_request(repo, branch);
    if let Some(linked) = linked {
        request.remove_worktree = Some(true);
        request.worktree_path = Some(linked.to_string_lossy().into_owned());
    }
    request
}

#[test]
fn delete_branch_in_an_uninspectable_repo_completes_on_one_grant_then_re_prompts() {
    let sandbox = Sandbox::new("g3delplain");
    let repo = clean_repo(&sandbox, "r");
    git(&repo, &["branch", "topic"]);
    write_modules(&repo, 65);

    let first = expect_trust_required(stack_git_delete_branch(delete_request(
        &repo, "topic", None,
    )));
    git_trust::trust_repository(&folder(&repo), &token_of(&first)).unwrap();
    stack_git_delete_branch(delete_request(&repo, "topic", None))
        .expect("one grant covers the whole delete action");
    assert!(!git(&repo, &["branch", "--list", "topic"]).contains("topic"));
    expect_trust_required(stack_git_add_paths(stage_request(&repo)));
}

#[test]
fn delete_branch_with_worktree_removal_completes_on_one_grant_then_re_prompts() {
    let sandbox = Sandbox::new("g3delwt");
    let repo = clean_repo(&sandbox, "r");
    let linked = sandbox.0.join("linked");
    git(&repo, &["worktree", "add", "-b", "side", &fwd(&linked)]);
    write_modules(&repo, 65);

    let first = expect_trust_required(stack_git_delete_branch(delete_request(
        &repo,
        "side",
        Some(&linked),
    )));
    assert!(linked.exists(), "refusal must not remove the worktree");
    git_trust::trust_repository(&folder(&repo), &token_of(&first)).unwrap();
    let outcome = stack_git_delete_branch(delete_request(&repo, "side", Some(&linked)));
    assert!(
        outcome.is_ok(),
        "one grant covers worktree remove and branch delete: {outcome:?}"
    );
    assert!(!linked.exists(), "worktree removed");
    assert!(
        !git(&repo, &["branch", "--list", "side"]).contains("side"),
        "branch deleted"
    );
    expect_trust_required(stack_git_add_paths(stage_request(&repo)));
}

#[test]
fn delete_branch_with_worktree_in_a_gitfile_uninspectable_repo_never_ends_half_done() {
    let sandbox = Sandbox::new("g3delwtgf");
    let repo = clean_repo(&sandbox, "r");
    let linked = sandbox.0.join("linked");
    git(&repo, &["worktree", "add", "-b", "side", &fwd(&linked)]);
    write_gitmodules(&repo, "sub");
    std::fs::create_dir_all(repo.join("sub")).unwrap();
    std::fs::write(repo.join("sub").join(".git"), "gitdir: ../elsewhere\n").unwrap();

    let first = expect_trust_required(stack_git_delete_branch(delete_request(
        &repo,
        "side",
        Some(&linked),
    )));
    git_trust::trust_repository(&folder(&repo), &token_of(&first)).unwrap();
    let outcome = stack_git_delete_branch(delete_request(&repo, "side", Some(&linked)));
    let worktree_gone = !linked.exists();
    let branch_gone = !git(&repo, &["branch", "--list", "side"]).contains("side");
    assert_eq!(
        worktree_gone, branch_gone,
        "no half-done delete: {outcome:?}"
    );
    assert!(
        outcome.is_ok() && worktree_gone && branch_gone,
        "{outcome:?}"
    );
    expect_trust_required(stack_git_add_paths(stage_request(&repo)));
}

// ------------------------------------------- round 3: BOM/odd configs, gitlinks, commondir, cloud, gate binding
//
// Production target: module and embedded configs are read through a Read-mode
// `git config -z --file <dir>/config --list` (include.path is not followed, so it shows up as a
// key), so anything git itself parses is judged the way git parses it.

/// Writes `bytes` as the config of a fresh module git dir (hook present so the walk finds it).
fn module_with_config_bytes(repo: &Path, bytes: &[u8]) -> PathBuf {
    let module = module_with_hook(repo, "sub", "post-checkout", "#!/bin/sh\nexit 0\n");
    std::fs::write(module.join("config"), bytes).unwrap();
    module
}

/// `.gitmodules` entry plus an embedded legacy `sub/.git/` directory with a hook.
fn embedded_sub(repo: &Path) -> PathBuf {
    write_gitmodules(repo, "sub");
    let embedded = repo.join("sub").join(".git");
    std::fs::create_dir_all(embedded.join("hooks")).unwrap();
    std::fs::write(embedded.join("HEAD"), "ref: refs/heads/master\n").unwrap();
    std::fs::write(embedded.join("config"), "[core]\n\tbare = false\n").unwrap();
    std::fs::write(
        embedded.join("hooks").join("pre-push"),
        "#!/bin/sh\nexit 0\n",
    )
    .unwrap();
    embedded
}

fn assert_uninspectable(repo: &Path, what: &str) {
    let found = reasons(&assess(repo));
    assert!(
        found.contains(&"submodules".to_string()),
        "{what}: {found:?}"
    );
    assert!(
        found.contains(&"submodules:uninspectable".to_string()),
        "{what}: {found:?}"
    );
}

/// Configs that redirect hooks or pull in more config, in spellings git parses but a naive
/// line scanner can miss (leading UTF-8 BOM) or that stress the parser (CRLF, no spaces,
/// boolean key, mixed case).
fn redirecting_configs() -> Vec<(&'static str, Vec<u8>)> {
    vec![
        (
            "bom core.hooksPath",
            b"\xEF\xBB\xBF[core]\n\thooksPath = elsewhere\n".to_vec(),
        ),
        (
            "bom include.path",
            b"\xEF\xBB\xBF[include]\n\tpath = x\n".to_vec(),
        ),
        (
            "bom includeIf",
            b"\xEF\xBB\xBF[includeIf \"gitdir:/\"]\n\tpath = x\n".to_vec(),
        ),
        (
            "bom crlf core.hookspath no spaces",
            b"\xEF\xBB\xBF[core]\r\nhooksPath=x\r\n".to_vec(),
        ),
        ("crlf core.hooksPath", b"[core]\r\nhooksPath=x\r\n".to_vec()),
        ("crlf include", b"[Include]\r\n\tpath=x\r\n".to_vec()),
        ("boolean hooksPath key", b"[core]\n\tHOOKSPATH\n".to_vec()),
    ]
}

#[test]
fn module_config_with_bom_crlf_or_odd_spelling_redirect_is_uninspectable_one_shot() {
    for (what, bytes) in redirecting_configs() {
        let sandbox = Sandbox::new("r3modbom");
        let repo = clean_repo(&sandbox, "r");
        module_with_config_bytes(&repo, &bytes);
        assert_uninspectable(&repo, what);
        assert_one_shot(&repo);
    }
}

#[test]
fn embedded_git_dir_config_with_bom_crlf_or_odd_spelling_redirect_is_uninspectable_one_shot() {
    for (what, bytes) in redirecting_configs() {
        let sandbox = Sandbox::new("r3embbom");
        let repo = clean_repo(&sandbox, "r");
        let embedded = embedded_sub(&repo);
        std::fs::write(embedded.join("config"), &bytes).unwrap();
        assert_uninspectable(&repo, what);
        assert_one_shot(&repo);
    }
}

#[test]
fn bom_prefixed_benign_module_config_is_not_uninspectable() {
    let sandbox = Sandbox::new("r3bomok");
    let repo = clean_repo(&sandbox, "r");
    module_with_config_bytes(&repo, b"\xEF\xBB\xBF[core]\n\tbare = false\n");
    assert_eq!(reasons(&assess(&repo)), vec!["submodules".to_string()]);
}

// ---- gitlinks from the index (no work-tree .gitmodules)

fn add_gitlink(repo: &Path, path: &str) {
    let sha = head(repo);
    git(
        repo,
        &[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("160000,{sha},{path}"),
        ],
    );
}

#[test]
fn index_gitlink_with_gitfile_outside_modules_is_uninspectable_without_gitmodules() {
    let sandbox = Sandbox::new("r3gl");
    let repo = clean_repo(&sandbox, "r");
    add_gitlink(&repo, "sub");
    git(&repo, &["config", "submodule.recurse", "true"]);
    assert!(!repo.join(".gitmodules").exists());
    std::fs::create_dir_all(repo.join("sub")).unwrap();
    std::fs::write(repo.join("sub").join(".git"), "gitdir: ../elsewhere\n").unwrap();
    assert_uninspectable(&repo, "gitlink + outside gitfile");
    assert_one_shot(&repo);
}

#[test]
fn index_gitlink_with_embedded_git_dir_is_inspected_and_hook_edit_re_prompts() {
    let sandbox = Sandbox::new("r3glemb");
    let repo = clean_repo(&sandbox, "r");
    add_gitlink(&repo, "sub");
    git(&repo, &["config", "submodule.recurse", "true"]);
    let embedded = repo.join("sub").join(".git");
    std::fs::create_dir_all(embedded.join("hooks")).unwrap();
    std::fs::write(embedded.join("HEAD"), "ref: refs/heads/master\n").unwrap();
    std::fs::write(embedded.join("config"), "[core]\n\tbare = false\n").unwrap();
    let hook = embedded.join("hooks").join("pre-push");
    std::fs::write(&hook, "#!/bin/sh\nexit 0\n").unwrap();
    assert!(!repo.join(".gitmodules").exists());

    let found = reasons(&assess(&repo));
    assert!(found.contains(&"submodules".to_string()), "{found:?}");
    assert!(
        !found.contains(&"submodules:uninspectable".to_string()),
        "{found:?}"
    );
    let before = assess(&repo).fingerprint;

    let first = expect_trust_required(stack_git_add_paths(stage_request(&repo)));
    git_trust::trust_repository(&folder(&repo), &token_of(&first)).unwrap();
    stack_git_add_paths(stage_request(&repo)).expect("trusted");
    stack_git_add_paths(stage_request(&repo)).expect("inspectable, so remembered");

    std::fs::write(&hook, "#!/bin/sh\necho swapped\n").unwrap();
    assert_ne!(
        before,
        assess(&repo).fingerprint,
        "gitlink-discovered embedded hook feeds the fingerprint"
    );
    expect_trust_required(stack_git_add_paths(stage_request(&repo)));
}

// ---- embedded git dir holding nested modules

#[test]
fn embedded_git_dir_nested_module_hook_edit_changes_fingerprint_and_re_prompts() {
    let sandbox = Sandbox::new("r3embnest");
    let repo = clean_repo(&sandbox, "r");
    let embedded = embedded_sub(&repo);
    let inner = embedded.join("modules").join("inner");
    std::fs::create_dir_all(inner.join("hooks")).unwrap();
    std::fs::write(inner.join("config"), "[core]\n\tbare = false\n").unwrap();
    let hook = inner.join("hooks").join("post-checkout");
    std::fs::write(&hook, "#!/bin/sh\nexit 0\n").unwrap();
    let before = assess(&repo).fingerprint;
    assert!(
        !reasons(&assess(&repo)).contains(&"submodules:uninspectable".to_string()),
        "plain nested module is inspectable"
    );

    let first = expect_trust_required(stack_git_add_paths(stage_request(&repo)));
    git_trust::trust_repository(&folder(&repo), &token_of(&first)).unwrap();
    stack_git_add_paths(stage_request(&repo)).expect("trusted");

    std::fs::write(&hook, "#!/bin/sh\necho swapped\n").unwrap();
    assert_ne!(
        before,
        assess(&repo).fingerprint,
        "sub/.git/modules/inner hook feeds the fingerprint"
    );
    expect_trust_required(stack_git_add_paths(stage_request(&repo)));
}

// ---- commondir redirection

#[test]
fn module_git_dir_with_commondir_file_is_uninspectable_one_shot() {
    let sandbox = Sandbox::new("r3modcd");
    let repo = clean_repo(&sandbox, "r");
    let module = module_with_hook(&repo, "sub", "post-checkout", "#!/bin/sh\nexit 0\n");
    std::fs::write(module.join("commondir"), "../../..\n").unwrap();
    assert_uninspectable(&repo, "module commondir");
    assert_one_shot(&repo);
}

#[test]
fn embedded_git_dir_with_commondir_file_is_uninspectable_one_shot() {
    let sandbox = Sandbox::new("r3embcd");
    let repo = clean_repo(&sandbox, "r");
    let embedded = embedded_sub(&repo);
    std::fs::write(embedded.join("commondir"), "../../.git\n").unwrap();
    assert_uninspectable(&repo, "embedded commondir");
    assert_one_shot(&repo);
}

#[test]
fn nested_module_with_commondir_file_is_uninspectable() {
    let sandbox = Sandbox::new("r3nestcd");
    let repo = clean_repo(&sandbox, "r");
    let outer = module_with_hook(&repo, "outer", "post-checkout", "#!/bin/sh\nexit 0\n");
    let inner = outer.join("modules").join("inner");
    std::fs::create_dir_all(&inner).unwrap();
    std::fs::write(inner.join("config"), "[core]\n\tbare = false\n").unwrap();
    std::fs::write(inner.join("commondir"), "../../../..\n").unwrap();
    assert_uninspectable(&repo, "nested commondir");
}

// ---- cloud-files placeholders are ordinary, junctions are not

#[cfg(windows)]
struct TreeCleanup(PathBuf);

#[cfg(windows)]
impl Drop for TreeCleanup {
    fn drop(&mut self) {
        crate::stack_popup::reparse_test_support::remove_tree(&self.0);
    }
}

#[cfg(windows)]
#[test]
fn unreadable_cloud_placeholder_module_config_is_uninspectable_one_shot() {
    use crate::stack_popup::reparse_test_support::{fixture_or_skip, set_reparse_tag, TAG_CLOUD};
    let sandbox = Sandbox::new("r3cloudcfg");
    let _cleanup = TreeCleanup(sandbox.0.clone());
    let repo = clean_repo(&sandbox, "r");
    let module = module_with_hook(&repo, "sub", "post-checkout", "#!/bin/sh\nexit 0\n");
    if fixture_or_skip(
        "cloud-tagged module config",
        set_reparse_tag(&module.join("config"), TAG_CLOUD),
    )
    .is_none()
    {
        return;
    }
    // Git cannot read the placeholder's content, so the config verdict is unknown: fail closed.
    assert_uninspectable(&repo, "unreadable cloud config");
    assert_one_shot(&repo);
}

#[cfg(windows)]
#[test]
fn cloud_placeholder_module_hook_file_is_not_uninspectable() {
    use crate::stack_popup::reparse_test_support::{fixture_or_skip, set_reparse_tag, TAG_CLOUD};
    let sandbox = Sandbox::new("r3cloudhook");
    let _cleanup = TreeCleanup(sandbox.0.clone());
    let repo = clean_repo(&sandbox, "r");
    let module = module_with_hook(&repo, "sub", "post-checkout", "#!/bin/sh\nexit 0\n");
    if fixture_or_skip(
        "cloud-tagged module hook",
        set_reparse_tag(&module.join("hooks").join("post-checkout"), TAG_CLOUD),
    )
    .is_none()
    {
        return;
    }
    assert_eq!(reasons(&assess(&repo)), vec!["submodules".to_string()]);
}

#[cfg(windows)]
#[test]
fn cloud_placeholder_module_directory_is_not_uninspectable() {
    use crate::stack_popup::reparse_test_support::{fixture_or_skip, set_reparse_tag, TAG_CLOUD};
    let sandbox = Sandbox::new("r3clouddir");
    let _cleanup = TreeCleanup(sandbox.0.clone());
    let repo = clean_repo(&sandbox, "r");
    let module = module_with_hook(&repo, "sub", "post-checkout", "#!/bin/sh\nexit 0\n");
    if fixture_or_skip(
        "cloud-tagged module dir",
        set_reparse_tag(&module, TAG_CLOUD),
    )
    .is_none()
    {
        return;
    }
    let found = reasons(&assess(&repo));
    assert!(
        !found.contains(&"submodules:uninspectable".to_string()),
        "{found:?}"
    );
}

#[cfg(windows)]
#[test]
fn junction_module_config_directory_stays_uninspectable() {
    let sandbox = Sandbox::new("r3junchooks");
    let repo = clean_repo(&sandbox, "r");
    let module = module_with_hook(&repo, "sub", "post-checkout", "#!/bin/sh\nexit 0\n");
    let outside = sandbox.0.join("outside-hooks");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::remove_dir_all(module.join("hooks")).unwrap();
    let _junction = make_junction(&module.join("hooks"), &outside);
    assert_uninspectable(&repo, "junctioned hooks dir");
}

// ---- GateDecision is bound to the repository it was issued for

fn staged_names(repo: &Path) -> String {
    git(repo, &["diff", "--cached", "--name-only"])
}

#[test]
fn gate_decision_issued_for_repo_a_is_not_honored_for_risky_untrusted_repo_b() {
    let sandbox = Sandbox::new("r3bind");
    let a = clean_repo(&sandbox, "a");
    let b = ssh_risky_repo(&sandbox, "b");
    let decision = git_trust::require_trusted(&a).expect("clean repo A passes the gate");
    std::fs::write(b.join("a.txt"), "two\n").unwrap();

    let outcome = run_git_ipc_authorized(&b, &["add", "a.txt"], &decision).map(|_| ());
    expect_trust_required(outcome);
    assert!(
        staged_names(&b).trim().is_empty(),
        "B must not be mutated with A's decision"
    );
}

#[test]
fn gate_decision_of_a_trusted_risky_repo_is_not_honored_for_another_risky_repo() {
    let sandbox = Sandbox::new("r3bind2");
    let a = ssh_risky_repo(&sandbox, "a");
    let b = ssh_risky_repo(&sandbox, "b");
    let first = expect_trust_required(git_trust::require_trusted(&a));
    git_trust::trust_repository(&folder(&a), &token_of(&first)).unwrap();
    let decision = git_trust::require_trusted(&a).expect("A trusted");
    std::fs::write(b.join("a.txt"), "two\n").unwrap();

    let outcome = run_git_ipc_authorized(&b, &["add", "a.txt"], &decision).map(|_| ());
    expect_trust_required(outcome);
    assert!(staged_names(&b).trim().is_empty());
}

#[test]
fn gate_decision_is_still_honored_for_the_repository_it_was_issued_for() {
    let sandbox = Sandbox::new("r3bindok");
    let repo = clean_repo(&sandbox, "r");
    write_modules(&repo, 65);
    let first = expect_trust_required(git_trust::require_trusted(&repo));
    git_trust::trust_repository(&folder(&repo), &token_of(&first)).unwrap();
    let decision = git_trust::require_trusted(&repo).expect("one-shot grant consumed");
    std::fs::write(repo.join("a.txt"), "two\n").unwrap();

    run_git_ipc_authorized(&repo, &["add", "a.txt"], &decision)
        .map(|_| ())
        .expect("same-repo decision carries the follow-on spawn without a second grant");
    assert_eq!(staged_names(&repo).trim(), "a.txt");
    expect_trust_required(stack_git_add_paths(stage_request(&repo)));
}

// ------------------------------------------- round 4: real submodule, index parser, verdict cache

fn real_submodule_repo(sandbox: &Sandbox) -> PathBuf {
    let source = clean_repo(sandbox, "src");
    let repo = clean_repo(sandbox, "r");
    git(
        &repo,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            &fwd(&source),
            "sub",
        ],
    );
    repo
}

fn assert_remembered_submodules_only(repo: &Path, what: &str) {
    assert_eq!(
        reasons(&assess(repo)),
        vec!["submodules".to_string()],
        "{what}: a real submodule is plain `submodules`, never uninspectable/too-many"
    );
    let first = expect_trust_required(stack_git_add_paths(stage_request(repo)));
    git_trust::trust_repository(&folder(repo), &token_of(&first)).unwrap();
    stack_git_add_paths(stage_request(repo)).expect("trusted");
    stack_git_add_paths(stage_request(repo)).expect("remembered, second action passes");
}

#[test]
fn real_git_submodule_add_is_inspectable_remembered_and_hook_edit_re_prompts() {
    let sandbox = Sandbox::new("r4real");
    let repo = real_submodule_repo(&sandbox);
    assert!(repo.join("sub").join(".git").is_file(), "gitfile submodule");
    let module = modules_dir(&repo).join("sub");
    assert!(module.join("config").is_file());
    assert_remembered_submodules_only(&repo, "after submodule add");

    std::fs::create_dir_all(module.join("hooks")).unwrap();
    std::fs::write(
        module.join("hooks").join("pre-push"),
        "#!/bin/sh\necho swapped\n",
    )
    .unwrap();
    expect_trust_required(stack_git_add_paths(stage_request(&repo)));
}

#[test]
fn real_git_submodule_after_deinit_is_still_inspectable_and_remembered() {
    let sandbox = Sandbox::new("r4deinit");
    let repo = real_submodule_repo(&sandbox);
    git(&repo, &["submodule", "deinit", "-f", "sub"]);
    assert!(
        modules_dir(&repo).join("sub").is_dir(),
        "module git dir stays"
    );
    assert_remembered_submodules_only(&repo, "after deinit");
}

// ---- index gitlink record parser (pure). Seam: `git_trust::parse_index_gitlinks(&[u8])
// -> Result<Vec<String>, String>` over the raw `git ls-files -s -z` bytes.

#[cfg(not(any()))]
mod index_parser {
    use super::git_trust::parse_index_gitlinks;

    fn record(mode: &str, path: &str) -> Vec<u8> {
        format!("{mode} 0123456789abcdef0123456789abcdef01234567 0\t{path}\0").into_bytes()
    }

    #[test]
    fn only_gitlink_records_are_returned() {
        let mut bytes = record("100644", "a.txt");
        bytes.extend(record("160000", "sub"));
        bytes.extend(record("100755", "run.sh"));
        bytes.extend(record("160000", "dir/inner sub"));
        bytes.extend(record("120000", "link"));
        assert_eq!(
            parse_index_gitlinks(&bytes).unwrap(),
            vec!["sub".to_string(), "dir/inner sub".to_string()]
        );
    }

    #[test]
    fn empty_input_has_no_gitlinks() {
        assert_eq!(parse_index_gitlinks(b"").unwrap(), Vec::<String>::new());
    }

    #[test]
    fn record_without_tab_is_an_error() {
        let mut bytes = record("100644", "a.txt");
        bytes.extend(b"160000 0123456789abcdef0123456789abcdef01234567 0 sub\0");
        assert!(parse_index_gitlinks(&bytes).is_err());
    }

    #[test]
    fn non_utf8_gitlink_path_is_an_error() {
        let mut bytes = b"160000 0123456789abcdef0123456789abcdef01234567 0\t".to_vec();
        bytes.extend([0xff, 0xfe, b'x', 0]);
        assert!(parse_index_gitlinks(&bytes).is_err());
    }

    #[test]
    fn gitlink_after_more_than_8_mib_of_other_records_is_found() {
        let mut bytes = Vec::new();
        let mut index = 0usize;
        while bytes.len() < 9 * 1024 * 1024 {
            bytes.extend(record("100644", &format!("dir/file-{index:07}.txt")));
            index += 1;
        }
        bytes.extend(record("160000", "late/sub"));
        assert!(bytes.len() > 8 * 1024 * 1024);
        assert_eq!(
            parse_index_gitlinks(&bytes).unwrap(),
            vec!["late/sub".to_string()]
        );
    }
}

// ---- config verdict cache. Seam: `git_trust::config_redirect_spawns_for_tests() -> usize`,
// a THREAD-LOCAL count of Read-mode `git config --file <module>/config` verdict spawns made by
// the calling thread (assessment is synchronous). Verdicts are cached by config content hash.

#[cfg(not(any()))]
#[test]
fn unchanged_module_configs_are_not_re_spawned_and_an_edited_one_is_still_detected() {
    let sandbox = Sandbox::new("r4cache");
    let repo = clean_repo(&sandbox, "r");
    let mut modules = Vec::new();
    for index in 0..5 {
        modules.push(module_with_hook(
            &repo,
            &format!("m{index}"),
            "post-checkout",
            "#!/bin/sh\nexit 0\n",
        ));
        // Distinct content per module so a content-keyed cache has several entries.
        std::fs::write(
            modules[index].join("config"),
            format!("[core]\n\tbare = false\n\tfilemode = {}\n", index % 2 == 0),
        )
        .unwrap();
    }
    let before = git_trust::config_redirect_spawns_for_tests();
    let first = assess(&repo);
    let after_first = git_trust::config_redirect_spawns_for_tests();
    assert!(
        after_first > before,
        "first assessment must evaluate the configs"
    );

    let second = assess(&repo);
    assert_eq!(
        git_trust::config_redirect_spawns_for_tests(),
        after_first,
        "unchanged configs are served from the verdict cache"
    );
    assert_eq!(first.fingerprint, second.fingerprint);

    std::fs::write(
        modules[2].join("config"),
        "[core]\n\tbare = false\n\thooksPath = elsewhere\n",
    )
    .unwrap();
    let third = assess(&repo);
    assert!(
        reasons(&third).contains(&"submodules:uninspectable".to_string()),
        "edited config is re-evaluated (cache is keyed by content hash)"
    );
    assert_eq!(
        git_trust::config_redirect_spawns_for_tests(),
        after_first + 1,
        "only the edited config is re-spawned"
    );
}

// ------------------------------------------- round 5: files larger than the 4 MiB read cap
//
// Production target: git judges exactly the bytes that were hashed (config piped over stdin to
// `git config -z --file - --list`); any read that hit the 4 MiB cap, or whose metadata length
// exceeds the bytes read, is uninspectable and never cached. Content past the cap must never be
// invisible to the fingerprint or to the process-wide verdict cache.

const READ_CAP: usize = 4 * 1024 * 1024;
const HOOKS_PATH_TAIL: &str = "[core]\n\thooksPath = elsewhere\n";

/// Benign git config padding (comment lines) strictly longer than the read cap.
fn benign_padding() -> Vec<u8> {
    let line = "# padding padding padding padding padding padding padding padding padding\n";
    let mut out = String::with_capacity(READ_CAP + 8192);
    while out.len() < READ_CAP + 4096 {
        out.push_str(line);
    }
    out.into_bytes()
}

fn padded_with_tail(tail: &str) -> Vec<u8> {
    let mut bytes = benign_padding();
    bytes.extend_from_slice(tail.as_bytes());
    bytes
}

#[test]
fn r5_module_config_over_4mib_with_hooks_path_past_the_cap_is_uninspectable_one_shot() {
    let sandbox = Sandbox::new("r5big");
    let repo = clean_repo(&sandbox, "r");
    module_with_config_bytes(&repo, &padded_with_tail(HOOKS_PATH_TAIL));
    assert_uninspectable(&repo, "hooksPath beyond 4 MiB");
    assert_one_shot(&repo);
}

#[test]
fn r5_cached_benign_verdict_for_a_4mib_prefix_is_not_inherited_by_a_longer_config() {
    let sandbox = Sandbox::new("r5cache");
    let first = clean_repo(&sandbox, "a");
    module_with_config_bytes(&first, &benign_padding());
    // Whatever the verdict for the padding-only file, it must not poison the next repo.
    let _ = assess(&first);

    let second = clean_repo(&sandbox, "b");
    module_with_config_bytes(&second, &padded_with_tail(HOOKS_PATH_TAIL));
    assert_uninspectable(&second, "same 4 MiB prefix + hooksPath tail");
    assert_one_shot(&second);
}

#[test]
fn r5_remembered_trust_lapses_when_module_config_grows_past_the_cap_with_hooks_path() {
    let sandbox = Sandbox::new("r5lapse");
    let repo = clean_repo(&sandbox, "r");
    let module = module_with_config_bytes(&repo, b"[core]\n\tbare = false\n");
    let before = assess(&repo);
    assert_eq!(reasons(&before), vec!["submodules".to_string()]);

    let first = expect_trust_required(stack_git_add_paths(stage_request(&repo)));
    git_trust::trust_repository(&folder(&repo), &token_of(&first)).unwrap();
    stack_git_add_paths(stage_request(&repo)).expect("remembered");
    stack_git_add_paths(stage_request(&repo)).expect("still remembered");

    std::fs::write(module.join("config"), padded_with_tail(HOOKS_PATH_TAIL)).unwrap();
    let after = assess(&repo);
    assert_ne!(before.fingerprint, after.fingerprint);
    assert!(
        reasons(&after).contains(&"submodules:uninspectable".to_string()),
        "{:?}",
        reasons(&after)
    );
    expect_trust_required(stack_git_add_paths(stage_request(&repo)));
}

#[test]
fn r5_hook_file_over_4mib_is_uninspectable_one_shot() {
    let sandbox = Sandbox::new("r5hook");
    let repo = clean_repo(&sandbox, "r");
    let mut body = b"#!/bin/sh\n".to_vec();
    body.extend_from_slice(&benign_padding());
    body.extend_from_slice(b"exit 0\n");
    std::fs::create_dir_all(hooks_dir(&repo)).unwrap();
    std::fs::write(hooks_dir(&repo).join("pre-commit"), body).unwrap();
    let found = reasons(&assess(&repo));
    assert!(
        found.contains(&"hooks:too-many-files".to_string()),
        "{found:?}"
    );
    assert_one_shot(&repo);
}

#[test]
fn r5_benign_module_config_within_the_cap_stays_inspectable_and_remembered() {
    let sandbox = Sandbox::new("r5ok");
    let repo = clean_repo(&sandbox, "r");
    module_with_config_bytes(&repo, b"[core]\n\tbare = false\n");
    assert_eq!(reasons(&assess(&repo)), vec!["submodules".to_string()]);
    let first = expect_trust_required(stack_git_add_paths(stage_request(&repo)));
    git_trust::trust_repository(&folder(&repo), &token_of(&first)).unwrap();
    stack_git_add_paths(stage_request(&repo)).expect("first run");
    stack_git_add_paths(stage_request(&repo)).expect("remembered, not one-shot");
}

// ---------------------------------------------------------------------------------------
// Round 6: module configs piped through `git config -z --file - --list` must not deadlock
// the process runner (stdin written before stdout drains started).
// ---------------------------------------------------------------------------------------

/// ~1.5 MiB of distinct benign `key = value` entries, strictly under the 4 MiB cap.
fn r6_distinct_benign_config() -> Vec<u8> {
    let mut out = String::new();
    let mut n = 0usize;
    while out.len() < 3 * 512 * 1024 {
        out.push_str(&format!("[s]\n\tk{n} = v{n}\n"));
        n += 1;
    }
    assert!(out.len() < READ_CAP, "fixture must stay under the cap");
    out.into_bytes()
}

fn r6_assess_bounded(repo: &Path) -> git_trust::RepoRisk {
    let repo = repo.to_path_buf();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(assess(&repo));
    });
    rx.recv_timeout(Duration::from_secs(90))
        .expect("deadlock: assessment hung on a large module config")
}

#[test]
fn r6_large_benign_module_config_assesses_without_deadlock_as_submodules_only() {
    let sandbox = Sandbox::new("r6big");
    let repo = clean_repo(&sandbox, "r");
    module_with_config_bytes(&repo, &r6_distinct_benign_config());
    let risk = r6_assess_bounded(&repo);
    assert_eq!(reasons(&risk), vec!["submodules".to_string()]);
}

#[test]
fn r6_large_module_config_with_trailing_hooks_path_is_uninspectable_without_deadlock() {
    let sandbox = Sandbox::new("r6hook");
    let repo = clean_repo(&sandbox, "r");
    let mut bytes = r6_distinct_benign_config();
    bytes.extend_from_slice(HOOKS_PATH_TAIL.as_bytes());
    assert!(bytes.len() < READ_CAP);
    module_with_config_bytes(&repo, &bytes);
    let found = reasons(&r6_assess_bounded(&repo));
    assert!(
        found.contains(&"submodules:uninspectable".to_string()),
        "{found:?}"
    );
}
