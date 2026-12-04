use std::io::{BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub struct ProcessRunSpec {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: Option<PathBuf>,
    pub envs: Vec<(String, Option<String>)>,
    pub stdin: Option<Vec<u8>>,
    pub timeout: Duration,
    pub stdout_cap: usize,
    pub stderr_cap: usize,
    pub poll_interval: Duration,
    pub kill_tree: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProcessTimeoutKind {
    DeadlineExceeded,
}

#[derive(Debug, PartialEq, Eq)]
pub struct ProcessRunOutput {
    pub status: ExitStatus,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub stdout_total_bytes: u64,
    pub stderr_total_bytes: u64,
    pub stdout_truncated: bool,
    pub stderr_truncated: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ProcessRunError {
    Spawn(String),
    StdinWrite(String),
    StatusQuery {
        reason: String,
        stdout_total_bytes: u64,
        stderr_total_bytes: u64,
    },
    Timeout {
        kind: ProcessTimeoutKind,
        stdout_total_bytes: u64,
        stderr_total_bytes: u64,
        stdout_truncated: bool,
        stderr_truncated: bool,
    },
    CleanupIncomplete {
        reason: String,
        stdout_total_bytes: u64,
        stderr_total_bytes: u64,
    },
    NonZero {
        status: Option<i32>,
        stdout: Vec<u8>,
        stderr: Vec<u8>,
        stdout_total_bytes: u64,
        stderr_total_bytes: u64,
        stdout_truncated: bool,
        stderr_truncated: bool,
    },
}

pub fn run_process(spec: ProcessRunSpec) -> Result<ProcessRunOutput, ProcessRunError> {
    let mut command = Command::new(&spec.program);
    command
        .args(&spec.args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if spec.stdin.is_some() {
        command.stdin(Stdio::piped());
    }
    hide_console_window(&mut command);
    // A tree-killed run starts suspended so it joins its job before it can spawn anything.
    suspend_for_job(&mut command, spec.kill_tree);
    if let Some(cwd) = &spec.cwd {
        command.current_dir(cwd);
    }
    for (key, value) in &spec.envs {
        match value {
            Some(value) => {
                command.env(key, value);
            }
            None => {
                command.env_remove(key);
            }
        }
    }

    let mut child = command
        .spawn()
        .map_err(|err| ProcessRunError::Spawn(err.to_string()))?;
    // Held until this function returns: closing the job ends any descendant the
    // run left behind (JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE).
    let tree = match start_in_tree(&child, spec.kill_tree) {
        Ok(tree) => tree,
        Err(reason) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(ProcessRunError::Spawn(reason));
        }
    };
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let (stdout_rx, stdout_handle) = spawn_drain(stdout, spec.stdout_cap);
    let (stderr_rx, stderr_handle) = spawn_drain(stderr, spec.stderr_cap);
    // Both drains are running, so a child echoing stdin to stdout cannot block on a full
    // pipe. The write runs off this thread so the deadline below bounds a stuck writer:
    // the timeout path kills the child, which breaks the pipe and frees the writer.
    let stdin_writer = spec.stdin.map(|input| {
        let pipe = child.stdin.take();
        let (done_tx, done_rx) = mpsc::channel();
        crate::sync_ext::spawn_named("jasonshell-process-stdin", move || {
            let _ = done_tx.send(write_child_stdin(pipe, input));
        });
        done_rx
    });
    let deadline = Instant::now() + spec.timeout;
    match wait_with_deadline(&mut child, deadline, spec.poll_interval) {
        Ok(status) => {
            // The run ended on its own: descendants it detached on purpose (for
            // example `git gc --auto`) keep running. Only the timeout and error
            // paths below end the whole tree.
            if let Some(tree) = tree.as_ref() {
                tree.release_on_close();
            }
            // The child exited, so a pending write fails fast; bound the wait in case a
            // detached descendant still holds the pipe, then abandon the writer.
            let write_failure = stdin_writer.and_then(|done_rx| {
                match done_rx.recv_timeout(Duration::from_secs(2)) {
                    Ok(Err(reason)) => Some(reason),
                    _ => None,
                }
            });
            if let Some(reason) = write_failure {
                // Same ownership/reap contract as the former inline write failure.
                return Err(cleanup_after_stdin_write_failure(child, reason));
            }
            finish_success(
                child,
                stdout_rx,
                stderr_rx,
                stdout_handle,
                stderr_handle,
                status,
            )
        }
        Err(wait_error) => cleanup_after_wait(
            child,
            stdout_rx,
            stderr_rx,
            stdout_handle,
            stderr_handle,
            wait_error,
            tree.as_ref(),
        ),
    }
}

fn cleanup_after_wait(
    child: Child,
    stdout_rx: mpsc::Receiver<StreamDone>,
    stderr_rx: mpsc::Receiver<StreamDone>,
    stdout_handle: Option<thread::JoinHandle<()>>,
    stderr_handle: Option<thread::JoinHandle<()>>,
    wait_error: ProcessWaitError,
    tree: Option<&ProcessTree>,
) -> Result<ProcessRunOutput, ProcessRunError> {
    handle_timeout(
        child,
        stdout_rx,
        stderr_rx,
        stdout_handle,
        stderr_handle,
        wait_error,
        tree,
    )
}

fn write_child_stdin(pipe: Option<ChildStdin>, input: Vec<u8>) -> Result<(), String> {
    // Dropping the pipe at the end closes it so the child sees EOF.
    let result = match pipe {
        Some(mut stdin) => stdin.write_all(&input),
        None => Err(std::io::Error::new(
            std::io::ErrorKind::BrokenPipe,
            "stdin not piped",
        )),
    };
    result.map_err(|err| stdin_write_failure(&err))
}

fn stdin_write_failure(err: &std::io::Error) -> String {
    let cause = err.to_string();
    let cause = cause.chars().take(512).collect::<String>();
    format!("stdin write failed: {cause}")
}

// Fault-injection seam kept for the stdin write-failure tests; production writes through
// `write_child_stdin` on the writer thread. (Deliberately not test-gated: a source-guard test
// splits the production text at the first test-gate marker.)
#[allow(dead_code)]
fn write_child_stdin_with(
    child: &mut Child,
    input: Vec<u8>,
    write: impl FnOnce(&mut Child, Vec<u8>) -> std::io::Result<()>,
) -> Result<(), String> {
    write(child, input).map_err(|err| stdin_write_failure(&err))
}

fn cleanup_after_stdin_write_failure(child: Child, reason: String) -> ProcessRunError {
    cleanup_after_stdin_write_failure_with(child, reason, 0, 0, |child| child.kill(), |_| {})
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StdinCleanupCompletion {
    Reaped,
    ReaperOwnsChild,
}

fn cleanup_after_stdin_write_failure_with(
    mut child: Child,
    reason: String,
    stdout_total_bytes: u64,
    stderr_total_bytes: u64,
    terminate: impl FnOnce(&mut Child) -> std::io::Result<()>,
    completed: impl FnOnce(StdinCleanupCompletion),
) -> ProcessRunError {
    // Close the pipe first; do not drop a still-running child on a write failure.
    child.stdin.take();
    let kill_error = terminate(&mut child).err();
    // A failed injected or native termination must not skip the real fallback.
    let fallback_error = if kill_error.is_some() {
        child.kill().err()
    } else {
        None
    };
    if fallback_error.is_some() {
        crate::sync_ext::spawn_named("jasonshell-child-reaper", move || {
            let _ = child.wait();
        });
        completed(StdinCleanupCompletion::ReaperOwnsChild);
        return ProcessRunError::CleanupIncomplete {
            reason: format!(
                "{reason}; child.kill: {}; fallback kill: {}",
                kill_error
                    .as_ref()
                    .map(ToString::to_string)
                    .unwrap_or_default(),
                fallback_error
                    .as_ref()
                    .map(ToString::to_string)
                    .unwrap_or_default()
            ),
            stdout_total_bytes,
            stderr_total_bytes,
        };
    }
    match child.wait() {
        Ok(_) => {
            completed(StdinCleanupCompletion::Reaped);
            if let Some(error) = kill_error {
                ProcessRunError::CleanupIncomplete {
                    reason: format!("{reason}; child.kill: {error}"),
                    stdout_total_bytes,
                    stderr_total_bytes,
                }
            } else {
                ProcessRunError::StdinWrite(reason)
            }
        }
        Err(error) => {
            crate::sync_ext::spawn_named("jasonshell-child-reaper", move || {
                let _ = child.wait();
            });
            completed(StdinCleanupCompletion::ReaperOwnsChild);
            ProcessRunError::CleanupIncomplete {
                reason: format!("{reason}; child.wait: {error}"),
                stdout_total_bytes,
                stderr_total_bytes,
            }
        }
    }
}

fn finish_success(
    mut child: Child,
    stdout_rx: mpsc::Receiver<StreamDone>,
    stderr_rx: mpsc::Receiver<StreamDone>,
    stdout_handle: Option<thread::JoinHandle<()>>,
    stderr_handle: Option<thread::JoinHandle<()>>,
    status: ExitStatus,
) -> Result<ProcessRunOutput, ProcessRunError> {
    let stdout = collect_stream(stdout_rx, stdout_handle, Duration::from_secs(2))?;
    let stderr = collect_stream(stderr_rx, stderr_handle, Duration::from_secs(2))?;
    let _ = child.wait();
    if status.success() {
        Ok(ProcessRunOutput {
            status,
            stdout: stdout.bytes,
            stderr: stderr.bytes,
            stdout_total_bytes: stdout.total_bytes,
            stderr_total_bytes: stderr.total_bytes,
            stdout_truncated: stdout.truncated,
            stderr_truncated: stderr.truncated,
        })
    } else {
        Err(ProcessRunError::NonZero {
            status: status.code(),
            stdout: stdout.bytes,
            stderr: stderr.bytes,
            stdout_total_bytes: stdout.total_bytes,
            stderr_total_bytes: stderr.total_bytes,
            stdout_truncated: stdout.truncated,
            stderr_truncated: stderr.truncated,
        })
    }
}

fn handle_timeout(
    child: Child,
    stdout_rx: mpsc::Receiver<StreamDone>,
    stderr_rx: mpsc::Receiver<StreamDone>,
    stdout_handle: Option<thread::JoinHandle<()>>,
    stderr_handle: Option<thread::JoinHandle<()>>,
    wait_error: ProcessWaitError,
    tree: Option<&ProcessTree>,
) -> Result<ProcessRunOutput, ProcessRunError> {
    handle_timeout_with_cleanup(
        child,
        stdout_rx,
        stderr_rx,
        stdout_handle,
        stderr_handle,
        wait_error,
        tree,
        wait_for_cleanup,
    )
}

fn handle_timeout_with_cleanup(
    mut child: Child,
    stdout_rx: mpsc::Receiver<StreamDone>,
    stderr_rx: mpsc::Receiver<StreamDone>,
    stdout_handle: Option<thread::JoinHandle<()>>,
    stderr_handle: Option<thread::JoinHandle<()>>,
    wait_error: ProcessWaitError,
    tree: Option<&ProcessTree>,
    cleanup: impl FnOnce(
        &mut Child,
        mpsc::Receiver<StreamDone>,
        mpsc::Receiver<StreamDone>,
        Option<thread::JoinHandle<()>>,
        Option<thread::JoinHandle<()>>,
    ) -> Result<
        (CollectedStream, CollectedStream, Option<ExitStatus>),
        CleanupIncompleteError,
    >,
) -> Result<ProcessRunOutput, ProcessRunError> {
    // TerminateJobObject ends the child and every descendant in one call.
    let tree_err = tree.and_then(|tree| tree.terminate().err());
    let direct_kill_err = child.kill().err().map(|e| e.to_string());
    let cleanup_result = cleanup(
        &mut child,
        stdout_rx,
        stderr_rx,
        stdout_handle,
        stderr_handle,
    );
    // Child::drop does not reap. Reap even when drain/status cleanup fails.
    // If termination itself failed, hand ownership to a reaper rather than block this error path.
    if direct_kill_err.is_none() {
        let _ = child.wait();
    } else {
        crate::sync_ext::spawn_named("jasonshell-child-reaper", move || {
            let _ = child.wait();
        });
    }
    match cleanup_result {
        Ok((stdout, stderr, _)) => match wait_error {
            ProcessWaitError::Timeout => Err(ProcessRunError::Timeout {
                kind: ProcessTimeoutKind::DeadlineExceeded,
                stdout_total_bytes: stdout.total_bytes,
                stderr_total_bytes: stderr.total_bytes,
                stdout_truncated: stdout.truncated,
                stderr_truncated: stderr.truncated,
            }),
            ProcessWaitError::StatusQuery(reason) => Err(ProcessRunError::StatusQuery {
                reason,
                stdout_total_bytes: stdout.total_bytes,
                stderr_total_bytes: stderr.total_bytes,
            }),
        },
        Err(err) => Err(ProcessRunError::CleanupIncomplete {
            reason: cleanup_reason(wait_error.reason(), err.reason, direct_kill_err, tree_err),
            stdout_total_bytes: err.stdout_total_bytes,
            stderr_total_bytes: err.stderr_total_bytes,
        }),
    }
}

fn cleanup_reason(
    timeout_reason: String,
    reason: String,
    direct_kill_err: Option<String>,
    tree_err: Option<String>,
) -> String {
    let mut parts = vec![timeout_reason, reason];
    if let Some(err) = direct_kill_err {
        parts.push(format!("child.kill: {err}"));
    }
    if let Some(err) = tree_err {
        parts.push(format!("job terminate: {err}"));
    }
    parts.join("; ")
}

#[derive(Debug)]
enum ProcessWaitError {
    Timeout,
    StatusQuery(String),
}

impl ProcessWaitError {
    fn reason(self) -> String {
        match self {
            Self::Timeout => "deadline exceeded".to_string(),
            Self::StatusQuery(reason) => format!("status query failed: {reason}"),
        }
    }
}
struct CleanupIncompleteError {
    reason: String,
    stdout_total_bytes: u64,
    stderr_total_bytes: u64,
}

fn wait_with_deadline(
    child: &mut Child,
    deadline: Instant,
    poll_interval: Duration,
) -> Result<ExitStatus, ProcessWaitError> {
    wait_with_deadline_with(
        child,
        deadline,
        |child| child.try_wait(),
        |child, remaining| park_until_exit_or(child, remaining, poll_interval),
    )
}

/// Status is always read through `try_wait`; `park` only blocks (at most
/// `remaining`) until the child may have exited, so completion is observed
/// immediately instead of after a fixed poll sleep.
fn wait_with_deadline_with(
    child: &mut Child,
    deadline: Instant,
    mut try_wait: impl FnMut(&mut Child) -> std::io::Result<Option<ExitStatus>>,
    mut park: impl FnMut(&mut Child, Duration),
) -> Result<ExitStatus, ProcessWaitError> {
    loop {
        match try_wait(child) {
            Ok(Some(status)) => return Ok(status),
            Err(err) => return Err(ProcessWaitError::StatusQuery(err.to_string())),
            Ok(None) => {}
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(ProcessWaitError::Timeout);
        }
        park(child, remaining);
    }
}

#[cfg(windows)]
fn park_until_exit_or(child: &mut Child, remaining: Duration, poll_interval: Duration) {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::{HANDLE, WAIT_FAILED};
    use windows::Win32::System::Threading::WaitForSingleObject;
    // Round up so a sub-millisecond remainder cannot spin; INFINITE is u32::MAX.
    let millis = remaining
        .as_millis()
        .saturating_add(1)
        .min(u128::from(u32::MAX - 1)) as u32;
    // The handle stays valid: `child` is borrowed and owns it for the whole wait.
    let result = unsafe { WaitForSingleObject(HANDLE(child.as_raw_handle()), millis) };
    if result == WAIT_FAILED {
        // Never busy-loop on a persistent wait failure; try_wait reports real errors.
        thread::sleep(poll_interval.min(remaining));
    }
}

#[cfg(not(windows))]
fn park_until_exit_or(_child: &mut Child, remaining: Duration, poll_interval: Duration) {
    thread::sleep(poll_interval.min(remaining));
}

struct StreamDone {
    bytes: Vec<u8>,
    total_bytes: u64,
    truncated: bool,
}

fn spawn_drain<T: Read + Send + 'static>(
    stream: Option<T>,
    cap: usize,
) -> (mpsc::Receiver<StreamDone>, Option<thread::JoinHandle<()>>) {
    let (tx, rx) = mpsc::channel();
    let tx_for_none = tx.clone();
    let handle = stream.map(|stream| {
        let tx = tx.clone();
        crate::sync_ext::spawn_named("jasonshell-child-output-drain", move || {
            let mut reader = BufReader::new(stream);
            let mut buf = [0u8; 4096];
            let mut total = 0u64;
            let mut retained = Vec::with_capacity(cap.min(4096));
            let mut truncated = false;
            loop {
                match reader.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        total += n as u64;
                        let space = cap.saturating_sub(retained.len());
                        let to_copy = space.min(n);
                        retained.extend_from_slice(&buf[..to_copy]);
                        if to_copy < n {
                            truncated = true;
                        }
                    }
                    Err(_) => break,
                }
            }
            let _ = tx.send(StreamDone {
                bytes: retained,
                total_bytes: total,
                truncated,
            });
        })
    });
    if handle.is_none() {
        let _ = tx_for_none.send(StreamDone {
            bytes: vec![],
            total_bytes: 0,
            truncated: false,
        });
    }
    (rx, handle)
}

struct CollectedStream {
    bytes: Vec<u8>,
    total_bytes: u64,
    truncated: bool,
}

fn collect_stream(
    rx: mpsc::Receiver<StreamDone>,
    handle: Option<thread::JoinHandle<()>>,
    wait_limit: Duration,
) -> Result<CollectedStream, ProcessRunError> {
    let done = rx
        .recv_timeout(wait_limit)
        .map_err(|err| ProcessRunError::CleanupIncomplete {
            reason: err.to_string(),
            stdout_total_bytes: 0,
            stderr_total_bytes: 0,
        })?;
    if let Some(handle) = handle {
        handle
            .join()
            .map_err(|_| ProcessRunError::CleanupIncomplete {
                reason: "reader thread panicked".to_string(),
                stdout_total_bytes: done.total_bytes,
                stderr_total_bytes: done.total_bytes,
            })?;
    }
    Ok(CollectedStream {
        bytes: done.bytes,
        total_bytes: done.total_bytes,
        truncated: done.truncated,
    })
}

fn wait_for_cleanup(
    child: &mut Child,
    stdout_rx: mpsc::Receiver<StreamDone>,
    stderr_rx: mpsc::Receiver<StreamDone>,
    stdout_handle: Option<thread::JoinHandle<()>>,
    stderr_handle: Option<thread::JoinHandle<()>>,
) -> Result<(CollectedStream, CollectedStream, Option<ExitStatus>), CleanupIncompleteError> {
    wait_for_cleanup_with(
        child,
        stdout_rx,
        stderr_rx,
        stdout_handle,
        stderr_handle,
        |child| child.try_wait(),
    )
}

fn wait_for_cleanup_with(
    child: &mut Child,
    stdout_rx: mpsc::Receiver<StreamDone>,
    stderr_rx: mpsc::Receiver<StreamDone>,
    stdout_handle: Option<thread::JoinHandle<()>>,
    stderr_handle: Option<thread::JoinHandle<()>>,
    mut try_wait: impl FnMut(&mut Child) -> std::io::Result<Option<ExitStatus>>,
) -> Result<(CollectedStream, CollectedStream, Option<ExitStatus>), CleanupIncompleteError> {
    let stdout = stdout_rx
        .recv_timeout(Duration::from_millis(250))
        .map_err(|err| CleanupIncompleteError {
            reason: err.to_string(),
            stdout_total_bytes: 0,
            stderr_total_bytes: 0,
        })
        .map(|done| CollectedStream {
            bytes: done.bytes,
            total_bytes: done.total_bytes,
            truncated: done.truncated,
        })?;
    let stderr = stderr_rx
        .recv_timeout(Duration::from_millis(250))
        .map_err(|err| CleanupIncompleteError {
            reason: err.to_string(),
            stdout_total_bytes: stdout.total_bytes,
            stderr_total_bytes: 0,
        })
        .map(|done| CollectedStream {
            bytes: done.bytes,
            total_bytes: done.total_bytes,
            truncated: done.truncated,
        })?;
    if let Some(handle) = stdout_handle {
        if handle.join().is_err() {
            return Err(CleanupIncompleteError {
                reason: "stdout reader thread panicked".to_string(),
                stdout_total_bytes: stdout.total_bytes,
                stderr_total_bytes: stderr.total_bytes,
            });
        }
    }
    if let Some(handle) = stderr_handle {
        if handle.join().is_err() {
            return Err(CleanupIncompleteError {
                reason: "stderr reader thread panicked".to_string(),
                stdout_total_bytes: stdout.total_bytes,
                stderr_total_bytes: stderr.total_bytes,
            });
        }
    }
    let status = try_wait(child).map_err(|err| CleanupIncompleteError {
        reason: err.to_string(),
        stdout_total_bytes: stdout.total_bytes,
        stderr_total_bytes: stderr.total_bytes,
    })?;
    Ok((stdout, stderr, status))
}

/// Release builds use the GUI subsystem; without this every helper process
/// (git, taskkill) would flash a console window.
#[cfg(windows)]
fn hide_console_window(command: &mut Command) {
    crate::process_flags::no_console_window(command);
}

#[cfg(not(windows))]
fn hide_console_window(_command: &mut Command) {}

/// Job object that owns a run's whole process tree. Dropping it closes the
/// handle, and `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` then ends anything the run
/// left behind, so no descendant outlives the call.
#[cfg(windows)]
pub(crate) struct ProcessTree(windows::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl ProcessTree {
    fn create() -> Result<Self, String> {
        use windows::Win32::System::JobObjects::{
            CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        };
        // SAFETY: an unnamed job with no security attributes.
        let job = Self(
            unsafe { CreateJobObjectW(None, None) }
                .map_err(|error| format!("CreateJobObjectW failed: {error}"))?,
        );
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: `info` is a live, correctly sized structure for this info class.
        unsafe {
            SetInformationJobObject(
                job.0,
                JobObjectExtendedLimitInformation,
                (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        }
        .map_err(|error| format!("SetInformationJobObject failed: {error}"))?;
        Ok(job)
    }

    fn assign(&self, child: &Child) -> Result<(), String> {
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::Foundation::HANDLE;
        use windows::Win32::System::JobObjects::AssignProcessToJobObject;
        // SAFETY: the child handle is owned by `child` and valid for this borrow.
        unsafe { AssignProcessToJobObject(self.0, HANDLE(child.as_raw_handle())) }
            .map_err(|error| format!("AssignProcessToJobObject failed: {error}"))
    }

    /// Clears the kill-on-close limit so closing the handle no longer ends the
    /// tree (the success path: deliberately detached descendants survive).
    fn release_on_close(&self) {
        use windows::Win32::System::JobObjects::{
            JobObjectExtendedLimitInformation, SetInformationJobObject,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT,
        };
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT(0);
        // SAFETY: `info` is a live, correctly sized structure for this info class.
        let result = unsafe {
            SetInformationJobObject(
                self.0,
                JobObjectExtendedLimitInformation,
                (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        };
        if let Err(error) = result {
            tracing::warn!("could not release process tree job: {error}");
        }
    }

    /// Ends the child and every descendant at once.
    fn terminate(&self) -> Result<(), String> {
        use windows::Win32::System::JobObjects::TerminateJobObject;
        // SAFETY: the job handle is owned by `self`.
        unsafe { TerminateJobObject(self.0, 1) }
            .map_err(|error| format!("TerminateJobObject failed: {error}"))
    }
}

#[cfg(windows)]
impl Drop for ProcessTree {
    fn drop(&mut self) {
        // SAFETY: closes the handle this value owns, exactly once.
        let _ = unsafe { windows::Win32::Foundation::CloseHandle(self.0) };
    }
}

#[cfg(not(windows))]
pub(crate) struct ProcessTree;

#[cfg(not(windows))]
impl ProcessTree {
    fn release_on_close(&self) {}

    fn terminate(&self) -> Result<(), String> {
        Ok(())
    }
}

#[cfg(windows)]
fn suspend_for_job(command: &mut Command, kill_tree: bool) {
    use crate::process_flags::CREATE_NO_WINDOW;
    use std::os::windows::process::CommandExt;
    use windows::Win32::System::Threading::CREATE_SUSPENDED;
    if kill_tree {
        command.creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED.0);
    }
}

#[cfg(not(windows))]
fn suspend_for_job(_command: &mut Command, _kill_tree: bool) {}

/// For a run started by [`suspend_for_job`]: joins the suspended child to a new
/// job, then resumes it. A job that cannot be created or joined is not fatal
/// (the run goes on without tree kill, as before); a child that cannot be
/// resumed is, because it would never run.
#[cfg(windows)]
fn start_in_tree(child: &Child, kill_tree: bool) -> Result<Option<ProcessTree>, String> {
    if !kill_tree {
        return Ok(None);
    }
    let tree = match ProcessTree::create().and_then(|tree| tree.assign(child).map(|()| tree)) {
        Ok(tree) => Some(tree),
        Err(error) => {
            tracing::warn!("process tree job unavailable: {error}");
            None
        }
    };
    resume_suspended_process(child.id())?;
    Ok(tree)
}

#[cfg(not(windows))]
fn start_in_tree(_child: &Child, _kill_tree: bool) -> Result<Option<ProcessTree>, String> {
    Ok(None)
}

/// Resumes the initial thread of a process created `CREATE_SUSPENDED`.
#[cfg(windows)]
fn resume_suspended_process(process_id: u32) -> Result<(), String> {
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Thread32First, Thread32Next, TH32CS_SNAPTHREAD, THREADENTRY32,
    };
    use windows::Win32::System::Threading::{OpenThread, ResumeThread, THREAD_SUSPEND_RESUME};
    struct Owned(HANDLE);
    impl Drop for Owned {
        fn drop(&mut self) {
            // SAFETY: closes the handle this guard owns, exactly once.
            let _ = unsafe { CloseHandle(self.0) };
        }
    }
    // SAFETY: a snapshot of thread ids; the handle is closed by the guard.
    let snapshot = Owned(
        unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) }
            .map_err(|error| format!("thread snapshot failed: {error}"))?,
    );
    let mut entry = THREADENTRY32 {
        dwSize: std::mem::size_of::<THREADENTRY32>() as u32,
        ..Default::default()
    };
    let mut resumed = false;
    // SAFETY: `entry` is a live THREADENTRY32 with `dwSize` set.
    let mut found = unsafe { Thread32First(snapshot.0, &mut entry) }.is_ok();
    while found {
        if entry.th32OwnerProcessID == process_id {
            // SAFETY: opens a thread of the suspended child for resume only.
            let thread = Owned(
                unsafe { OpenThread(THREAD_SUSPEND_RESUME, false, entry.th32ThreadID) }
                    .map_err(|error| format!("OpenThread failed: {error}"))?,
            );
            // SAFETY: the handle was opened with suspend/resume access.
            if unsafe { ResumeThread(thread.0) } == u32::MAX {
                return Err("ResumeThread failed".to_string());
            }
            resumed = true;
        }
        // SAFETY: as above.
        found = unsafe { Thread32Next(snapshot.0, &mut entry) }.is_ok();
    }
    if resumed {
        Ok(())
    } else {
        Err("suspended child thread not found".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn process_runner_injected_stdin_write_failure_reaps_owned_child_and_keeps_cause() {
        let mut owned = OwnedTestChild::spawn();
        let input = vec![b'x'; 16];
        let mut writer_called = false;
        let reason = write_child_stdin_with(owned.child(), input.clone(), |child, data| {
            writer_called = true;
            assert_eq!(data, input);
            assert!(
                child.try_wait().unwrap().is_none(),
                "test child must still be running at injected failure"
            );
            Err(std::io::Error::new(
                std::io::ErrorKind::BrokenPipe,
                "injected writer failed",
            ))
        })
        .unwrap_err();
        assert!(writer_called);
        assert!(reason.contains("injected writer failed"));
        let start = Instant::now();
        let result = cleanup_after_stdin_write_failure(owned.take(), reason);
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "owned-child cleanup must be bounded"
        );
        assert!(
            matches!(result, ProcessRunError::StdinWrite(cause) if cause.contains("injected writer failed"))
        );
    }

    #[test]
    fn process_runner_stdin_write_failure_observer_confirms_reaped_or_cleanup_error() {
        for inject_termination_failure in [false, true] {
            let mut owned = OwnedTestChild::spawn();
            let reason = write_child_stdin_with(owned.child(), vec![1], |_, _| {
                Err(std::io::Error::new(
                    std::io::ErrorKind::BrokenPipe,
                    "injected writer failed",
                ))
            })
            .unwrap_err();
            let mut completion = None;
            let result = cleanup_after_stdin_write_failure_with(
                owned.take(),
                reason,
                4,
                7,
                |child| {
                    if inject_termination_failure {
                        Err(std::io::Error::other("injected termination failed"))
                    } else {
                        child.kill()
                    }
                },
                |observed| completion = Some(observed),
            );
            assert_eq!(
                completion,
                Some(StdinCleanupCompletion::Reaped),
                "fallback must terminate and reap test-owned child"
            );
            if inject_termination_failure {
                assert!(
                    matches!(result, ProcessRunError::CleanupIncomplete { stdout_total_bytes: 4, stderr_total_bytes: 7, reason }
                    if reason.contains("injected writer failed") && reason.contains("injected termination failed") && reason.len() < 1024)
                );
            } else {
                assert!(
                    matches!(result, ProcessRunError::StdinWrite(reason) if reason.contains("injected writer failed"))
                );
            }
        }
    }

    #[test]
    fn process_runner_stdin_write_failure_must_transfer_or_reap_owned_child() {
        let source = include_str!("process_runner.rs");
        let runner = source
            .split("pub fn run_process(")
            .nth(1)
            .unwrap()
            .split("fn write_child_stdin(")
            .next()
            .unwrap();
        assert!(
            !runner.contains("write_child_stdin(&mut child, stdin)?"),
            "propagating stdin write failure with ? drops the owned Child without kill/reap"
        );
        let write = source
            .split("fn write_child_stdin(")
            .nth(1)
            .unwrap()
            .split("fn finish_success(")
            .next()
            .unwrap();
        assert!(
            write.contains("stdin write failed:"),
            "write error must retain its cause"
        );
    }

    struct OwnedTestChild(Option<Child>);
    impl OwnedTestChild {
        fn spawn() -> Self {
            let child = Command::new("powershell.exe")
                .args([
                    "-NoProfile",
                    "-NonInteractive",
                    "-Command",
                    "Start-Sleep -Seconds 30",
                ])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .expect("spawn uniquely owned test child");
            Self(Some(child))
        }
        fn child(&mut self) -> &mut Child {
            self.0.as_mut().unwrap()
        }
        fn take(&mut self) -> Child {
            self.0.take().unwrap()
        }
    }
    impl Drop for OwnedTestChild {
        fn drop(&mut self) {
            if let Some(child) = &mut self.0 {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }

    #[test]
    fn process_runner_injected_status_error_returns_on_first_poll_not_timeout() {
        let mut owned = OwnedTestChild::spawn();
        let mut calls = 0;
        let now = Instant::now();
        let result = wait_with_deadline_with(
            owned.child(),
            now + Duration::from_secs(5),
            |_| {
                calls += 1;
                Err(std::io::Error::other("injected status query failure"))
            },
            |_, _| {},
        );
        assert_eq!(calls, 1);
        assert!(now.elapsed() < Duration::from_secs(2));
        assert!(
            matches!(result, Err(ProcessWaitError::StatusQuery(reason)) if reason.contains("injected status query failure"))
        );
    }

    #[test]
    fn process_runner_status_failure_kills_owned_child_and_preserves_collected_counts() {
        let mut owned = OwnedTestChild::spawn();
        let (stdout_tx, stdout_rx) = mpsc::channel();
        stdout_tx
            .send(StreamDone {
                bytes: vec![b'a'],
                total_bytes: 11,
                truncated: true,
            })
            .unwrap();
        let (stderr_tx, stderr_rx) = mpsc::channel();
        stderr_tx
            .send(StreamDone {
                bytes: vec![b'b'],
                total_bytes: 17,
                truncated: true,
            })
            .unwrap();
        let result = handle_timeout(
            owned.take(),
            stdout_rx,
            stderr_rx,
            None,
            None,
            ProcessWaitError::StatusQuery("injected status query failure".into()),
            None,
        );
        assert!(matches!(
            result,
            Err(ProcessRunError::StatusQuery {
                stdout_total_bytes: 11,
                stderr_total_bytes: 17,
                ..
            })
        ));
        // Child was moved into the cleanup path and its pipes/counts drained before return.
    }

    #[test]
    fn process_runner_cleanup_failure_retains_available_counts_and_wait_error_cause() {
        let mut owned = OwnedTestChild::spawn();
        let (stdout_tx, stdout_rx) = mpsc::channel();
        stdout_tx
            .send(StreamDone {
                bytes: vec![b'a'],
                total_bytes: 11,
                truncated: true,
            })
            .unwrap();
        let (stderr_tx, stderr_rx) = mpsc::channel::<StreamDone>();
        drop(stderr_tx);
        let failure = wait_for_cleanup(owned.child(), stdout_rx, stderr_rx, None, None)
            .err()
            .unwrap();
        assert_eq!(
            (failure.stdout_total_bytes, failure.stderr_total_bytes),
            (11, 0)
        );
        let reason = cleanup_reason(
            ProcessWaitError::StatusQuery("injected status query failure".into()).reason(),
            failure.reason,
            None,
            None,
        );
        assert!(reason.contains("injected status query failure") && reason.len() < 1024);
    }

    #[test]
    fn process_runner_final_cleanup_failure_preserves_counts_and_reaps_owned_child() {
        let mut owned = OwnedTestChild::spawn();
        let (stdout_tx, stdout_rx) = mpsc::channel();
        stdout_tx
            .send(StreamDone {
                bytes: vec![b'a'],
                total_bytes: 4,
                truncated: false,
            })
            .unwrap();
        let (stderr_tx, stderr_rx) = mpsc::channel();
        stderr_tx
            .send(StreamDone {
                bytes: vec![b'b'],
                total_bytes: 7,
                truncated: false,
            })
            .unwrap();
        let mut observed_terminated = false;
        let result = handle_timeout_with_cleanup(
            owned.take(),
            stdout_rx,
            stderr_rx,
            None,
            None,
            ProcessWaitError::StatusQuery("injected status query failure".into()),
            None,
            |child, stdout_rx, stderr_rx, _, _| {
                // Final cleanup is called only after direct termination. Its error must
                // not lose either stream count or the original status-query cause.
                observed_terminated = child.wait().unwrap().code().is_some();
                let stdout = stdout_rx.recv_timeout(Duration::from_secs(1)).unwrap();
                let stderr = stderr_rx.recv_timeout(Duration::from_secs(1)).unwrap();
                Err(CleanupIncompleteError {
                    reason: "injected cleanup failed".into(),
                    stdout_total_bytes: stdout.total_bytes,
                    stderr_total_bytes: stderr.total_bytes,
                })
            },
        );
        assert!(
            observed_terminated,
            "owned child must be terminated before final cleanup"
        );
        assert!(
            matches!(result, Err(ProcessRunError::CleanupIncomplete { stdout_total_bytes: 4, stderr_total_bytes: 7, reason })
            if reason.contains("injected cleanup failed") && reason.contains("injected status query failure") && reason.len() < 1024)
        );
    }

    #[test]
    fn process_runner_output_boundary_is_truncated_only_above_cap_on_each_stream() {
        for (name, cap) in [("stdout", 8usize), ("stderr", 8usize)] {
            for length in [0usize, cap, cap + 1] {
                let input = vec![b'x'; length];
                let (rx, handle) = spawn_drain(Some(std::io::Cursor::new(input.clone())), cap);
                let result = collect_stream(rx, handle, Duration::from_secs(1)).unwrap();
                assert_eq!(result.total_bytes, length as u64, "{name} length {length}");
                assert_eq!(
                    result.bytes,
                    input[..length.min(cap)],
                    "{name} length {length}"
                );
                assert_eq!(result.truncated, length > cap, "{name} length {length}");
            }
        }
    }

    #[test]
    fn process_runner_try_wait_failure_must_not_be_reclassified_as_deadline_timeout() {
        let source = include_str!("process_runner.rs");
        let wait = source
            .split("fn wait_with_deadline(")
            .nth(1)
            .unwrap()
            .split("struct StreamDone")
            .next()
            .unwrap();
        assert!(
            !wait.contains("if let Ok(Some(status)) = child.try_wait()"),
            "try_wait Err must exit immediately instead of polling until timeout"
        );
        assert!(
            wait.contains("child.try_wait()"),
            "poll must query owned child status"
        );
        assert!(
            source.contains("StatusQuery") || source.contains("WaitFailed"),
            "status-query failure needs its own error classification, not Timeout"
        );
        let runner = source
            .split("pub fn run_process(")
            .nth(1)
            .unwrap()
            .split("fn write_child_stdin(")
            .next()
            .unwrap();
        assert!(
            runner.contains("handle_status") || runner.contains("cleanup_after_wait"),
            "status-query failure must initiate owned-child cleanup"
        );
    }

    #[test]
    fn process_runner_cleanup_error_retains_bounded_status_and_stream_diagnostics() {
        let source = include_str!("process_runner.rs");
        let cleanup = source
            .split("fn handle_timeout(")
            .nth(1)
            .unwrap()
            .split("fn cleanup_reason(")
            .next()
            .unwrap();
        assert!(
            !cleanup.contains("stdout_total_bytes: 0,\n            stderr_total_bytes: 0,"),
            "failed cleanup must retain available stream byte counts"
        );
        assert!(
            source.contains("fn cleanup_reason("),
            "retain bounded failure reason and kill errors"
        );
    }

    fn powershell_command(script: &str) -> ProcessRunSpec {
        ProcessRunSpec {
            program: "powershell.exe".into(),
            args: vec!["-NoProfile".into(), "-Command".into(), script.into()],
            cwd: None,
            envs: vec![],
            stdin: None,
            timeout: Duration::from_secs(5),
            stdout_cap: 64 * 1024,
            stderr_cap: 64 * 1024,
            poll_interval: Duration::from_millis(50),
            kill_tree: true,
        }
    }

    #[test]
    fn caps_output_and_counts_total_bytes() {
        let spec = powershell_command("$out = 'a' * 70000; [Console]::Out.Write($out)");
        let result = run_process(spec).unwrap();
        assert_eq!(result.stdout.len(), 64 * 1024);
        assert!(result.stdout_total_bytes > result.stdout.len() as u64);
        assert!(result.stdout_truncated);
    }

    #[test]
    fn timeout_returns_error() {
        let spec = powershell_command("Start-Sleep -Seconds 10");
        let err = run_process(spec).unwrap_err();
        assert!(matches!(err, ProcessRunError::Timeout { .. }));
    }

    #[test]
    fn fast_child_completion_is_observed_without_waiting_a_poll_interval() {
        let spec = ProcessRunSpec {
            program: "cmd.exe".into(),
            args: vec!["/C".into(), "echo ok".into()],
            poll_interval: Duration::from_secs(30),
            ..powershell_command("")
        };
        let start = Instant::now();
        let out = run_process(spec).unwrap();
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "completion must be observed by handle wait, not poll sleep: {:?}",
            start.elapsed()
        );
        assert!(String::from_utf8_lossy(&out.stdout).contains("ok"));
    }

    #[test]
    fn timeout_still_kills_promptly_regardless_of_poll_interval() {
        let spec = ProcessRunSpec {
            timeout: Duration::from_millis(400),
            poll_interval: Duration::from_secs(30),
            ..powershell_command("Start-Sleep -Seconds 30")
        };
        let start = Instant::now();
        let err = run_process(spec).unwrap_err();
        assert!(matches!(err, ProcessRunError::Timeout { .. }));
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "timeout must fire at the deadline: {:?}",
            start.elapsed()
        );
    }

    #[test]
    fn nonzero_exit_returns_metadata() {
        let spec = powershell_command("Write-Output fail; exit 7");
        let err = run_process(spec).unwrap_err();
        match err {
            ProcessRunError::NonZero {
                status,
                stdout_total_bytes,
                stderr_total_bytes,
                stdout_truncated,
                stderr_truncated,
                ..
            } => {
                assert_eq!(status, Some(7));
                assert!(stdout_total_bytes > 0);
                assert_eq!(stderr_total_bytes, 0);
                assert!(!stdout_truncated || stdout_total_bytes >= 1);
                assert!(!stderr_truncated);
            }
            other => panic!("expected NonZero, got {other:?}"),
        }
    }

    #[test]
    fn spec_exposes_frozen_generic_runner_api() {
        let spec = powershell_command("Write-Output ok");
        assert_eq!(spec.program, "powershell.exe");
        assert!(spec.cwd.is_none());
        assert!(spec.envs.is_empty());
        assert!(spec.stdin.is_none());
        assert!(spec.kill_tree);
    }

    /// Reads the grandchild pid a script wrote, waiting briefly for the file.
    fn read_pid(marker: &std::path::Path) -> u32 {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Ok(text) = std::fs::read_to_string(marker) {
                if let Ok(pid) = text.trim().parse() {
                    return pid;
                }
            }
            assert!(
                Instant::now() < deadline,
                "grandchild pid marker never appeared"
            );
            thread::sleep(Duration::from_millis(50));
        }
    }

    /// True once the process no longer runs (waits briefly for the kill to land).
    #[cfg(windows)]
    fn ends_within(pid: u32, wait: Duration) -> bool {
        use windows::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
        use windows::Win32::System::Threading::{
            OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE,
        };
        // SAFETY: opens a synchronize-only handle and closes it.
        let Ok(handle) = (unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid) }) else {
            return true; // already gone
        };
        let result = unsafe { WaitForSingleObject(handle, wait.as_millis() as u32) };
        let _ = unsafe { CloseHandle(handle) };
        result == WAIT_OBJECT_0
    }

    fn marker_dir() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "jasonshell-runner-{}-{:?}",
            std::process::id(),
            thread::current().id()
        ));
        let _ = std::fs::create_dir_all(&dir);
        dir
    }

    #[test]
    fn timeout_kills_the_whole_tree_through_the_job_object() {
        let marker = marker_dir().join("timeout-grandchild.pid");
        let _ = std::fs::remove_file(&marker);
        let script = format!(
            "$p = Start-Process -PassThru -WindowStyle Hidden ping.exe -ArgumentList '-n','120','127.0.0.1'; \
             Set-Content -LiteralPath '{}' -Value $p.Id; Start-Sleep -Seconds 120",
            marker.display()
        );
        let spec = ProcessRunSpec {
            timeout: Duration::from_secs(6),
            ..powershell_command(&script)
        };
        let err = run_process(spec).unwrap_err();
        assert!(matches!(err, ProcessRunError::Timeout { .. }), "{err:?}");
        let grandchild = read_pid(&marker);
        assert!(
            ends_within(grandchild, Duration::from_secs(5)),
            "the grandchild must die with the job, not survive the timeout"
        );
    }

    #[test]
    fn a_finished_run_leaves_deliberately_detached_descendants_running() {
        let marker = marker_dir().join("success-grandchild.pid");
        let _ = std::fs::remove_file(&marker);
        let script = format!(
            "$p = Start-Process -PassThru -WindowStyle Hidden ping.exe -ArgumentList '-n','120','127.0.0.1'; \
             Set-Content -LiteralPath '{}' -Value $p.Id; Write-Output done",
            marker.display()
        );
        let out = run_process(powershell_command(&script)).unwrap();
        assert!(String::from_utf8_lossy(&out.stdout).contains("done"));
        let grandchild = read_pid(&marker);
        // Give a (wrongly) kill-on-close job time to end it, then expect it alive.
        let survived = !ends_within(grandchild, Duration::from_millis(1500));
        // Clean up the test's own descendant either way.
        #[cfg(windows)]
        {
            use windows::Win32::Foundation::CloseHandle;
            use windows::Win32::System::Threading::{
                OpenProcess, TerminateProcess, PROCESS_TERMINATE,
            };
            if let Ok(handle) = unsafe { OpenProcess(PROCESS_TERMINATE, false, grandchild) } {
                let _ = unsafe { TerminateProcess(handle, 1) };
                let _ = unsafe { CloseHandle(handle) };
            }
        }
        assert!(
            survived,
            "success path must clear kill-on-close so detached descendants survive"
        );
    }

    #[test]
    fn run_without_kill_tree_gets_no_job_and_is_not_suspended() {
        let spec = ProcessRunSpec {
            kill_tree: false,
            ..powershell_command("Write-Output plain")
        };
        let out = run_process(spec).unwrap();
        assert!(String::from_utf8_lossy(&out.stdout).contains("plain"));
    }

    #[test]
    fn tree_kill_uses_a_suspended_job_object_and_never_taskkill() {
        let source = include_str!("process_runner.rs");
        let production = source.split("#[cfg(test)]").next().unwrap();
        assert!(production.len() < source.len(), "test marker found");
        assert!(!production.to_ascii_lowercase().contains("taskkill.exe"));
        assert!(!production.contains("kill_child_tree"));
        for needle in [
            "CREATE_SUSPENDED",
            "AssignProcessToJobObject",
            "JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE",
            "TerminateJobObject",
            "ResumeThread",
            "release_on_close",
        ] {
            assert!(production.contains(needle), "missing {needle}");
        }
        // The child must join the job before it runs; both drains start before any stdin
        // write, and the write runs off the caller thread so the deadline bounds it.
        let runner = production.split("pub fn run_process(").nth(1).unwrap();
        let suspend = runner.find("suspend_for_job(").unwrap();
        let spawn = runner.find(".spawn()").unwrap();
        let start = runner.find("start_in_tree(").unwrap();
        let drain_out = runner.find("spawn_drain(stdout").unwrap();
        let drain_err = runner.find("spawn_drain(stderr").unwrap();
        let deadline = runner.find("wait_with_deadline(").unwrap();
        let stdin = runner.find("write_child_stdin(").unwrap();
        assert!(suspend < spawn && spawn < start, "job before run");
        assert!(
            start < drain_out && start < drain_err,
            "drains start after the job"
        );
        assert!(
            drain_out < stdin && drain_err < stdin,
            "stdout/stderr drains must start before stdin is written (pipe deadlock)"
        );
        assert!(
            stdin < deadline,
            "stdin writer starts before the deadline wait so the wait bounds it"
        );
        assert!(
            !runner.contains("write_child_stdin(&mut child, stdin)"),
            "stdin must not be written inline on the caller thread"
        );
        let around = &runner[stdin.saturating_sub(300)..stdin];
        assert!(
            around.contains("spawn"),
            "stdin write must run on its own thread: {around}"
        );
    }

    #[test]
    fn round6_child_echoing_large_stdin_to_stdout_does_not_deadlock() {
        // Pass-through child: reads stdin while writing stdout. With 2 MiB in and out,
        // both pipes fill unless stdout is drained while stdin is still being written.
        let input: Vec<u8> = (0..2 * 1024 * 1024)
            .map(|i| b'a' + (i % 26) as u8)
            .collect();
        let expected = input.clone();
        let spec = ProcessRunSpec {
            stdin: Some(input),
            timeout: Duration::from_secs(20),
            stdout_cap: 8 * 1024 * 1024,
            ..powershell_command(
                "[Console]::OpenStandardInput().CopyTo([Console]::OpenStandardOutput())",
            )
        };
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let _ = tx.send(run_process(spec));
        });
        let result = rx
            .recv_timeout(Duration::from_secs(60))
            .expect("deadlock: run_process hung writing stdin while the child blocked on stdout");
        let out = result.expect("echo child must complete with its full output");
        assert_eq!(out.stdout_total_bytes, expected.len() as u64);
        assert!(!out.stdout_truncated);
        assert_eq!(out.stdout, expected);
    }

    #[test]
    fn round6_stuck_stdin_writer_is_bounded_by_the_deadline() {
        // Child never reads stdin and never exits: a big stdin write blocks forever.
        // The deadline must still fire and kill the tree.
        let spec = ProcessRunSpec {
            stdin: Some(vec![b'x'; 4 * 1024 * 1024]),
            timeout: Duration::from_secs(2),
            ..powershell_command("Start-Sleep -Seconds 120")
        };
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let _ = tx.send(run_process(spec));
        });
        let result = rx
            .recv_timeout(Duration::from_secs(30))
            .expect("deadlock: deadline did not bound a blocked stdin write");
        assert!(
            matches!(result, Err(ProcessRunError::Timeout { .. })),
            "expected deadline timeout, got {result:?}"
        );
    }

    #[test]
    fn timeout_tree_kill_runs_before_direct_child_kill() {
        let source = include_str!("process_runner.rs");
        let cleanup_body = source
            .split("fn handle_timeout_with_cleanup(")
            .nth(1)
            .expect("shared timeout/status cleanup function must exist")
            .split("fn cleanup_reason(")
            .next()
            .expect("cleanup function must end before reason formatter");
        let tree_kill = cleanup_body
            .find("tree.terminate()")
            .expect("tree termination must remain in shared cleanup path");
        let direct_kill = cleanup_body
            .find("child.kill()")
            .expect("direct child termination must remain in shared cleanup path");
        assert!(
            cleanup_body.contains("tree.and_then") && tree_kill < direct_kill,
            "when requested, shared cleanup must attempt tree termination before direct child kill"
        );
    }
}
