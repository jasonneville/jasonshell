//! Tier 3 item 5 (release pipeline): behaviour contract for the installer's "ask the running shell to exit" protocol.
//!
//! The NSIS hooks (`NSIS_HOOK_PREINSTALL` / `NSIS_HOOK_PREUNINSTALL`) run the installed image as
//! `jason-shell.exe --internal-installer-exit-request [--confirmed]` BEFORE the stock template's
//! "app is running, kill it" step. That helper asks the running shell to leave through the existing graceful exit
//! (3 s deadline, restore lanes, cleanup lanes) over the single-instance named pipe, then waits a bounded time for
//! every `jason-shell.exe` of the current user (shell, watchdog, helper processes) to be gone. It NEVER kills.
//!
//! Pure logic lives in `src-tauri/src/installer_exit.rs` (no tauri, no Win32; included here with `#[path]`). The
//! Win32 pieces (pipe client, process enumeration, client-image check) are thin adapters implementing
//! `Environment` / filling `ServerContext` and are covered by the manual/leader smoke, not here.
//!
//! RED state: `src/installer_exit.rs` does not exist yet, so this file fails to compile.
//!
//! # Seam contract (`pub(crate)` visibility)
//!
//! ```ignore
//! pub(crate) const FLAG: &str = "--internal-installer-exit-request";
//! pub(crate) const CONFIRMED_FLAG: &str = "--confirmed";
//! pub(crate) const WAIT_BUDGET: Duration = Duration::from_secs(15);   // total bounded wait for processes to vanish
//! pub(crate) const POLL_INTERVAL: Duration = Duration::from_millis(100);
//! pub(crate) const EXIT_CLEAR: i32 = 0;              // nothing of ours is running any more: installer may continue
//! pub(crate) const EXIT_INVALID_ARGS: i32 = 2;
//! pub(crate) const EXIT_NEEDS_CONFIRMATION: i32 = 10; // probe only: a shell is running, user must confirm
//! pub(crate) const EXIT_REFUSED: i32 = 11;           // shell refused/failed the request; nothing was killed
//! pub(crate) const EXIT_TIMED_OUT: i32 = 12;         // processes still present after WAIT_BUDGET; nothing was killed
//! #[derive(Clone, Copy, Debug, PartialEq, Eq)] pub(crate) enum Mode { Probe, Confirmed }
//! #[derive(Debug, PartialEq, Eq)] pub(crate) struct ArgsError;
//! pub(crate) fn is_invocation(args: &[String]) -> bool;               // any arg == FLAG (must never fall into shell startup)
//! pub(crate) fn parse_args(args: &[String]) -> Result<Mode, ArgsError>; // exact shapes only
//! #[derive(Clone, Copy, Debug, PartialEq, Eq)] pub(crate) enum ShellState { NotRunning, Running }
//! #[derive(Clone, Copy, Debug, PartialEq, Eq)] pub(crate) enum PipeAnswer { Accepted, Exiting, Rejected, Error, Unreachable }
//! pub(crate) trait Environment {                    // deliberately has NO kill/terminate capability
//!     fn probe_shell(&mut self) -> ShellState;      // existing benign empty-argv forward: Accepted => Running
//!     fn request_exit(&mut self) -> PipeAnswer;     // sends wire_argv() over the pipe
//!     fn image_still_running(&mut self) -> bool;    // any jason-shell.exe of this user from this install path
//!     fn sleep(&mut self, duration: Duration);
//! }
//! pub(crate) fn run(mode: Mode, env: &mut dyn Environment) -> i32;   // returns the helper's process exit code
//! // Server side (inside the running shell, behind the pipe handler):
//! pub(crate) fn wire_argv() -> Vec<String>;                          // [FLAG, CONFIRMED_FLAG]
//! pub(crate) fn is_wire_request(argv: &[String]) -> bool;            // argv[0] == FLAG
//! #[derive(Clone, Copy, Debug)] pub(crate) struct ServerContext { pub exit_in_progress: bool, pub client_is_same_image: Option<bool> }
//! #[derive(Debug, PartialEq, Eq)] pub(crate) enum RejectReason { BadShape, NotConfirmed, ClientUnknown, ForeignClient }
//! #[derive(Debug, PartialEq, Eq)] pub(crate) enum ServerDecision { BeginGracefulExit, AlreadyExiting, Reject(RejectReason) }
//! pub(crate) fn decide_server(argv: &[String], ctx: &ServerContext) -> ServerDecision;
//! ```
//!
//! Server check order: shape (`BadShape`), confirmation flag (`NotConfirmed`), client identity (`ClientUnknown`
//! when `None`, `ForeignClient` when `Some(false)`), and only then `AlreadyExiting` / `BeginGracefulExit`. A foreign
//! client is rejected even while the shell is already exiting.
#![allow(dead_code)]

#[path = "../src/installer_exit.rs"]
mod installer_exit;

use installer_exit::*;
use std::time::Duration;

fn args(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| value.to_string()).collect()
}

#[derive(Debug, PartialEq, Eq)]
enum Call {
    Probe,
    Request,
    Poll,
}

/// Virtual-time environment: `sleep` advances a counter, `image_still_running` is true until `vanish_after`
/// of virtual time has elapsed (`None` = never).
struct Fake {
    shell: ShellState,
    answer: PipeAnswer,
    vanish_after: Option<Duration>,
    slept: Duration,
    calls: Vec<Call>,
}

impl Fake {
    fn new(shell: ShellState, answer: PipeAnswer, vanish_after: Option<Duration>) -> Self {
        Self {
            shell,
            answer,
            vanish_after,
            slept: Duration::ZERO,
            calls: Vec::new(),
        }
    }
    fn requests(&self) -> usize {
        self.calls
            .iter()
            .filter(|call| **call == Call::Request)
            .count()
    }
}

impl Environment for Fake {
    fn probe_shell(&mut self) -> ShellState {
        self.calls.push(Call::Probe);
        self.shell
    }
    fn request_exit(&mut self) -> PipeAnswer {
        self.calls.push(Call::Request);
        self.answer
    }
    fn image_still_running(&mut self) -> bool {
        self.calls.push(Call::Poll);
        match self.vanish_after {
            Some(after) => self.slept < after,
            None => true,
        }
    }
    fn sleep(&mut self, duration: Duration) {
        self.slept += duration;
    }
}

// ------------------------------------------------------------------- args

#[test]
fn wire_constants_are_the_documented_ones() {
    assert_eq!(FLAG, "--internal-installer-exit-request");
    assert_eq!(CONFIRMED_FLAG, "--confirmed");
    assert_eq!(
        (
            EXIT_CLEAR,
            EXIT_INVALID_ARGS,
            EXIT_NEEDS_CONFIRMATION,
            EXIT_REFUSED,
            EXIT_TIMED_OUT
        ),
        (0, 2, 10, 11, 12)
    );
    assert_eq!(wire_argv(), args(&[FLAG, CONFIRMED_FLAG]));
}

#[test]
fn only_the_two_exact_argument_shapes_parse() {
    assert_eq!(parse_args(&args(&[FLAG])), Ok(Mode::Probe));
    assert_eq!(
        parse_args(&args(&[FLAG, CONFIRMED_FLAG])),
        Ok(Mode::Confirmed)
    );
    for bad in [
        args(&[]),
        args(&[CONFIRMED_FLAG]),
        args(&[CONFIRMED_FLAG, FLAG]),
        args(&[FLAG, "--confirmed=true"]),
        args(&[FLAG, CONFIRMED_FLAG, CONFIRMED_FLAG]),
        args(&[FLAG, "--allow-local-automation"]),
        args(&[FLAG, "search"]),
        args(&["--allow-local-automation", FLAG]),
        args(&[FLAG, FLAG]),
        args(&[FLAG, ""]),
    ] {
        assert_eq!(parse_args(&bad), Err(ArgsError), "{bad:?}");
    }
}

#[test]
fn any_mention_of_the_flag_is_an_invocation_so_a_malformed_one_never_starts_the_shell() {
    assert!(is_invocation(&args(&[FLAG])));
    assert!(is_invocation(&args(&["x", FLAG, "y"])));
    assert!(is_invocation(&args(&[FLAG, "garbage"])));
    assert!(!is_invocation(&args(&[])));
    assert!(!is_invocation(&args(&["--internal-shell-watchdog"])));
    assert!(
        !is_invocation(&args(&["--internal-installer-exit-request-extra"])),
        "exact flag only"
    );
}

// -------------------------------------------------------------- helper: probe

#[test]
fn probe_with_no_shell_and_no_processes_is_clear_without_sleeping() {
    let mut env = Fake::new(
        ShellState::NotRunning,
        PipeAnswer::Accepted,
        Some(Duration::ZERO),
    );
    assert_eq!(run(Mode::Probe, &mut env), EXIT_CLEAR);
    assert_eq!(env.requests(), 0);
    assert_eq!(env.slept, Duration::ZERO);
}

#[test]
fn probe_with_a_running_shell_asks_for_confirmation_and_never_sends_the_exit_request() {
    let mut env = Fake::new(ShellState::Running, PipeAnswer::Accepted, None);
    assert_eq!(run(Mode::Probe, &mut env), EXIT_NEEDS_CONFIRMATION);
    assert_eq!(env.requests(), 0, "probing must not end anything");
    assert_eq!(
        env.slept,
        Duration::ZERO,
        "no waiting when the answer is 'ask the user'"
    );
}

#[test]
fn probe_waits_for_a_lingering_watchdog_after_the_shell_is_gone() {
    // The watchdog outlives the shell to restore the taskbar; the stock template would kill it mid-restore.
    let mut env = Fake::new(
        ShellState::NotRunning,
        PipeAnswer::Accepted,
        Some(Duration::from_millis(5500)),
    );
    assert_eq!(run(Mode::Probe, &mut env), EXIT_CLEAR);
    assert!(
        env.slept >= Duration::from_millis(5500),
        "waited until the process was gone"
    );
    assert!(
        env.slept < Duration::from_millis(5500) + POLL_INTERVAL * 2,
        "and not meaningfully longer"
    );
    assert_eq!(env.requests(), 0);
}

// ----------------------------------------------------------- helper: confirmed

#[test]
fn confirmed_request_is_sent_exactly_once_then_waits_for_the_processes_to_vanish() {
    for answer in [PipeAnswer::Accepted, PipeAnswer::Exiting] {
        let mut env = Fake::new(
            ShellState::Running,
            answer,
            Some(Duration::from_millis(3200)),
        );
        assert_eq!(run(Mode::Confirmed, &mut env), EXIT_CLEAR, "{answer:?}");
        assert_eq!(env.requests(), 1, "{answer:?}: one request only");
        assert!(env.slept >= Duration::from_millis(3200), "{answer:?}");
        let request_at = env
            .calls
            .iter()
            .position(|call| *call == Call::Request)
            .unwrap();
        assert!(
            env.calls[..request_at].contains(&Call::Probe),
            "the shell was probed before the request"
        );
    }
}

#[test]
fn confirmed_with_no_shell_running_sends_nothing() {
    let mut env = Fake::new(
        ShellState::NotRunning,
        PipeAnswer::Accepted,
        Some(Duration::ZERO),
    );
    assert_eq!(run(Mode::Confirmed, &mut env), EXIT_CLEAR);
    assert_eq!(env.requests(), 0);
}

#[test]
fn a_shell_that_refuses_or_fails_the_request_is_reported_and_nothing_is_waited_for_or_killed() {
    for answer in [PipeAnswer::Rejected, PipeAnswer::Error] {
        let mut env = Fake::new(ShellState::Running, answer, None);
        assert_eq!(run(Mode::Confirmed, &mut env), EXIT_REFUSED, "{answer:?}");
        assert_eq!(env.requests(), 1);
        assert_eq!(
            env.slept,
            Duration::ZERO,
            "{answer:?}: no waiting on a refusal"
        );
    }
}

#[test]
fn a_shell_that_vanished_between_probe_and_request_is_treated_as_not_running() {
    let mut env = Fake::new(
        ShellState::Running,
        PipeAnswer::Unreachable,
        Some(Duration::from_millis(300)),
    );
    assert_eq!(run(Mode::Confirmed, &mut env), EXIT_CLEAR);
    assert!(env.slept >= Duration::from_millis(300));
}

#[test]
fn the_wait_is_bounded_and_ends_in_a_refusal_to_continue_never_a_kill() {
    let mut env = Fake::new(ShellState::Running, PipeAnswer::Accepted, None);
    assert_eq!(run(Mode::Confirmed, &mut env), EXIT_TIMED_OUT);
    assert_eq!(env.slept, WAIT_BUDGET, "sleeps exactly the budget, no more");
    assert_eq!(env.requests(), 1, "no re-request while waiting");

    let mut probe = Fake::new(ShellState::NotRunning, PipeAnswer::Accepted, None);
    assert_eq!(
        run(Mode::Probe, &mut probe),
        EXIT_TIMED_OUT,
        "a stuck helper process also blocks the installer instead of being killed"
    );
    assert_eq!(probe.slept, WAIT_BUDGET);
}

#[test]
fn the_budget_covers_the_graceful_deadline_plus_watchdog_restore() {
    // 3 s hard exit deadline + up to ~5.5 s of watchdog restore attempts + slack must fit in the budget.
    assert!(WAIT_BUDGET >= Duration::from_secs(10), "{WAIT_BUDGET:?}");
    assert!(
        WAIT_BUDGET <= Duration::from_secs(30),
        "an installer must not hang for long"
    );
    assert!(
        POLL_INTERVAL >= Duration::from_millis(50) && POLL_INTERVAL <= Duration::from_millis(250)
    );
}

// -------------------------------------------------------------------- server

fn ctx(exit_in_progress: bool, client: Option<bool>) -> ServerContext {
    ServerContext {
        exit_in_progress,
        client_is_same_image: client,
    }
}

#[test]
fn server_accepts_exactly_the_confirmed_verb_from_the_same_image() {
    assert_eq!(
        decide_server(&wire_argv(), &ctx(false, Some(true))),
        ServerDecision::BeginGracefulExit
    );
    assert!(is_wire_request(&wire_argv()));
    assert!(!is_wire_request(&args(&["search"])));
    assert!(!is_wire_request(&args(&[])));
}

#[test]
fn server_reports_already_exiting_without_starting_a_second_exit() {
    assert_eq!(
        decide_server(&wire_argv(), &ctx(true, Some(true))),
        ServerDecision::AlreadyExiting
    );
}

#[test]
fn server_rejects_every_other_shape_and_an_unconfirmed_request() {
    assert_eq!(
        decide_server(&args(&[FLAG]), &ctx(false, Some(true))),
        ServerDecision::Reject(RejectReason::NotConfirmed)
    );
    for bad in [
        args(&[]),
        args(&[CONFIRMED_FLAG, FLAG]),
        args(&[FLAG, CONFIRMED_FLAG, "extra"]),
        args(&[FLAG, "--allow-local-automation"]),
        args(&["--allow-local-automation", FLAG, CONFIRMED_FLAG]),
        args(&[FLAG, "--confirmed=1"]),
    ] {
        assert_eq!(
            decide_server(&bad, &ctx(false, Some(true))),
            ServerDecision::Reject(RejectReason::BadShape),
            "{bad:?}"
        );
    }
}

#[test]
fn server_fails_closed_on_unknown_or_foreign_clients_even_while_exiting() {
    assert_eq!(
        decide_server(&wire_argv(), &ctx(false, None)),
        ServerDecision::Reject(RejectReason::ClientUnknown)
    );
    assert_eq!(
        decide_server(&wire_argv(), &ctx(false, Some(false))),
        ServerDecision::Reject(RejectReason::ForeignClient)
    );
    assert_eq!(
        decide_server(&wire_argv(), &ctx(true, Some(false))),
        ServerDecision::Reject(RejectReason::ForeignClient)
    );
    assert_eq!(
        decide_server(&wire_argv(), &ctx(true, None)),
        ServerDecision::Reject(RejectReason::ClientUnknown)
    );
}

#[test]
fn the_probe_forward_is_not_the_exit_verb() {
    // The probe reuses the existing benign empty-argv forward ("already running"); it must never be mistaken for
    // an exit request by the server.
    assert!(!is_wire_request(&[]));
    assert_eq!(
        decide_server(&[], &ctx(false, Some(true))),
        ServerDecision::Reject(RejectReason::BadShape)
    );
}
