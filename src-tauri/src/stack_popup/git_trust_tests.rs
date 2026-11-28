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
use super::*;
use crate::ipc::error::{IpcError, IpcErrorCode};
use crate::stack_popup::git_trust::{self, DriveKind};
use std::fmt::Debug;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};

struct Sandbox(PathBuf);

impl Sandbox {
    fn new(tag: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "jasonshell-sec03trust-{tag}-{}-{nanos}",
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
