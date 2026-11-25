//! Tier 3 item 4 verification tests: the real `Governor` shared by the CLI, user-set hotkeys and voice.
//!
//! Wire in `main.rs`: `#[cfg(test)] #[path = "governor_tier3_tests.rs"] mod governor_tier3_tests;`
//! The Governor is the one place that decides authorize -> gate -> execute -> audit for every invoker, so these tests drive
//! it directly with a fake executor, an injected clock and a recording audit sink (no Tauri, no OS).

use crate::shell_action::{
    ActionFailure, ActionOutput, AutomationPolicy, FailureCode, GateDenial, Governed, Governor,
    Invoker, MutationGate, ShellAction, ShellActionKind, ShellExecutor, MUTATION_RATE_LIMIT,
    MUTATION_RATE_WINDOW,
};
use crate::shell_lifecycle::single_instance::{encode_frame, Reply, ReplyStatus, MAX_FRAME};
use std::cell::Cell;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const OFF: AutomationPolicy = AutomationPolicy {
    allow_mutations: false,
    allow_voice_mutations: false,
};
const ON: AutomationPolicy = AutomationPolicy {
    allow_mutations: true,
    allow_voice_mutations: true,
};

struct Exec<'g> {
    gate: &'g MutationGate,
    clock: &'g Mutex<Instant>,
    /// What a second mutation sees while this one is running.
    nested: Mutex<Vec<Result<(), GateDenial>>>,
    fail_with: Mutex<Option<FailureCode>>,
    ran: Mutex<Vec<ShellActionKind>>,
    probe: bool,
}

impl ShellExecutor for Exec<'_> {
    fn execute(&self, action: &ShellAction) -> Result<ActionOutput, ActionFailure> {
        self.ran.lock().unwrap().push(action.kind);
        let now = *self.clock.lock().unwrap();
        for invoker in [Invoker::Cli, Invoker::Voice, Invoker::Hotkey]
            .into_iter()
            .filter(|_| self.probe)
        {
            let result = self.gate.admit(invoker, now).map(drop);
            self.nested.lock().unwrap().push(result);
        }
        match *self.fail_with.lock().unwrap() {
            Some(code) => Err(ActionFailure::new(code, "failed")),
            None => Ok(ActionOutput::message("ok")),
        }
    }
}

struct Rig {
    gate: MutationGate,
    clock: Mutex<Instant>,
    policy: Mutex<AutomationPolicy>,
    policy_reads: Cell<usize>,
    audit: Mutex<Vec<String>>,
    fail_with: Mutex<Option<FailureCode>>,
    probe: Cell<bool>,
}

impl Rig {
    fn new(policy: AutomationPolicy) -> Self {
        Self {
            gate: MutationGate::new(MUTATION_RATE_LIMIT, MUTATION_RATE_WINDOW),
            clock: Mutex::new(Instant::now()),
            policy: Mutex::new(policy),
            policy_reads: Cell::new(0),
            audit: Mutex::new(Vec::new()),
            fail_with: Mutex::new(None),
            probe: Cell::new(true),
        }
    }
    fn advance(&self, by: Duration) {
        *self.clock.lock().unwrap() += by;
    }
    fn run(
        &self,
        invoker: Invoker,
        kind: ShellActionKind,
        target: Option<&str>,
        flag: bool,
    ) -> (Governed, Exec<'_>) {
        let exec = Exec {
            gate: &self.gate,
            clock: &self.clock,
            nested: Mutex::new(Vec::new()),
            fail_with: Mutex::new(*self.fail_with.lock().unwrap()),
            ran: Mutex::new(Vec::new()),
            probe: self.probe.get(),
        };
        let policy = || {
            self.policy_reads.set(self.policy_reads.get() + 1);
            *self.policy.lock().unwrap()
        };
        let now = || *self.clock.lock().unwrap();
        let audit = |line: &str| self.audit.lock().unwrap().push(line.to_string());
        let governor = Governor {
            executor: &exec,
            policy: &policy,
            gate: &self.gate,
            now: &now,
            audit: &audit,
        };
        let action = ShellAction::new(kind, target).expect("valid test action");
        let outcome = governor.run(invoker, &action, flag);
        (outcome, exec)
    }
    fn lines(&self) -> Vec<String> {
        self.audit.lock().unwrap().clone()
    }
}

fn kind_name(governed: &Governed) -> String {
    match governed {
        Governed::Denied(denial) => format!("denied:{}", denial.code()),
        Governed::Gated(gate) => format!("gated:{}", gate.code()),
        Governed::Executed(Ok(_)) => "ok".into(),
        Governed::Executed(Err(failure)) => format!("failed:{}", failure.code.code()),
    }
}

const MUTE: (ShellActionKind, Option<&str>) = (ShellActionKind::SetMute, Some("toggle"));

// ---------------------------------------------------------------- per-request policy reads

#[test]
fn the_policy_is_read_on_every_run_for_every_invoker() {
    let rig = Rig::new(OFF);
    for (round, invoker) in [Invoker::Cli, Invoker::Voice, Invoker::Hotkey, Invoker::Cli]
        .into_iter()
        .enumerate()
    {
        rig.advance(MUTATION_RATE_WINDOW + Duration::from_secs(1));
        let before = rig.policy_reads.get();
        rig.run(invoker, MUTE.0, MUTE.1, true);
        assert_eq!(
            rig.policy_reads.get(),
            before + 1,
            "round {round}: one fresh read per run"
        );
    }
}

#[test]
fn flipping_the_setting_changes_the_very_next_decision() {
    let rig = Rig::new(OFF);
    assert_eq!(
        kind_name(&rig.run(Invoker::Cli, MUTE.0, MUTE.1, true).0),
        "denied:mutationsDisabled"
    );
    *rig.policy.lock().unwrap() = AutomationPolicy {
        allow_mutations: true,
        allow_voice_mutations: false,
    };
    assert_eq!(
        kind_name(&rig.run(Invoker::Cli, MUTE.0, MUTE.1, true).0),
        "ok"
    );
    assert_eq!(
        kind_name(&rig.run(Invoker::Voice, MUTE.0, MUTE.1, false).0),
        "denied:voiceMutationsDisabled",
        "the CLI switch must not unlock voice"
    );
    *rig.policy.lock().unwrap() = OFF;
    rig.advance(MUTATION_RATE_WINDOW + Duration::from_secs(1));
    assert_eq!(
        kind_name(&rig.run(Invoker::Cli, MUTE.0, MUTE.1, true).0),
        "denied:mutationsDisabled"
    );
}

#[test]
fn a_hotkey_needs_no_setting_and_the_read_only_and_unbindable_kinds_never_run_from_one() {
    let rig = Rig::new(OFF);
    assert_eq!(
        kind_name(&rig.run(Invoker::Hotkey, MUTE.0, MUTE.1, false).0),
        "ok"
    );
    for kind in [
        ShellActionKind::Status,
        ShellActionKind::ListQuickCommands,
        ShellActionKind::ListThemes,
        ShellActionKind::Providers,
        ShellActionKind::ToggleSpeech,
    ] {
        let (outcome, exec) = rig.run(Invoker::Hotkey, kind, None, false);
        assert_eq!(
            kind_name(&outcome),
            "denied:notAllowedForInvoker",
            "{kind:?}"
        );
        assert!(
            exec.ran.lock().unwrap().is_empty(),
            "{kind:?} must not reach the executor"
        );
    }
}

// ---------------------------------------------------------------- serialization through the real gate

#[test]
fn while_one_mutation_runs_every_other_invoker_sees_busy() {
    let rig = Rig::new(ON);
    let (outcome, exec) = rig.run(Invoker::Cli, MUTE.0, MUTE.1, true);
    assert_eq!(kind_name(&outcome), "ok");
    let nested = exec.nested.lock().unwrap();
    assert_eq!(nested.len(), 3);
    for result in nested.iter() {
        assert_eq!(result.as_ref().err(), Some(&GateDenial::Busy));
    }
    // And the permit is free again afterwards.
    drop(nested);
    rig.advance(MUTATION_RATE_WINDOW + Duration::from_secs(1));
    assert_eq!(
        kind_name(&rig.run(Invoker::Hotkey, MUTE.0, MUTE.1, false).0),
        "ok"
    );
}

#[test]
fn navigation_and_read_only_runs_do_not_take_the_mutation_slot() {
    let rig = Rig::new(OFF);
    let (outcome, exec) = rig.run(Invoker::Cli, ShellActionKind::ShowSearch, None, true);
    assert_eq!(kind_name(&outcome), "ok");
    assert!(
        exec.nested
            .lock()
            .unwrap()
            .iter()
            .all(|result| result.is_ok()),
        "a UI action must not hold the mutation permit"
    );
}

#[test]
fn a_failed_mutation_releases_the_slot_and_is_audited_as_failed() {
    let rig = Rig::new(ON);
    *rig.fail_with.lock().unwrap() = Some(FailureCode::Unavailable);
    for _ in 0..3 {
        assert_eq!(
            kind_name(&rig.run(Invoker::Cli, MUTE.0, MUTE.1, true).0),
            "failed:unavailable"
        );
        rig.advance(Duration::from_secs(3));
    }
    assert!(
        rig.lines()
            .iter()
            .all(|line| line.contains("failed:unavailable")),
        "{:?}",
        rig.lines()
    );
}

// ---------------------------------------------------------------- rate limit through the real Governor

#[test]
fn cli_and_voice_share_five_per_ten_seconds_and_a_hotkey_is_never_throttled() {
    let rig = Rig::new(ON);
    for _ in 0..3 {
        assert_eq!(
            kind_name(&rig.run(Invoker::Cli, MUTE.0, MUTE.1, true).0),
            "ok"
        );
    }
    for _ in 0..2 {
        assert_eq!(
            kind_name(&rig.run(Invoker::Voice, MUTE.0, MUTE.1, false).0),
            "ok"
        );
    }
    assert_eq!(
        kind_name(&rig.run(Invoker::Cli, MUTE.0, MUTE.1, true).0),
        "gated:rateLimited"
    );
    assert_eq!(
        kind_name(&rig.run(Invoker::Voice, MUTE.0, MUTE.1, false).0),
        "gated:rateLimited"
    );
    for _ in 0..30 {
        assert_eq!(
            kind_name(&rig.run(Invoker::Hotkey, MUTE.0, MUTE.1, false).0),
            "ok"
        );
    }
    rig.advance(MUTATION_RATE_WINDOW + Duration::from_millis(1));
    assert_eq!(
        kind_name(&rig.run(Invoker::Cli, MUTE.0, MUTE.1, true).0),
        "ok"
    );
}

#[test]
fn denied_requests_never_spend_the_limit_and_navigation_is_unthrottled() {
    let rig = Rig::new(OFF);
    rig.probe.set(false);
    for _ in 0..60 {
        assert_eq!(
            kind_name(&rig.run(Invoker::Cli, MUTE.0, MUTE.1, true).0),
            "denied:mutationsDisabled"
        );
        assert_eq!(
            kind_name(&rig.run(Invoker::Cli, MUTE.0, MUTE.1, false).0),
            "denied:flagMissing"
        );
    }
    for _ in 0..60 {
        assert_eq!(
            kind_name(
                &rig.run(Invoker::Cli, ShellActionKind::ShowSettings, None, true)
                    .0
            ),
            "ok"
        );
    }
    *rig.policy.lock().unwrap() = ON;
    for _ in 0..5 {
        assert_eq!(
            kind_name(&rig.run(Invoker::Cli, MUTE.0, MUTE.1, true).0),
            "ok"
        );
    }
}

// ---------------------------------------------------------------- audit content

#[test]
fn audit_lines_for_every_outcome_carry_invoker_verb_and_outcome_only() {
    let rig = Rig::new(OFF);
    rig.run(
        Invoker::Cli,
        ShellActionKind::RunQuickCommand,
        Some("payroll-secret"),
        true,
    ); // denied
    *rig.policy.lock().unwrap() = ON;
    rig.run(
        Invoker::Cli,
        ShellActionKind::RunQuickCommand,
        Some("payroll-secret"),
        true,
    ); // accepted
    rig.run(
        Invoker::Cli,
        ShellActionKind::RunQuickCommand,
        Some("payroll-secret"),
        true,
    ); // second in the window: still within the limit
    rig.advance(MUTATION_RATE_WINDOW + Duration::from_secs(1));
    rig.run(
        Invoker::Voice,
        ShellActionKind::SetTheme,
        Some("custom:private-theme"),
        false,
    );
    rig.run(
        Invoker::Hotkey,
        ShellActionKind::OpenStack,
        Some(r"C:\Users\me\private-folder"),
        false,
    );
    let lines = rig.lines();
    assert_eq!(lines.len(), 5, "{lines:?}");
    assert!(
        lines[0].contains("invoker=cli")
            && lines[0].contains("verb=runQuickCommand")
            && lines[0].contains("rejected:mutationsDisabled"),
        "{}",
        lines[0]
    );
    assert!(lines[1].contains("accepted"), "{}", lines[1]);
    assert!(
        lines[3].contains("invoker=voice") && lines[3].contains("verb=setTheme"),
        "{}",
        lines[3]
    );
    assert!(
        lines[4].contains("invoker=hotkey") && lines[4].contains("verb=openStack"),
        "{}",
        lines[4]
    );
    for line in &lines {
        for secret in ["payroll-secret", "private-theme", "private-folder", "Users"] {
            assert!(!line.contains(secret), "{line}");
        }
        assert!(!line.contains('\n'));
    }
}

#[test]
fn a_rate_limited_or_busy_attempt_is_audited_as_a_rejection_with_its_code() {
    let rig = Rig::new(ON);
    for _ in 0..5 {
        rig.run(Invoker::Cli, MUTE.0, MUTE.1, true);
    }
    rig.run(Invoker::Cli, MUTE.0, MUTE.1, true);
    let lines = rig.lines();
    assert_eq!(lines.len(), 6);
    assert!(lines[5].contains("rejected:rateLimited"), "{}", lines[5]);
    assert_eq!(
        lines
            .iter()
            .filter(|line| line.contains("accepted"))
            .count(),
        5
    );
}

#[test]
fn read_only_and_ui_runs_are_not_audited_even_when_denied() {
    let rig = Rig::new(OFF);
    for kind in [
        ShellActionKind::Status,
        ShellActionKind::ShowSearch,
        ShellActionKind::ListThemes,
    ] {
        rig.run(Invoker::Cli, kind, None, true);
        rig.run(Invoker::Cli, kind, None, false);
    }
    assert!(rig.lines().is_empty(), "{:?}", rig.lines());
}

#[test]
fn a_voice_mutation_is_denied_and_audited_even_if_the_matcher_let_it_through() {
    let rig = Rig::new(AutomationPolicy {
        allow_mutations: true,
        allow_voice_mutations: false,
    });
    let (outcome, exec) = rig.run(
        Invoker::Voice,
        ShellActionKind::SetVolume,
        Some("10"),
        false,
    );
    assert_eq!(kind_name(&outcome), "denied:voiceMutationsDisabled");
    assert!(exec.ran.lock().unwrap().is_empty());
    assert!(
        rig.lines()[0].contains("invoker=voice")
            && rig.lines()[0].contains("voiceMutationsDisabled")
    );
    // Dictation start and a path are not voice-reachable even with every switch on.
    *rig.policy.lock().unwrap() = ON;
    for (kind, target) in [
        (ShellActionKind::ToggleSpeech, None),
        (ShellActionKind::OpenStack, Some(r"C:\Users")),
        (ShellActionKind::ToggleVoiceCommand, None),
    ] {
        let (outcome, _) = rig.run(Invoker::Voice, kind, target, false);
        assert_eq!(
            kind_name(&outcome),
            "denied:notAllowedForInvoker",
            "{kind:?}"
        );
    }
}

// ---------------------------------------------------------------- pipe reply caps

fn reply_with(message: &str, data: serde_json::Value) -> Reply {
    Reply::new(ReplyStatus::Accepted, message)
        .with_code("ok")
        .with_data(data)
}

#[test]
fn the_largest_list_reply_the_executor_may_build_still_fits_one_pipe_frame() {
    // shell_executor keeps list data under 10_000 bytes; the sanitized message cap is 2000 chars.
    let rows: Vec<_> = (0..60)
        .map(|index| serde_json::json!({"id": format!("{index:0>64}"), "label": "L".repeat(40)}))
        .collect();
    let mut data = serde_json::Value::Array(rows);
    while data.to_string().len() > 10_000 {
        data.as_array_mut().unwrap().pop();
    }
    let message = "m".repeat(2000);
    assert!(encode_frame(&reply_with(&message, data)).is_ok());
}

#[test]
fn an_oversize_reply_cannot_be_framed_so_executors_must_stay_bounded() {
    let oversize = reply_with("ok", serde_json::json!("x".repeat(MAX_FRAME)));
    assert!(encode_frame(&oversize).is_err());
}

#[test]
fn rejection_messages_are_capped_at_300_characters_for_hostile_input() {
    let huge = "x".repeat(50_000);
    let argv = vec![
        "--allow-local-automation".to_string(),
        "quick-command".to_string(),
        "run".to_string(),
        huge.clone(),
    ];
    let rig = Rig::new(ON);
    let policy = || *rig.policy.lock().unwrap();
    let now = Instant::now;
    let audit = |_: &str| {};
    let exec = Exec {
        gate: &rig.gate,
        clock: &rig.clock,
        nested: Mutex::new(Vec::new()),
        fail_with: Mutex::new(None),
        ran: Mutex::new(Vec::new()),
        probe: false,
    };
    let env = Governor {
        executor: &exec,
        policy: &policy,
        gate: &rig.gate,
        now: &now,
        audit: &audit,
    };
    let reply = crate::shell_lifecycle::forward::handle_cli_argv(&env, argv);
    assert_eq!(reply.status, ReplyStatus::Rejected);
    assert!(reply.message.chars().count() <= 300);
    assert!(!reply.message.contains(&huge));
    assert!(encode_frame(&reply).is_ok());
    assert!(exec.ran.lock().unwrap().is_empty());
}
