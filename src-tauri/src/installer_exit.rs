//! "Ask the running shell to exit" protocol used by the NSIS installer hooks.
//!
//! The hooks (`windows/installer-hooks.nsh`) run the INSTALLED image as
//! `jason-shell.exe --internal-installer-exit-request [--confirmed]` before the stock template's "app is running, kill it"
//! step. The helper asks the running shell to leave through the existing graceful exit (restore lanes, cleanup lanes,
//! 3 s deadline) over the single-instance pipe, then waits a bounded time for every `jason-shell.exe` of the user (shell,
//! crash watchdog, helper processes, any location: the stock kill step matches by name) to be gone. Failing to list or
//! inspect processes counts as "still present". It never kills anything: the [`Environment`]
//! trait has no kill or terminate capability. Anything but exit code 0 makes the installer abort.
//!
//! This module is pure (std only; `tests/installer_exit_request.rs` includes it with `#[path]`). The Win32 adapters
//! live in `shell_lifecycle/installer_helper.rs`.
//!
//! Security level: "installer-exit" sits outside the automation taxonomy. It can only END the shell through the same
//! graceful path Settings uses, carries no arguments and cannot run anything. The server accepts it only when the request
//! is the exact confirmed shape AND the pipe client's process image is the very `jason-shell.exe` that serves the pipe
//! (fail closed when that cannot be established); the pipe itself is current-user-only.
//!
//! What this is NOT: a boundary against other code running as the same user. Such code can already call
//! `TerminateProcess` on the shell, or launch `jason-shell.exe --internal-installer-exit-request --confirmed` itself (the
//! image check passes for the real exe). The checks only keep casual, forged or accidental requests (another program
//! writing the pipe, a stray CLI verb) from ending the shell; the request adds no capability a same-user process lacks.

use std::time::Duration;

pub(crate) const FLAG: &str = "--internal-installer-exit-request";
pub(crate) const CONFIRMED_FLAG: &str = "--confirmed";
/// Total wait for the user's `jason-shell.exe` processes to vanish: the 3 s graceful deadline plus the watchdog's
/// settle (500 ms) and up to 10 x 500 ms taskbar restore attempts, plus slack.
pub(crate) const WAIT_BUDGET: Duration = Duration::from_secs(15);
pub(crate) const POLL_INTERVAL: Duration = Duration::from_millis(100);

/// Nothing of ours is running any more: the installer may continue.
pub(crate) const EXIT_CLEAR: i32 = 0;
pub(crate) const EXIT_INVALID_ARGS: i32 = 2;
/// Probe only: a shell is running and the user must confirm before it is asked to exit.
pub(crate) const EXIT_NEEDS_CONFIRMATION: i32 = 10;
/// The shell refused or failed the request; nothing was killed.
pub(crate) const EXIT_REFUSED: i32 = 11;
/// Processes were still present after [`WAIT_BUDGET`]; nothing was killed.
pub(crate) const EXIT_TIMED_OUT: i32 = 12;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    Probe,
    Confirmed,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct ArgsError;

/// Any mention of the flag is an invocation, so a malformed one can never fall through into shell startup.
pub(crate) fn is_invocation(args: &[String]) -> bool {
    args.iter().any(|arg| arg == FLAG)
}

/// Exact shapes only: `FLAG` or `FLAG --confirmed`.
pub(crate) fn parse_args(args: &[String]) -> Result<Mode, ArgsError> {
    match args {
        [flag] if flag == FLAG => Ok(Mode::Probe),
        [flag, confirmed] if flag == FLAG && confirmed == CONFIRMED_FLAG => Ok(Mode::Confirmed),
        _ => Err(ArgsError),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ShellState {
    NotRunning,
    Running,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PipeAnswer {
    Accepted,
    Exiting,
    Rejected,
    Error,
    Unreachable,
}

/// Everything the helper may do. Deliberately has no kill or terminate capability.
pub(crate) trait Environment {
    /// The benign empty-argv forward: an answer means a shell is running (an exiting one counts as gone).
    fn probe_shell(&mut self) -> ShellState;
    /// Sends [`wire_argv`] over the pipe.
    fn request_exit(&mut self) -> PipeAnswer;
    /// Any `jason-shell.exe` of this user (any path), other than this helper. Unknown counts as present.
    fn image_still_running(&mut self) -> bool;
    fn sleep(&mut self, duration: Duration);
}

fn wait_for_images(env: &mut dyn Environment) -> i32 {
    let mut waited = Duration::ZERO;
    while env.image_still_running() {
        if waited >= WAIT_BUDGET {
            return EXIT_TIMED_OUT;
        }
        env.sleep(POLL_INTERVAL);
        waited += POLL_INTERVAL;
    }
    EXIT_CLEAR
}

/// Runs the helper protocol and returns the process exit code.
pub(crate) fn run(mode: Mode, env: &mut dyn Environment) -> i32 {
    match env.probe_shell() {
        ShellState::NotRunning => wait_for_images(env),
        ShellState::Running => match mode {
            Mode::Probe => EXIT_NEEDS_CONFIRMATION,
            Mode::Confirmed => match env.request_exit() {
                // A shell that vanished between the probe and the request is simply not running any more.
                PipeAnswer::Accepted | PipeAnswer::Exiting | PipeAnswer::Unreachable => {
                    wait_for_images(env)
                }
                PipeAnswer::Rejected | PipeAnswer::Error => EXIT_REFUSED,
            },
        },
    }
}

// ------------------------------------------------------------------ server side

/// The wire request: a distinct verb that is not part of the automation taxonomy and cannot be forwarded by
/// `handle_argv` or enabled by `--allow-local-automation`.
pub(crate) fn wire_argv() -> Vec<String> {
    vec![FLAG.to_string(), CONFIRMED_FLAG.to_string()]
}

pub(crate) fn is_wire_request(argv: &[String]) -> bool {
    argv.first().is_some_and(|first| first == FLAG)
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct ServerContext {
    pub exit_in_progress: bool,
    /// Whether the pipe client's process image is this server's own executable; `None` when it could not be established.
    pub client_is_same_image: Option<bool>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum RejectReason {
    BadShape,
    NotConfirmed,
    ClientUnknown,
    ForeignClient,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ServerDecision {
    BeginGracefulExit,
    AlreadyExiting,
    Reject(RejectReason),
}

/// Order: shape, confirmation flag, client identity, and only then exiting / begin. A foreign client is rejected even
/// while the shell is already exiting.
pub(crate) fn decide_server(argv: &[String], ctx: &ServerContext) -> ServerDecision {
    match argv {
        [flag] if flag == FLAG => return ServerDecision::Reject(RejectReason::NotConfirmed),
        [flag, confirmed] if flag == FLAG && confirmed == CONFIRMED_FLAG => {}
        _ => return ServerDecision::Reject(RejectReason::BadShape),
    }
    match ctx.client_is_same_image {
        None => ServerDecision::Reject(RejectReason::ClientUnknown),
        Some(false) => ServerDecision::Reject(RejectReason::ForeignClient),
        Some(true) if ctx.exit_in_progress => ServerDecision::AlreadyExiting,
        Some(true) => ServerDecision::BeginGracefulExit,
    }
}
