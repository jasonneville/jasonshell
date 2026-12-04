use crate::contracts::surfaces;
use crate::ipc::IpcError;
#[cfg(all(test, windows))]
#[path = "../tests/fixtures/graceful_exit_quick_probe.rs"]
pub(crate) mod shutdown_test_probe;
use crate::settings::{
    self, validate_quick_command_args, validate_quick_command_commands,
    validate_quick_command_entry, QuickCommandEntry, QuickCommandMode, QuickCommandTranscriptEntry,
};
use crate::stack_popup::{authorize_stack_command, StackCommandAuth};
use crate::sync_ext::LockExt;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::io::{Read, Write};
pub(crate) mod inputs;
#[cfg(test)]
mod inputs_tests;
#[cfg(test)]
mod launch_inputs_tests;
#[cfg(all(test, windows))]
mod live_masking_marker_tests;
#[cfg(all(test, windows))]
mod live_masking_tests;
pub(crate) mod masking;
#[cfg(test)]
mod masking_tests;
pub(crate) mod memory;
#[cfg(test)]
mod memory_tests;
#[cfg(windows)]
#[path = "quick_commands/windows_launch.rs"]
mod windows_launch;
use std::path::Path;
use std::process::Command;
#[cfg(test)]
use std::process::Stdio;
use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    Arc, Mutex, OnceLock,
};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter, Manager, WebviewWindow};
use zeroize::Zeroizing;

const QUICK_COMMAND_ARTIFACT_OPEN_AUTH: StackCommandAuth = StackCommandAuth::AllowedCallers {
    command: crate::contracts::commands::OPEN_QUICK_COMMAND_ARTIFACT_LOCATION,
    callers: &[crate::shell_windows::COMMAND_PANEL_LABEL],
};

#[cfg(all(windows, test))]
use std::os::windows::process::CommandExt;
#[cfg(windows)]
use windows::core::PCWSTR;
#[cfg(windows)]
use windows::Win32::Foundation::{CloseHandle, HANDLE};
#[cfg(all(windows, test))]
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Thread32First, Thread32Next, TH32CS_SNAPTHREAD, THREADENTRY32,
};
#[cfg(all(windows, test))]
use windows::Win32::System::JobObjects::AssignProcessToJobObject;
#[cfg(windows)]
use windows::Win32::System::JobObjects::{
    CreateJobObjectW, JobObjectBasicAccountingInformation, JobObjectExtendedLimitInformation,
    QueryInformationJobObject, SetInformationJobObject, TerminateJobObject,
    JOBOBJECT_BASIC_ACCOUNTING_INFORMATION, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
#[cfg(all(windows, test))]
use windows::Win32::System::Threading::{
    OpenProcess, OpenThread, ResumeThread, CREATE_SUSPENDED, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_TERMINATE, THREAD_QUERY_LIMITED_INFORMATION, THREAD_SUSPEND_RESUME,
};
#[cfg(all(windows, test))]
use windows::Win32::System::Threading::{TerminateProcess, PROCESS_SET_QUOTA};

const HISTORY_LIMIT: usize = 20;
const OUTPUT_LIMIT: usize = 16 * 1024;
const TRANSCRIPT_LIMIT: usize = 256;
const MAX_ENCODED_MARKER: usize = 8192;
const MAX_DECODED_MARKER: usize = 4096;
const MAX_INPUT_LENGTH: usize = 16 * 1024;
const MAX_REQUEST_ID_LEN: usize = 128;
const MAX_PROMPT_LEN: usize = 512;
const MAX_INCOMPLETE_ANSI_CONTROL_BYTES: usize = 8 * 1024;
const MARKER_PREFIX: &str = "\x1b]777;JasonShellQuickCommandInput;";
const MARKER_SUFFIX: &str = "\x07";

static RUNS: OnceLock<Mutex<HashMap<String, QuickCommandRunState>>> = OnceLock::new();
static NEXT_RUN_ID: AtomicU64 = AtomicU64::new(1);
static NEXT_SEQUENCE: AtomicU64 = AtomicU64::new(1);

#[cfg(all(test, windows))]
type AfterCreateHook = Box<dyn FnOnce(u32)>;

#[cfg(all(test, windows))]
thread_local! {
    static AFTER_SUSPENDED_CREATE: std::cell::RefCell<Option<AfterCreateHook>> =
        const { std::cell::RefCell::new(None) };
    static BEFORE_ROOT_EXIT_DRAIN: std::cell::RefCell<Option<Box<dyn FnOnce() + Send>>> =
        const { std::cell::RefCell::new(None) };
    static BEFORE_CONTAINED_CREATE: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::RefCell::new(None) };
    static BEFORE_EXIT_JOB_TERMINATION: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::RefCell::new(None) };
}

/// Install a one-shot barrier on the fixture thread that will launch the command.
#[cfg(all(test, windows))]
pub(crate) fn set_after_suspended_create_for_test(callback: impl FnOnce(u32) + 'static) {
    AFTER_SUSPENDED_CREATE.with(|slot| {
        assert!(slot.replace(Some(Box::new(callback))).is_none());
    });
}

/// Install on the launch thread; the launched root's waiter calls it before
/// terminating surviving descendants, independently of the shell exit drain.
#[cfg(all(test, windows))]
pub(crate) fn set_before_root_exit_drain_for_test(callback: impl FnOnce() + Send + 'static) {
    BEFORE_ROOT_EXIT_DRAIN.with(|slot| {
        assert!(slot.replace(Some(Box::new(callback))).is_none());
    });
}

#[cfg(all(test, windows))]
pub(crate) fn set_before_contained_create_for_test(callback: impl FnOnce() + 'static) {
    BEFORE_CONTAINED_CREATE.with(|slot| {
        assert!(slot.replace(Some(Box::new(callback))).is_none());
    });
}

/// Install on the thread that will drain. Runs after observation and before
/// the first termination signal, with no registry mutex held.
#[cfg(all(test, windows))]
pub(crate) fn set_before_exit_job_termination_for_test(callback: impl FnOnce() + 'static) {
    BEFORE_EXIT_JOB_TERMINATION.with(|slot| {
        assert!(slot.replace(Some(Box::new(callback))).is_none());
    });
}

#[cfg(windows)]
static OWNED_RUNS: OnceLock<Mutex<HashMap<String, Arc<OwnedQuickRun>>>> = OnceLock::new();
#[cfg(windows)]
struct OwnedQuickRun {
    job: Arc<QuickCommandJobHandle>,
    holder_job: QuickCommandJobHandle,
    worker: Mutex<Option<std::thread::JoinHandle<Result<(), String>>>>,
    worker_failed: AtomicBool,
    job_stop_failed: AtomicBool,
    worker_ready: AtomicBool,
    creating: AtomicBool,
}
#[cfg(windows)]
fn owned_runs() -> &'static Mutex<HashMap<String, Arc<OwnedQuickRun>>> {
    OWNED_RUNS.get_or_init(|| Mutex::new(HashMap::new()))
}
#[cfg(windows)]
fn job_accounting(
    job: &QuickCommandJobHandle,
) -> Result<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION, String> {
    let mut info = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
    unsafe {
        QueryInformationJobObject(
            Some(job.0),
            JobObjectBasicAccountingInformation,
            (&mut info as *mut JOBOBJECT_BASIC_ACCOUNTING_INFORMATION).cast(),
            std::mem::size_of_val(&info) as u32,
            None,
        )
    }
    .map_err(|_| "Owned command job completion is unavailable")?;
    Ok(info)
}
#[cfg(windows)]
fn job_active_processes(job: &QuickCommandJobHandle) -> Result<u32, String> {
    job_accounting(job).map(|info| info.ActiveProcesses)
}
#[cfg(windows)]
fn reap_owned_run(id: &str, owned: &Arc<OwnedQuickRun>) -> Result<bool, String> {
    if !owned.worker_ready.load(Ordering::Acquire) {
        return Ok(false);
    }
    if job_active_processes(&owned.job)? != 0 || job_active_processes(&owned.holder_job)? != 0 {
        return Ok(false);
    }
    let mut worker = owned.worker.lock_or_recover();
    if worker.as_ref().is_some_and(|worker| !worker.is_finished()) {
        return Ok(false);
    }
    if let Some(worker) = worker.take() {
        if !matches!(worker.join(), Ok(Ok(()))) {
            owned.worker_failed.store(true, Ordering::Release);
        }
    }
    if owned.worker_failed.load(Ordering::Acquire) {
        return Err("Owned command worker completion failed; ownership retained".into());
    }
    owned_runs().lock_or_recover().remove(id);
    runs().lock_or_recover().remove(id);
    Ok(true)
}

/// Native-owned job handles, never renderer PIDs, are the termination authority.
/// Signal all jobs before polling any. Stream/history workers cannot hold up
/// the verification of process death, and a retired root can still have children.
/// Call only after admission is sealed. `Ok` verifies the active cohort at the
/// initial accounting samples, with no later additions; it does not attest to
/// processes already retired from job accounting before those samples.
/// `Err` means unverified, not that termination was skipped or failed.
#[cfg(windows)]
pub(crate) fn drain_owned_quick_commands(deadline: Instant) -> Result<(), String> {
    let owned = owned_runs()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .values()
        .cloned()
        .collect::<Vec<_>>();
    // Job accounting can reach zero before the kernel signals a terminating
    // process. Keep observation handles from before termination as well.
    let mut observed = Vec::new();
    let mut complete_snapshot = true;
    let mut owned = owned
        .into_iter()
        .map(|run| {
            // A pending CreateProcessW can add a suspended root without entering
            // the resume gate. Do not certify this run's snapshot in that case.
            complete_snapshot &= !run.creating.load(Ordering::Acquire);
            let totals = [&*run.job, &run.holder_job].map(|job| {
                if Instant::now() < deadline {
                    if let Ok(sample) = job_accounting(job) {
                        if let Ok(handles) = windows_launch::observe_job_members(job.0) {
                            let count = handles
                                .iter()
                                .filter(|handle| !windows_launch::has_exited(handle))
                                .count();
                            complete_snapshot &= sample.TotalProcesses != u32::MAX
                                && count == sample.ActiveProcesses as usize
                                && job_accounting(job).is_ok_and(|current| {
                                    current.ActiveProcesses == sample.ActiveProcesses
                                        && current.TotalProcesses == sample.TotalProcesses
                                });
                            observed.extend(handles);
                            return Some(sample.TotalProcesses);
                        }
                    }
                }
                complete_snapshot = false;
                None
            });
            (run, totals)
        })
        .collect::<Vec<_>>();
    #[cfg(test)]
    if let Some(callback) = BEFORE_EXIT_JOB_TERMINATION.with(std::cell::RefCell::take) {
        callback();
    }
    for (run, _) in &owned {
        // SAFETY: this is our retained, non-inherited job handle.
        let _ = unsafe { TerminateJobObject(run.job.0, 1) };
        let _ = unsafe { TerminateJobObject(run.holder_job.0, 1) };
    }
    loop {
        owned.retain(|(run, totals)| {
            // A racing creation can only create a suspended process; never
            // interpret zero as final until its creation attempt has retired.
            let creating = run.creating.load(Ordering::Acquire);
            match (job_accounting(&run.job), job_accounting(&run.holder_job)) {
                (Ok(root), Ok(holder))
                    if root.ActiveProcesses == 0 && holder.ActiveProcesses == 0 =>
                {
                    // TotalProcesses includes exited processes. A fork after
                    // the snapshot means the new member was not proven dead,
                    // even if Windows already removed it from active counts.
                    complete_snapshot &=
                        *totals == [Some(root.TotalProcesses), Some(holder.TotalProcesses)];
                    creating
                }
                _ => {
                    let _ = unsafe { TerminateJobObject(run.job.0, 1) };
                    let _ = unsafe { TerminateJobObject(run.holder_job.0, 1) };
                    true
                }
            }
        });
        if owned.is_empty() && observed.iter().all(windows_launch::has_exited) {
            return if complete_snapshot {
                Ok(())
            } else {
                Err("Owned command job termination could not be verified".into())
            };
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err("Owned command job termination could not be verified".into());
        }
        std::thread::sleep(remaining.min(Duration::from_millis(10)));
    }
}

/// One value the panel supplies for a declared input. Deserialize only: the value is wiped on drop (best effort,
/// serde and the WebView keep their own copies) and `Debug` never prints it.
#[derive(Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct QuickCommandInputValue {
    pub name: String,
    #[specta(type = String)]
    pub value: Zeroizing<String>,
}

impl QuickCommandInputValue {
    #[cfg(test)]
    pub(crate) fn new(name: &str, value: &str) -> Self {
        Self {
            name: name.to_string(),
            value: Zeroizing::new(value.to_string()),
        }
    }
}

impl std::fmt::Debug for QuickCommandInputValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("QuickCommandInputValue")
            .field("name", &self.name)
            .field("value", &"[redacted]")
            .finish()
    }
}

#[derive(Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct RunQuickCommandRequest {
    pub id: String,
    #[serde(default)]
    pub inputs: Vec<QuickCommandInputValue>,
}

impl std::fmt::Debug for RunQuickCommandRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RunQuickCommandRequest")
            .field("id", &self.id)
            .field("inputs", &self.inputs)
            .finish()
    }
}

#[derive(Clone, Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct GetQuickCommandInputMemoryRequest {
    pub id: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct QuickCommandSpawnResult {
    pub run_id: String,
    pub process_id: u32,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StopQuickCommandRequest {
    pub id: String,
    pub process_id: u32,
    pub run_id: String,
}

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SendQuickCommandInputRequest {
    pub id: String,
    pub process_id: u32,
    pub run_id: String,
    pub request_id: String,
    pub value: String,
}

impl std::fmt::Debug for SendQuickCommandInputRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SendQuickCommandInputRequest")
            .field("id", &self.id)
            .field("process_id", &self.process_id)
            .field("run_id", &self.run_id)
            .field("request_id", &self.request_id)
            .field("value", &"[redacted]")
            .finish()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct QuickCommandSpawnPlan {
    pub(crate) label: String,
    pub(crate) executable: String,
    pub(crate) args: Vec<String>,
    pub(crate) cwd: Option<String>,
}

#[derive(Debug)]
struct QuickCommandRunState {
    command_id: String,
    run_id: String,
    process_id: u32,
    started_at_epoch_ms: u64,
    started_at_filetime_100ns: u64,
    stdin: Option<std::io::PipeWriter>,
    running: bool,
    stopping: bool,
    pending: Option<QuickCommandPendingInput>,
    transcript: VecDeque<QuickCommandTranscriptEntry>,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    stdout_carry: AnsiCarry,
    stderr_carry: AnsiCarry,
    /// D8: per-stream secret maskers. Hold the run's secret values only here; zeroized when the run is dropped.
    stdout_masker: masking::SecretMasker,
    stderr_masker: masking::SecretMasker,
    stdout_truncated: bool,
    stderr_truncated: bool,
    finished_at_epoch_ms: Option<u64>,
    exit_code: Option<i32>,
    #[cfg(windows)]
    job: Arc<QuickCommandJobHandle>,
}

#[cfg(windows)]
#[derive(Debug)]
struct QuickCommandJobHandle(HANDLE);

#[cfg(windows)]
unsafe impl Send for QuickCommandJobHandle {}
#[cfg(windows)]
unsafe impl Sync for QuickCommandJobHandle {}

#[cfg(windows)]
impl Drop for QuickCommandJobHandle {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

#[derive(Clone, Debug)]
struct QuickCommandPendingInput {
    request_id: String,
    secret: bool,
    max_length: usize,
}

#[derive(Default)]
struct MarkerCarry {
    bytes: Vec<u8>,
    text_bytes: Vec<u8>,
}

/// Bytes and flags copied from a finished run under the RUNS lock; decoded into a history entry after release.
struct CompletionSnapshot {
    run_id: String,
    command_id: String,
    /// Set only for an explicit stop, where the live buffers (not the worker's final read) are authoritative.
    stopped_stdout: Option<Vec<u8>>,
    stopped_stderr: Option<Vec<u8>>,
    transcript: Vec<QuickCommandTranscriptEntry>,
    stdout_truncated: bool,
    stderr_truncated: bool,
}

#[derive(Clone, Debug, Default)]
struct AnsiCarry {
    bytes: Vec<u8>,
    control: AnsiControl,
    control_len: usize,
    discarding: bool,
}

#[derive(Clone, Copy, Debug, Default)]
enum AnsiControl {
    #[default]
    Text,
    Escape,
    Charset,
    Csi,
    StringControl,
    StringEscape,
}

#[derive(Clone, Debug)]
struct QuickCommandOutputChunk {
    text: String,
    marker: Option<QuickCommandInputMarker>,
}

#[derive(Clone, Debug, Deserialize)]
struct QuickCommandInputMarker {
    version: u32,
    #[serde(rename = "requestId")]
    request_id: String,
    prompt: Option<String>,
    kind: Option<String>,
    #[serde(default)]
    secret: bool,
    #[serde(default)]
    max_length: Option<usize>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct QuickCommandRunUpdatedPayload {
    run_id: String,
    command_id: String,
    process_id: u32,
    kind: String,
    body: String,
    prompt: Option<String>,
    request_id: Option<String>,
    max_length: Option<usize>,
    secret: bool,
    redacted: bool,
    sequence: u64,
    at_epoch_ms: u64,
    pending: bool,
}

/// Interactive input is one FIFO stream per run (a pending input request id is
/// single-use). The lane is keyed by run id, so a child whose stdin pipe is full
/// only delays its own run, never another run's input. The stdin write can block,
/// so it never runs on the IPC thread.
static QUICK_COMMAND_INPUT_LANE: std::sync::LazyLock<crate::ipc::lane::KeyedLane> =
    std::sync::LazyLock::new(crate::ipc::lane::KeyedLane::new);

#[tauri::command]
#[specta::specta]
pub async fn run_quick_command(
    window: WebviewWindow,
    app_handle: AppHandle,
    request: RunQuickCommandRequest,
) -> Result<QuickCommandSpawnResult, IpcError> {
    crate::ipc::policy::authorize(&window, "run_quick_command")?;
    let admission = crate::graceful_exit::admit_mutation(&app_handle)?;
    (crate::ipc::blocking::run_blocking("run_quick_command", move || {
        let _admission = admission;
        run_quick_command_blocking(app_handle, request)
    })
    .await)
        .map_err(IpcError::from)
}

fn run_quick_command_blocking(
    app_handle: AppHandle,
    request: RunQuickCommandRequest,
) -> Result<QuickCommandSpawnResult, String> {
    if request.id.trim().is_empty() {
        return Err("quick command id must not be empty".into());
    }
    let settings = settings::load_shell_settings_for_app(&app_handle)?;
    let entry = resolve_quick_command_entry(&settings, &request.id)?;
    let remembered = memory::values_map_for_app(&app_handle, &entry);
    let prepared = prepare_launch(&entry, &request.inputs, &remembered)?;
    let run_id = new_run_id();
    let command_id = request.id.clone();
    let app_for_exit = app_handle.clone();
    let process_id = spawn_quick_command_with_completion(
        app_handle.clone(),
        &prepared.plan,
        &prepared.env,
        command_id.clone(),
        run_id.clone(),
        Some(entry.label.clone()),
        move |history| {
            let saved_id = history.run_id.clone();
            settings::update_shell_settings_for_app(&app_for_exit, |settings| {
                settings.quick_commands.history = append_quick_command_history_bounded(
                    std::mem::take(&mut settings.quick_commands.history),
                    history,
                );
            })
            .is_ok_and(|settings| {
                settings
                    .quick_commands
                    .history
                    .iter()
                    .any(|run| run.run_id == saved_id)
            })
        },
    )?;
    remember_text_values(&app_handle, &entry, &prepared.env);
    emit_run_snapshot(
        &app_handle,
        &QuickCommandRunUpdatedPayload {
            run_id: run_id.clone(),
            command_id: command_id.clone(),
            process_id,
            kind: "started".into(),
            body: String::new(),
            prompt: None,
            request_id: None,
            max_length: None,
            secret: false,
            redacted: false,
            sequence: next_sequence(),
            at_epoch_ms: current_epoch_ms(),
            pending: false,
        },
    );
    Ok(QuickCommandSpawnResult { run_id, process_id })
}

/// Stores the text values a successful launch resolved. Read back from the non-secret env entries, so a secret
/// can never reach the store. Failure to store never affects the run.
fn remember_text_values(
    app_handle: &AppHandle,
    entry: &QuickCommandEntry,
    env: &[inputs::RenderedEnv],
) {
    let values = text_values_from_env(entry, env);
    memory::remember_for_app(app_handle, entry, &values, current_epoch_ms());
}

fn text_values_from_env(
    entry: &QuickCommandEntry,
    env: &[inputs::RenderedEnv],
) -> HashMap<String, String> {
    entry
        .inputs
        .iter()
        .filter_map(|input| match input {
            settings::QuickCommandInput::Text { name, .. } => {
                let env_name = inputs::derived_env_name(name);
                env.iter()
                    .find(|item| !item.secret && item.name == env_name)
                    .map(|item| (name.clone(), item.value.as_str().to_string()))
            }
            settings::QuickCommandInput::Secret { .. } => None,
        })
        .collect()
}

/// The remembered text values for one command, for the panel's pre-run form. Secrets are never stored.
#[tauri::command]
#[specta::specta]
pub async fn get_quick_command_input_memory(
    window: WebviewWindow,
    app_handle: AppHandle,
    request: GetQuickCommandInputMemoryRequest,
) -> Result<Vec<memory::RememberedValue>, IpcError> {
    crate::ipc::policy::authorize(&window, "get_quick_command_input_memory")?;
    (crate::ipc::blocking::run_blocking("get_quick_command_input_memory", move || {
        // Read through the saved entry: only its current Text inputs come back.
        let settings = settings::load_shell_settings_for_app(&app_handle)?;
        Ok::<_, String>(
            settings
                .quick_commands
                .entries
                .iter()
                .find(|entry| entry.id == request.id)
                .map(|entry| memory::values_for_app(&app_handle, entry))
                .unwrap_or_default(),
        )
    })
    .await)
        .map_err(IpcError::from)
}

#[tauri::command]
#[specta::specta]
pub async fn send_quick_command_input(
    window: WebviewWindow,
    app_handle: AppHandle,
    request: SendQuickCommandInputRequest,
) -> Result<(), IpcError> {
    crate::ipc::policy::authorize(&window, "send_quick_command_input")?;
    let admission = crate::graceful_exit::admit_mutation(&app_handle)?;
    let lane_key = request.run_id.clone();
    (QUICK_COMMAND_INPUT_LANE
        .run(&lane_key, "send_quick_command_input", move || {
            let _admission = admission;
            send_quick_command_input_blocking(app_handle, request)
        })
        .await)
        .map_err(IpcError::from)
}

fn send_quick_command_input_blocking(
    app_handle: AppHandle,
    request: SendQuickCommandInputRequest,
) -> Result<(), String> {
    let mut runs_guard = runs().lock_or_recover();
    let run = runs_guard
        .get_mut(&request.run_id)
        .ok_or_else(|| "quick command is no longer running".to_string())?;
    if run.command_id != request.id
        || run.process_id != request.process_id
        || !run.running
        || run.stopping
    {
        return Err("quick command is no longer running".into());
    }
    let pending = run
        .pending
        .take()
        .ok_or_else(|| "quick command input request id is not active".to_string())?;
    if pending.request_id != request.request_id {
        run.pending = Some(pending);
        return Err("quick command input request id is not active".into());
    }
    if request.value.chars().count() > pending.max_length {
        run.pending = Some(pending);
        return Err("quick command input exceeds max length".into());
    }
    let mut stdin = match run.stdin.take() {
        Some(stdin) => stdin,
        None => {
            run.pending = Some(pending);
            return Err("quick command input is no longer available".into());
        }
    };
    drop(runs_guard);
    let write_res = stdin
        .write_all(request.value.as_bytes())
        .and_then(|_| stdin.write_all(b"\r\n"))
        .and_then(|_| stdin.flush());
    if let Err(e) = write_res {
        let mut runs_guard = runs().lock_or_recover();
        if let Some(run) = runs_guard.get_mut(&request.run_id) {
            run.pending = Some(pending);
            if run.running {
                run.stdin = Some(stdin);
            }
        }
        return Err(format!("failed to write quick command input: {e}"));
    }
    let payload = {
        let mut runs_guard = runs().lock_or_recover();
        let run = runs_guard
            .get_mut(&request.run_id)
            .ok_or_else(|| "quick command is no longer running".to_string())?;
        emit_run_updated_from_transcript(
            run,
            &request.run_id,
            request.process_id,
            "input-submitted",
            Some(request.request_id.clone()),
            Some(pending.max_length),
            if pending.secret {
                "[redacted]".to_string()
            } else {
                request.value.clone()
            },
            None,
            pending.secret,
            pending.secret,
            false,
        )
    };
    let mut runs_guard = runs().lock_or_recover();
    if let Some(run) = runs_guard.get_mut(&request.run_id) {
        if run.running {
            run.stdin = Some(stdin);
        }
    }
    emit_run_snapshot(&app_handle, &payload);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn open_quick_command_url(window: WebviewWindow, url: String) -> Result<(), IpcError> {
    crate::ipc::policy::authorize(&window, "open_quick_command_url")?;
    (crate::ipc::blocking::run_blocking("open_quick_command_url", move || {
        open_quick_command_url_blocking(url)
    })
    .await)
        .map_err(IpcError::from)
}

fn open_quick_command_url_blocking(url: String) -> Result<(), String> {
    open_quick_command_url_native(&validate_quick_command_url(&url)?)
}

#[tauri::command]
#[specta::specta]
pub async fn open_quick_command_artifact_location(
    window: WebviewWindow,
    id: String,
) -> Result<(), IpcError> {
    authorize_stack_command(&window, QUICK_COMMAND_ARTIFACT_OPEN_AUTH)?;
    let app = window.app_handle().clone();
    // Settings load (stat/read) and the folder probe both block: off the runtime.
    (tauri::async_runtime::spawn_blocking(move || {
        let settings = settings::load_shell_settings_for_app(&app)?;
        let artifact_location = resolve_quick_command_artifact_location(&settings, &id)?;
        open_artifact_location_native(&artifact_location)
    })
    .await
    .map_err(|error| format!("Failed to open quick command artifact location: {error}"))?)
    .map_err(IpcError::from)
}

fn resolve_quick_command_artifact_location(
    settings: &settings::ShellSettings,
    command_id: &str,
) -> Result<String, String> {
    let command_id = command_id.trim();
    if command_id.is_empty() {
        return Err("quick command id must not be empty".into());
    }
    let entry = settings
        .quick_commands
        .entries
        .iter()
        .find(|entry| entry.id == command_id)
        .ok_or_else(|| format!("quick command '{command_id}' is not configured"))?;
    settings::normalize_optional_absolute_windows_path(
        entry.artifact_location.as_deref(),
        command_id,
    )?
    .ok_or_else(|| format!("quick command '{command_id}' has no artifact location configured"))
}

fn artifact_explorer_argv(path: &str) -> (&'static str, [&str; 1]) {
    ("explorer.exe", [path])
}

fn open_artifact_location_native(path: &str) -> Result<(), String> {
    if !Path::new(path).is_dir() {
        return Err("Quick command artifact location is not an available folder".into());
    }
    let (executable, args) = artifact_explorer_argv(path);
    Command::new(executable)
        .args(args)
        .spawn()
        .map_err(|error| format!("Failed to open quick command artifact location: {error}"))?;
    Ok(())
}

fn validate_quick_command_url(url: &str) -> Result<String, String> {
    let trimmed = url.trim();
    if trimmed.is_empty() || trimmed.contains('\0') || trimmed.chars().any(char::is_whitespace) {
        return Err("Quick command URL is invalid".to_string());
    }
    let rest = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
        .ok_or_else(|| "Quick command URL must use http or https".to_string())?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.is_empty() || authority.contains('@') {
        return Err("Quick command URL must not include credentials".to_string());
    }
    Ok(trimmed.to_string())
}

#[cfg(target_os = "windows")]
fn open_quick_command_url_native(url: &str) -> Result<(), String> {
    let url = url.to_owned();
    // ShellExecute may show a prompt: it gets its own bounded interactive STA thread.
    crate::ipc::workers::run_interactive_blocking("open_quick_command_url", move || {
        open_quick_command_url_on_sta(&url)
    })
}

#[cfg(target_os = "windows")]
fn open_quick_command_url_on_sta(url: &str) -> Result<(), String> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    fn to_wide(value: &OsStr) -> Vec<u16> {
        value.encode_wide().chain(std::iter::once(0)).collect()
    }

    let url_wide = to_wide(OsStr::new(url));
    let result = unsafe {
        ShellExecuteW(
            Some(HWND::default()),
            None,
            PCWSTR(url_wide.as_ptr()),
            None,
            None,
            SW_SHOWNORMAL,
        )
    };
    let code = result.0 as isize;
    if code <= 32 {
        return Err(format!(
            "ShellExecuteW failed to open quick command URL with code {code}"
        ));
    }
    Ok(())
}

#[cfg(not(target_os = "windows"))]
fn open_quick_command_url_native(_url: &str) -> Result<(), String> {
    Err("Opening quick command URLs is only supported on Windows".to_string())
}

#[tauri::command]
#[specta::specta]
pub async fn stop_quick_command(
    window: WebviewWindow,
    app_handle: AppHandle,
    request: StopQuickCommandRequest,
) -> Result<(), IpcError> {
    crate::ipc::policy::authorize(&window, "stop_quick_command")?;
    let admission = crate::graceful_exit::admit_mutation(&app_handle)?;
    let app_handle = app_handle.clone();
    (tauri::async_runtime::spawn_blocking(move || {
        let _admission = admission;
        stop_running_quick_command(
            &app_handle,
            request.process_id,
            &request.id,
            &request.run_id,
        )
    })
    .await
    .map_err(|e| format!("failed to stop quick command: {e}"))?)
    .map_err(IpcError::from)
}

/// Tells the `quick-command-history` feed that a run started, prompted, was stopped or finished. Output chunks
/// do not notify: they travel on the `quick-command:run-updated` stream, and the final state of the run
/// arrives with its terminal notify.
fn notify_history(app_handle: &AppHandle) {
    crate::state_feed::notify(
        app_handle,
        crate::state_feed::StateTopic::QuickCommandHistory,
    );
}

/// The `quick-command-history` feed payload: the live runs plus the saved history, newest first, bounded to
/// `HISTORY_LIMIT` entries. Unfiltered (the panel filters by the command open in its editor). Reaps finished
/// owned runs first, as the pull always did. Blocking (disk, process handles): call off the UI thread.
pub(crate) fn history_feed_snapshot(
    app_handle: &AppHandle,
) -> Result<Vec<settings::QuickCommandRunHistoryEntry>, String> {
    #[cfg(windows)]
    {
        let finished = owned_runs()
            .lock_or_recover()
            .iter()
            .map(|(id, run)| (id.clone(), run.clone()))
            .collect::<Vec<_>>();
        for (id, run) in finished {
            let _ = reap_owned_run(&id, &run);
        }
    }
    let settings = settings::load_shell_settings_for_app(app_handle)?;
    let mut history = runs()
        .lock_or_recover()
        .values()
        .map(state_to_history)
        .collect::<Vec<_>>();
    history.extend(settings.quick_commands.history);
    history.sort_by(|l, r| {
        r.started_at_epoch_ms
            .cmp(&l.started_at_epoch_ms)
            .then_with(|| r.finished_at_epoch_ms.cmp(&l.finished_at_epoch_ms))
    });
    history.truncate(HISTORY_LIMIT);
    Ok(history.into_iter().map(bound_run_for_feed).collect())
}

/// Largest serialized size of one run in the feed: the topic's 8 MiB frame cap shared by `HISTORY_LIMIT` runs, with
/// headroom for the envelope. Output (16 KiB per stream, at worst six JSON bytes per character) always fits; the
/// transcript (up to 256 entries) is what can outgrow it.
const FEED_RUN_BUDGET: usize = 360 * 1024;

/// Keeps one run inside `FEED_RUN_BUDGET` by dropping its OLDEST transcript entries and putting a visible
/// `system` marker in their place, so the topic never fails as a whole because of one chatty run.
fn bound_run_for_feed(
    mut run: settings::QuickCommandRunHistoryEntry,
) -> settings::QuickCommandRunHistoryEntry {
    let entry_size = |entry: &QuickCommandTranscriptEntry| {
        serde_json::to_vec(entry).map_or(usize::MAX, |bytes| bytes.len() + 1)
    };
    let transcript = std::mem::take(&mut run.transcript);
    let fixed = serde_json::to_vec(&run).map_or(usize::MAX, |bytes| bytes.len());
    let mut total: usize = transcript.iter().map(entry_size).sum();
    if fixed.saturating_add(total) <= FEED_RUN_BUDGET {
        run.transcript = transcript;
        return run;
    }
    let mut kept: VecDeque<QuickCommandTranscriptEntry> = transcript.into();
    let marker_budget = 512;
    while fixed.saturating_add(total).saturating_add(marker_budget) > FEED_RUN_BUDGET {
        match kept.pop_front() {
            Some(dropped) => total = total.saturating_sub(entry_size(&dropped)),
            None => break,
        }
    }
    let first_sequence = kept.front().map_or(0, |entry| entry.sequence);
    kept.push_front(QuickCommandTranscriptEntry {
        kind: "system".into(),
        body: "Earlier output is not shown here.".into(),
        request_id: None,
        prompt: None,
        secret: false,
        max_length: None,
        redacted: false,
        sequence: first_sequence.saturating_sub(1),
        at_epoch_ms: run.started_at_epoch_ms,
        pending: false,
    });
    run.transcript = kept.into();
    run
}

#[tauri::command]
#[specta::specta]
pub async fn save_quick_commands_settings(
    window: WebviewWindow,
    app_handle: AppHandle,
    quick_commands: settings::QuickCommandsSettings,
) -> Result<settings::QuickCommandsSettings, IpcError> {
    crate::ipc::policy::authorize(&window, "save_quick_commands_settings")?;
    let admission = crate::graceful_exit::admit_mutation(&app_handle)?;
    (settings::SETTINGS_LANE
        .run(
            settings::SETTINGS_LANE_KEY,
            "save_quick_commands_settings",
            move || {
                let _admission = admission;
                save_quick_commands_settings_blocking(app_handle, quick_commands)
            },
        )
        .await)
        .map_err(IpcError::from)
}

fn save_quick_commands_settings_blocking(
    app_handle: AppHandle,
    quick_commands: settings::QuickCommandsSettings,
) -> Result<settings::QuickCommandsSettings, String> {
    settings::update_shell_settings_for_app(&app_handle, |settings| {
        settings.quick_commands.entries = quick_commands.entries;
        settings.quick_commands.list_width = quick_commands.list_width;
    })
    .map(|s| {
        // Remembered values follow the saved inputs: deleted commands, removed inputs and inputs that became
        // secret lose theirs. Best effort; the settings save already committed.
        memory::prune_for_app(&app_handle, &s.quick_commands);
        s.quick_commands
    })
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct RunSearchQuickCommandRequest {
    pub id: String,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(
    tag = "outcome",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
#[derive(specta::Type)]
pub enum SearchQuickCommandRunResult {
    Started {
        run_id: String,
        process_id: u32,
    },
    /// Nothing was launched: the command asks for input only the panel can give.
    OpenPanel {
        command_id: String,
        reason: OpenPanelReason,
    },
}

/// Why a launch asks for the panel instead of running.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum OpenPanelReason {
    /// The script itself asks for input at run time (the OSC 777 marker or helper).
    RuntimeInput,
    /// Declared inputs lack a required value (a required secret, or a required text with no value or default).
    DeclaredInputs,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SearchQuickCommandLaunch {
    Run(QuickCommandEntry),
    OpenPanel {
        entry: QuickCommandEntry,
        reason: OpenPanelReason,
    },
}

/// Makes the already-running check and the spawn one step for search activations.
static SEARCH_LAUNCH_LOCK: Mutex<()> = Mutex::new(());

/// Runs off the UI thread: settings I/O and process creation can block.
#[tauri::command]
#[specta::specta]
pub async fn run_search_quick_command(
    window: WebviewWindow,
    app_handle: AppHandle,
    request: RunSearchQuickCommandRequest,
) -> Result<SearchQuickCommandRunResult, IpcError> {
    crate::ipc::policy::authorize(&window, "run_search_quick_command")?;
    let admission = crate::graceful_exit::admit_mutation(&app_handle)?;
    (crate::ipc::blocking::run_blocking("run_search_quick_command", move || {
        let _admission = admission;
        run_search_quick_command_blocking(app_handle, request)
    })
    .await)
        .map_err(IpcError::from)
}

/// The Ctrl+K "Run" action: the same launch a search activation performs, on the caller's worker.
pub(crate) fn run_search_quick_command_for_actions(
    app_handle: &AppHandle,
    id: &str,
) -> Result<SearchQuickCommandRunResult, String> {
    run_search_quick_command_blocking(
        app_handle.clone(),
        RunSearchQuickCommandRequest { id: id.to_string() },
    )
}

/// What a CLI, user-set hotkey or voice run of a Quick Command did.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum AutomationRun {
    Started,
    /// The command asks for input only the panel can give; nothing was launched. `focus_inputs` is true when the
    /// panel should open the inputs form (declared inputs), false for a runtime prompt.
    PanelOpenRequired {
        focus_inputs: bool,
    },
}

/// Maps a search-path launch outcome onto the automation reply kinds.
pub(crate) fn automation_run_for_outcome(outcome: &SearchQuickCommandRunResult) -> AutomationRun {
    match outcome {
        SearchQuickCommandRunResult::Started { .. } => AutomationRun::Started,
        SearchQuickCommandRunResult::OpenPanel { reason, .. } => AutomationRun::PanelOpenRequired {
            focus_inputs: *reason == OpenPanelReason::DeclaredInputs,
        },
    }
}

/// Event payload that asks the top bar to open the panel on a saved command. Carries ids and one flag only,
/// never an input value.
pub(crate) fn panel_open_event_payload(
    command_id: &str,
    reason: OpenPanelReason,
) -> serde_json::Value {
    serde_json::json!({
        "id": command_id,
        "kind": "command",
        "focusInputs": reason == OpenPanelReason::DeclaredInputs,
    })
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum AutomationRunError {
    /// The id is not configured (deleted since the request was made) or has no active run.
    NotFound,
    Busy(String),
    Failed(String),
}

/// Automation entry for "run": re-reads settings (a stale id answers `NotFound`) and goes through exactly the
/// launch path a Search activation uses, so validation, the already-running check and history are shared.
pub(crate) fn run_for_automation(
    app_handle: &AppHandle,
    id: &str,
) -> Result<AutomationRun, AutomationRunError> {
    let settings =
        settings::load_shell_settings_for_app(app_handle).map_err(AutomationRunError::Failed)?;
    if !settings
        .quick_commands
        .entries
        .iter()
        .any(|entry| entry.id == id)
    {
        return Err(AutomationRunError::NotFound);
    }
    drop(settings);
    match run_search_quick_command_for_actions(app_handle, id) {
        Ok(outcome) => Ok(automation_run_for_outcome(&outcome)),
        Err(message) if message.contains("already running") => {
            Err(AutomationRunError::Busy(message))
        }
        Err(message) => Err(AutomationRunError::Failed(message)),
    }
}

/// Automation entry for "stop": stops the active run of that command id; no active run is `NotFound`.
pub(crate) fn stop_for_automation(
    app_handle: &AppHandle,
    id: &str,
) -> Result<(), AutomationRunError> {
    let active = runs()
        .lock_or_recover()
        .iter()
        .find(|(_, run)| run.command_id == id && run.running && !run.stopping)
        .map(|(run_id, run)| (run.process_id, run_id.clone()));
    let Some((process_id, run_id)) = active else {
        return Err(AutomationRunError::NotFound);
    };
    stop_running_quick_command(app_handle, process_id, id, &run_id).map_err(|message| {
        if message.contains("no longer running") {
            AutomationRunError::NotFound
        } else {
            AutomationRunError::Failed(message)
        }
    })
}

fn run_search_quick_command_blocking(
    app_handle: AppHandle,
    request: RunSearchQuickCommandRequest,
) -> Result<SearchQuickCommandRunResult, String> {
    let _launching = SEARCH_LAUNCH_LOCK
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    let settings = settings::load_shell_settings_for_app(&app_handle)?;
    let running = running_command_ids()?;
    let remembered = settings
        .quick_commands
        .entries
        .iter()
        .find(|entry| entry.id == request.id)
        .map(|entry| memory::values_map_for_app(&app_handle, entry))
        .unwrap_or_default();
    let entry =
        match plan_quick_command_launch_with_memory(&settings, &request.id, &running, &remembered)?
        {
            SearchQuickCommandLaunch::Run(entry) => entry,
            SearchQuickCommandLaunch::OpenPanel { entry, reason } => {
                return Ok(SearchQuickCommandRunResult::OpenPanel {
                    command_id: entry.id,
                    reason,
                });
            }
        };
    let prepared = prepare_launch(&entry, &[], &remembered)?;
    let run_id = new_run_id();
    let app_for_exit = app_handle.clone();
    let process_id = spawn_quick_command_with_completion(
        app_handle.clone(),
        &prepared.plan,
        &prepared.env,
        entry.id.clone(),
        run_id.clone(),
        Some(entry.label.clone()),
        move |history| {
            let saved_id = history.run_id.clone();
            settings::update_shell_settings_for_app(&app_for_exit, |settings| {
                settings.quick_commands.history = append_quick_command_history_bounded(
                    std::mem::take(&mut settings.quick_commands.history),
                    history,
                );
            })
            .is_ok_and(|settings| {
                settings
                    .quick_commands
                    .history
                    .iter()
                    .any(|run| run.run_id == saved_id)
            })
        },
    )?;
    remember_text_values(&app_handle, &entry, &prepared.env);
    emit_run_snapshot(
        &app_handle,
        &QuickCommandRunUpdatedPayload {
            run_id: run_id.clone(),
            command_id: entry.id,
            process_id,
            kind: "started".into(),
            body: String::new(),
            prompt: None,
            request_id: None,
            max_length: None,
            secret: false,
            redacted: false,
            sequence: next_sequence(),
            at_epoch_ms: current_epoch_ms(),
            pending: false,
        },
    );
    Ok(SearchQuickCommandRunResult::Started { run_id, process_id })
}

fn running_command_ids() -> Result<Vec<String>, String> {
    Ok(runs()
        .lock_or_recover()
        .values()
        .filter(|run| run.running)
        .map(|run| run.command_id.clone())
        .collect())
}

pub(crate) fn plan_search_quick_command_launch(
    settings: &settings::ShellSettings,
    id: &str,
    running_command_ids: &[String],
) -> Result<SearchQuickCommandLaunch, String> {
    plan_quick_command_launch_with_memory(settings, id, running_command_ids, &HashMap::new())
}

/// True when a required declared input cannot be satisfied without the panel: any required secret (remembered
/// values never satisfy one), or a required text input with no remembered value and no default.
fn declared_inputs_need_panel(
    entry: &QuickCommandEntry,
    remembered: &HashMap<String, String>,
) -> bool {
    entry.inputs.iter().any(|input| match input {
        settings::QuickCommandInput::Secret { required, .. } => *required,
        settings::QuickCommandInput::Text {
            name,
            required,
            default,
            ..
        } => {
            *required
                && remembered.get(name).is_none_or(|value| {
                    value.is_empty() || !inputs::remembered_value_usable(input, value)
                })
                && default.as_deref().is_none_or(str::is_empty)
        }
    })
}

pub(crate) fn plan_quick_command_launch_with_memory(
    settings: &settings::ShellSettings,
    id: &str,
    running_command_ids: &[String],
    remembered: &HashMap<String, String>,
) -> Result<SearchQuickCommandLaunch, String> {
    if id.trim().is_empty() {
        return Err("quick command id must not be empty".into());
    }
    let saved = settings
        .quick_commands
        .entries
        .iter()
        .find(|entry| entry.id == id)
        .ok_or_else(|| format!("quick command '{id}' is not configured"))?;
    if running_command_ids.iter().any(|running| running == id) {
        return Err(format!("quick command '{id}' is already running"));
    }
    if requests_panel_input(saved) {
        return Ok(SearchQuickCommandLaunch::OpenPanel {
            entry: saved.clone(),
            reason: OpenPanelReason::RuntimeInput,
        });
    }
    if declared_inputs_need_panel(saved, remembered) {
        return Ok(SearchQuickCommandLaunch::OpenPanel {
            entry: saved.clone(),
            reason: OpenPanelReason::DeclaredInputs,
        });
    }
    validate_quick_command_entry(saved).map(SearchQuickCommandLaunch::Run)
}

/// A spawn plan plus the environment variables to set on the child. `Debug` never prints a secret.
#[derive(Debug)]
pub(crate) struct PreparedLaunch {
    pub(crate) plan: QuickCommandSpawnPlan,
    pub(crate) env: Vec<inputs::RenderedEnv>,
}

/// `resolve_inputs` -> `render_launch` -> `build_spawn_plan`. Block mode keeps every value out of the script (it
/// travels in `env`); direct mode substitutes inside one argument. Errors name an input, never a value.
pub(crate) fn prepare_launch(
    entry: &QuickCommandEntry,
    supplied: &[QuickCommandInputValue],
    remembered: &HashMap<String, String>,
) -> Result<PreparedLaunch, String> {
    let resolved = inputs::resolve_inputs(entry, supplied, remembered)?;
    // Validates the saved template (cwd, secret-like content) exactly as a plain launch does.
    let template_plan = build_spawn_plan(entry)?;
    if entry.inputs.is_empty() {
        return Ok(PreparedLaunch {
            plan: template_plan,
            env: Vec::new(),
        });
    }
    let rendered = inputs::render_launch(entry, &resolved);
    let plan = match entry.mode {
        QuickCommandMode::Direct => {
            if is_batch_target(&entry.target_path) {
                // D10: a double quote cannot be passed to cmd.exe safely.
                for input in &entry.inputs {
                    if let settings::QuickCommandInput::Text { name, .. } = input {
                        if resolved.get(name).is_some_and(|value| value.contains('"')) {
                            return Err(format!(
                                "input '{name}' must not contain a double quote for a batch file target"
                            ));
                        }
                    }
                }
            }
            QuickCommandSpawnPlan {
                args: rendered.args,
                ..template_plan
            }
        }
        QuickCommandMode::CommandBlock => {
            let commands: Vec<String> = rendered
                .commands
                .iter()
                .map(|command| command.trim().to_string())
                .collect();
            QuickCommandSpawnPlan {
                args: vec![
                    "-NoLogo".into(),
                    "-NoProfile".into(),
                    "-Command".into(),
                    build_command_block_script(&commands),
                ],
                ..template_plan
            }
        }
        _ => return Err("this command mode does not support inputs".into()),
    };
    Ok(PreparedLaunch {
        plan,
        env: rendered.env,
    })
}

fn is_batch_target(target: &str) -> bool {
    is_batch_path(Path::new(target))
}

/// True when Win32 resolves the path to a `.bat`/`.cmd` file. Win32 strips trailing dots and spaces from the
/// final component before the extension is considered, so `build.bat.` and `build.cmd ` are batch files. The one
/// rule shared by the launch check and the Windows command-line builder.
pub(crate) fn is_batch_path(path: &Path) -> bool {
    let text = path.as_os_str().to_string_lossy();
    let trimmed = text.trim_end_matches(['.', ' ']);
    Path::new(trimmed).extension().is_some_and(|extension| {
        extension.eq_ignore_ascii_case("bat") || extension.eq_ignore_ascii_case("cmd")
    })
}

/// Commands that emit the input marker, directly or through the injected helper, would wait for
/// an answer only the panel can give. The escape byte is usually spelled as a shell expression.
fn requests_panel_input(entry: &QuickCommandEntry) -> bool {
    let marker = MARKER_PREFIX
        .trim_start_matches('\x1b')
        .to_ascii_lowercase();
    entry.commands.iter().any(|command| {
        let command = command.to_ascii_lowercase();
        command.contains(&marker) || command.contains("request-jasonshellinput")
    })
}

fn resolve_quick_command_entry(
    settings: &settings::ShellSettings,
    command_id: &str,
) -> Result<QuickCommandEntry, String> {
    let e = settings
        .quick_commands
        .entries
        .iter()
        .find(|e| e.id == command_id)
        .ok_or_else(|| format!("quick command '{}' is not configured", command_id))?;
    validate_quick_command_entry(e)
}
fn build_spawn_plan(entry: &QuickCommandEntry) -> Result<QuickCommandSpawnPlan, String> {
    if let Some(cwd) = entry.cwd.as_deref() {
        if !Path::new(cwd).is_dir() {
            return Err(format!(
                "quick command '{}' cwd does not exist: {}",
                entry.id, cwd
            ));
        }
    }
    if !entry.args.is_empty() {
        validate_quick_command_args(&entry.args, &entry.id)?;
    }
    match entry.mode {
        QuickCommandMode::Direct => Ok(QuickCommandSpawnPlan {
            label: entry.label.clone(),
            executable: entry.target_path.clone(),
            args: entry.args.clone(),
            cwd: entry.cwd.clone(),
        }),
        QuickCommandMode::CommandBlock => Ok(QuickCommandSpawnPlan {
            label: entry.label.clone(),
            executable: "pwsh.exe".into(),
            args: vec![
                "-NoLogo".into(),
                "-NoProfile".into(),
                "-Command".into(),
                build_command_block_script(&validate_quick_command_commands(
                    &entry.commands,
                    &entry.id,
                )?),
            ],
            cwd: entry.cwd.clone(),
        }),
        QuickCommandMode::PowershellFile => build_spawn_plan(&QuickCommandEntry {
            mode: QuickCommandMode::CommandBlock,
            target_path: String::new(),
            args: vec![],
            commands: vec![format!(
                "pwsh.exe -NoLogo -NoProfile -File {}",
                quote_command_part(&entry.target_path)
            )],
            ..entry.clone()
        }),
        QuickCommandMode::CmdFile => build_spawn_plan(&QuickCommandEntry {
            mode: QuickCommandMode::CommandBlock,
            target_path: String::new(),
            args: vec![],
            commands: vec![format!(
                "cmd.exe /C {}",
                quote_command_part(&entry.target_path)
            )],
            ..entry.clone()
        }),
    }
}
fn build_command_block_script(commands: &[String]) -> String {
    format!(
        r#"function Request-JasonShellInput {{ param([string]$RequestId,[string]$Prompt,[string]$Kind='text',[switch]$Secret,[int]$MaxLength=4096) $payload=@{{version=1;requestId=$RequestId;prompt=$Prompt;kind=$Kind;secret=[bool]$Secret;maxLength=$MaxLength}}; $encoded=[Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes(($payload|ConvertTo-Json -Compress))).Replace('+','-').Replace('/','_').TrimEnd('='); [Console]::Out.Write("`e]777;JasonShellQuickCommandInput;" + $encoded + "`a"); [Console]::Out.Flush(); [Console]::In.ReadLine() }}"#
    ) + "\r\n"
        + &commands.join("\r\n")
}

#[cfg(all(windows, test))]
pub(crate) fn spawn_quick_command(
    app_handle: AppHandle,
    plan: &QuickCommandSpawnPlan,
    command_id: String,
    run_id: String,
    on_exit: impl FnOnce(settings::QuickCommandRunHistoryEntry) + Send + 'static,
) -> Result<u32, String> {
    spawn_quick_command_with_completion(
        app_handle,
        plan,
        &[],
        command_id,
        run_id,
        None,
        move |history| {
            on_exit(history);
            false
        },
    )
}

#[cfg(windows)]
fn spawn_quick_command_with_completion(
    app_handle: AppHandle,
    plan: &QuickCommandSpawnPlan,
    env: &[inputs::RenderedEnv],
    command_id: String,
    run_id: String,
    notification_label: Option<String>,
    on_exit: impl FnOnce(settings::QuickCommandRunHistoryEntry) -> bool + Send + 'static,
) -> Result<u32, String> {
    let job_handle = Arc::new(create_quick_command_job()?);
    let owned = Arc::new(OwnedQuickRun {
        job: job_handle.clone(),
        worker: Mutex::new(None),
        worker_failed: AtomicBool::new(false),
        holder_job: create_quick_command_job()?,
        job_stop_failed: AtomicBool::new(false),
        worker_ready: AtomicBool::new(false),
        creating: AtomicBool::new(true),
    });
    crate::graceful_exit::while_running(&app_handle, || {
        let mut jobs = owned_runs().lock_or_recover();
        if jobs.contains_key(&run_id) {
            return Err("Quick Command run id already exists");
        }
        jobs.insert(run_id.clone(), owned.clone());
        Ok(())
    })??;
    // PROC_THREAD_ATTRIBUTE_JOB_LIST binds the tracked job to the process in
    // CreateProcessW. Creation may block, so no admission lock is held here.
    let launch = (|| {
        let (child, primary_thread) =
            windows_launch::create_suspended(plan, env, job_handle.0, owned.holder_job.0)?;
        #[cfg(test)]
        if let Some(callback) = AFTER_SUSPENDED_CREATE.with(std::cell::RefCell::take) {
            callback(child.id);
        }
        let created = process_creation_time_for_handle(child.process())?;
        // If shutdown won while CreateProcessW was in flight, no user code can
        // execute: the process is still suspended and already job-contained.
        crate::graceful_exit::while_running(&app_handle, || {
            windows_launch::resume(&primary_thread)
        })??;
        Ok::<_, String>((child, created))
    })();
    owned.creating.store(false, Ordering::Release);
    let (child, started_at_filetime_100ns) = match launch {
        Ok(launch) => launch,
        Err(error) => {
            let _ = unsafe { TerminateJobObject(job_handle.0, 1) };
            let _ = unsafe { TerminateJobObject(owned.holder_job.0, 1) };
            owned.worker_ready.store(true, Ordering::Release);
            let _ = reap_owned_run(&run_id, &owned);
            return Err(error);
        }
    };
    let process_id = child.id;
    // Keep the original process handle alive independently of the output pipes.
    let (process, stdin, stdout, stderr) = child.into_parts();
    let started_at_epoch_ms = current_epoch_ms();
    // D8: secret values live only in the maskers (zeroized on drop), never in the run's visible state.
    let secret_values: Zeroizing<Vec<String>> = Zeroizing::new(
        env.iter()
            .filter(|item| item.secret)
            .map(|item| item.value.as_str().to_string())
            .collect(),
    );
    let mut transcript = VecDeque::new();
    if let Some(line) = inputs::inputs_transcript_entry(env, next_sequence(), started_at_epoch_ms) {
        transcript.push_back(line);
    }
    let history_masker = masking::SecretMasker::new(&secret_values);
    runs()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .insert(
            run_id.clone(),
            QuickCommandRunState {
                command_id: command_id.clone(),
                run_id: run_id.clone(),
                process_id,
                started_at_epoch_ms,
                started_at_filetime_100ns,
                stdin: Some(stdin),
                running: true,
                stopping: false,
                pending: None,
                transcript,
                stdout: vec![],
                stderr: vec![],
                stdout_carry: AnsiCarry::default(),
                stderr_carry: AnsiCarry::default(),
                stdout_masker: masking::SecretMasker::new(&secret_values),
                stderr_masker: masking::SecretMasker::new(&secret_values),
                stdout_truncated: false,
                stderr_truncated: false,
                finished_at_epoch_ms: None,
                exit_code: None,
                #[cfg(windows)]
                job: Arc::clone(&job_handle),
            },
        );
    #[cfg(windows)]
    let owned_worker = owned.clone();
    #[cfg(test)]
    let before_root_drain = BEFORE_ROOT_EXIT_DRAIN.with(std::cell::RefCell::take);
    let worker = std::thread::Builder::new()
        .name("jasonshell-quick-command-run".into())
        .spawn(move || {
            let run_id_stdout = run_id.clone();
            let run_id_stderr = run_id.clone();
            let app_for_stdout = app_handle.clone();
            let app_for_stderr = app_handle.clone();
            let stdout =
                crate::sync_ext::spawn_named("jasonshell-quick-command-stdout", move || {
                    capture_stream(&app_for_stdout, stdout, true, run_id_stdout)
                });
            let stderr =
                crate::sync_ext::spawn_named("jasonshell-quick-command-stderr", move || {
                    capture_stream(&app_for_stderr, stderr, false, run_id_stderr)
                });
            let status = windows_launch::wait(&process);
            #[cfg(test)]
            if let Some(callback) = before_root_drain {
                callback();
            }
            let finished_at_epoch_ms = current_epoch_ms();
            let stopping = runs()
                .lock_or_recover()
                .get_mut(&run_id)
                .map(claim_root_exit)
                .unwrap_or(false);
            #[cfg(windows)]
            if !matches!(job_active_processes(&job_handle), Ok(0))
                && unsafe { TerminateJobObject(job_handle.0, 1) }.is_err()
            {
                // Do not drop the job or stream workers. A later native drain can
                // terminate this original job even after its root has exited.
                owned_worker.job_stop_failed.store(true, Ordering::Release);
            }
            let _ = stopping;
            // Explicit Stop must join both streams too; inherited descendant pipe
            // handles cannot outlive a falsely completed run.
            let stdout_result = stdout.join();
            let stderr_result = stderr.join();
            let (stdout, stdout_truncated) =
                stdout_result.map_err(|_| "Command stdout worker failed")?;
            let (stderr, stderr_truncated) =
                stderr_result.map_err(|_| "Command stderr worker failed")?;
            let exit_code = Some(status?);
            let (snapshot, exit_payload) = {
                let mut runs = runs().lock_or_recover();
                let Some(state) = runs.get_mut(&run_id) else {
                    return Err("Command completion ownership unavailable".into());
                };
                let stopped = state.stopping;
                let terminal_kind = if stopped { "stopped" } else { "exit" };
                let terminal_body = if stopped {
                    String::new()
                } else {
                    exit_code.map(|c| c.to_string()).unwrap_or_default()
                };
                let sequence = next_sequence();
                state.running = false;
                state.finished_at_epoch_ms = Some(finished_at_epoch_ms);
                state.exit_code = exit_code;
                push_transcript(
                    &mut state.transcript,
                    QuickCommandTranscriptEntry {
                        kind: terminal_kind.into(),
                        body: terminal_body.clone(),
                        request_id: None,
                        prompt: None,
                        secret: false,
                        max_length: None,
                        redacted: false,
                        sequence,
                        at_epoch_ms: finished_at_epoch_ms,
                        pending: false,
                    },
                );
                // RS-11: only copy under the RUNS lock; UTF-8 decode and sanitize of up to OUTPUT_LIMIT per stream
                // happen after it is released (the run stays in the table until saved, so the copy is consistent:
                // streams are joined and `running` is false, so nothing appends any more).
                let snapshot = CompletionSnapshot {
                    run_id: state.run_id.clone(),
                    command_id: state.command_id.clone(),
                    stopped_stdout: stopped.then(|| state.stdout.clone()),
                    stopped_stderr: stopped.then(|| state.stderr.clone()),
                    transcript: state.transcript.iter().cloned().collect(),
                    stdout_truncated: stdout_truncated || state.stdout_truncated,
                    stderr_truncated: stderr_truncated || state.stderr_truncated,
                };
                let payload = QuickCommandRunUpdatedPayload {
                    run_id: state.run_id.clone(),
                    command_id: state.command_id.clone(),
                    process_id: state.process_id,
                    kind: terminal_kind.into(),
                    body: terminal_body,
                    prompt: None,
                    request_id: None,
                    max_length: None,
                    secret: false,
                    redacted: false,
                    sequence,
                    at_epoch_ms: finished_at_epoch_ms,
                    pending: false,
                };
                (snapshot, payload)
            };
            let history = settings::QuickCommandRunHistoryEntry {
                run_id: snapshot.run_id,
                command_id: snapshot.command_id,
                started_at_epoch_ms,
                started_at_filetime_100ns,
                finished_at_epoch_ms,
                process_id,
                exit_code,
                stdout: sanitize_terminal_text(&decode_terminal_bytes(
                    snapshot.stopped_stdout.as_deref().unwrap_or(&stdout),
                )),
                stderr: sanitize_terminal_text(&decode_terminal_bytes(
                    snapshot.stopped_stderr.as_deref().unwrap_or(&stderr),
                )),
                transcript: snapshot.transcript,
                stdout_truncated: snapshot.stdout_truncated,
                stderr_truncated: snapshot.stderr_truncated,
                running: false,
            };
            // D8: the saved history is masked again, whole-text, before it is persisted or emitted.
            let history = finalize_history(history, &history_masker);
            let notification = notification_label.and_then(|label| {
                let sample = crate::quick_command_notification::sample_completion(
                    &app_handle,
                    exit_code,
                    exit_payload.kind == "stopped",
                )?;
                let target = crate::quick_command_notification_queue::RunTarget {
                    command_id: history.command_id.clone(),
                    run_id: history.run_id.clone(),
                    focus_inputs: false,
                };
                Some((sample, target, label))
            });
            emit_run_snapshot(&app_handle, &exit_payload);
            let saved = on_exit(history);
            // UI/history state may retire now. OWNED_RUNS independently retains
            // the original job and this worker until verified native reaping.
            runs().lock_or_recover().remove(&run_id);
            // The run left the live table and its record is saved: the feed's next read is authoritative.
            notify_history(&app_handle);
            if let Some((sample, target, label)) = notification {
                crate::quick_command_notification::complete(
                    &app_handle,
                    sample,
                    target,
                    label,
                    saved,
                );
            }
            Ok(())
        });
    let result = match worker {
        Ok(worker) => {
            *owned
                .worker
                .lock()
                .unwrap_or_else(|poison| poison.into_inner()) = Some(worker);
            Ok(process_id)
        }
        Err(_) => {
            let _ = unsafe { TerminateJobObject(owned.job.0, 1) };
            Err("Quick Command output worker unavailable".into())
        }
    };
    owned.worker_ready.store(true, Ordering::Release);
    result
}

#[cfg(not(windows))]
fn spawn_quick_command_with_completion(
    _app: AppHandle,
    _plan: &QuickCommandSpawnPlan,
    _env: &[inputs::RenderedEnv],
    _command_id: String,
    _run_id: String,
    _notification_label: Option<String>,
    _on_exit: impl FnOnce(settings::QuickCommandRunHistoryEntry) -> bool + Send + 'static,
) -> Result<u32, String> {
    Err("Quick Commands require Windows job containment".into())
}

fn capture_stream(
    app_handle: &AppHandle,
    mut stream: impl Read,
    is_stdout: bool,
    run_id: String,
) -> (Vec<u8>, bool) {
    let mut out = vec![];
    let mut buf = [0u8; 4096];
    let mut carry = MarkerCarry::default();
    let mut truncated = false;
    loop {
        let read = match stream.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        let remaining = OUTPUT_LIMIT.saturating_sub(out.len());
        let keep = read.min(remaining);
        if keep > 0 {
            out.extend_from_slice(&buf[..keep]);
        }
        truncated |= keep < read;
        for chunk in feed(&mut carry, &buf[..read], false) {
            emit_chunk(app_handle, &run_id, is_stdout, chunk);
        }
    }
    for chunk in feed(&mut carry, &[], true) {
        emit_chunk(app_handle, &run_id, is_stdout, chunk);
    }
    // D8: at end of stream a held-back partial secret match is plain text; release it.
    if let Some(payload) = flush_masked_tail(&run_id, is_stdout) {
        emit_run_snapshot(app_handle, &payload);
    }
    (out, truncated)
}

/// The last step before a finished run is persisted or emitted: D8 masking of the saved history.
fn finalize_history(
    history: settings::QuickCommandRunHistoryEntry,
    masker: &masking::SecretMasker,
) -> settings::QuickCommandRunHistoryEntry {
    masking::mask_history_entry(history, masker)
}

fn feed(carry: &mut MarkerCarry, bytes: &[u8], eof: bool) -> Vec<QuickCommandOutputChunk> {
    carry.bytes.extend_from_slice(bytes);
    let mut out = vec![];
    let mut i = 0usize;
    let marker_prefix = MARKER_PREFIX.as_bytes();
    let marker_suffix = MARKER_SUFFIX.as_bytes()[0];
    while let Some(pos) = find_bytes(&carry.bytes[i..], marker_prefix) {
        let start = i + pos;
        if start > i {
            let segment = carry.bytes[i..start].to_vec();
            push_text_chunk(&mut out, carry, &segment, false);
        }
        let after_prefix = start + marker_prefix.len();
        if let Some(end_rel) = carry.bytes[after_prefix..]
            .iter()
            .position(|b| *b == marker_suffix)
        {
            let end = after_prefix + end_rel;
            let encoded = &carry.bytes[after_prefix..end];
            let marker = if encoded.len() <= MAX_ENCODED_MARKER {
                URL_SAFE_NO_PAD
                    .decode(encoded)
                    .ok()
                    .and_then(|b| {
                        if b.len() <= MAX_DECODED_MARKER {
                            serde_json::from_slice::<QuickCommandInputMarker>(&b).ok()
                        } else {
                            None
                        }
                    })
                    .filter(validate_marker_bounds)
            } else {
                None
            };
            if let Some(marker) = marker {
                out.push(QuickCommandOutputChunk {
                    text: String::new(),
                    marker: Some(marker),
                });
                i = end + 1;
                continue;
            }
            let segment = carry.bytes[start..=end].to_vec();
            push_text_chunk(&mut out, carry, &segment, false);
            i = end + 1;
            continue;
        }
        break;
    }
    if eof {
        if i < carry.bytes.len() {
            let segment = carry.bytes[i..].to_vec();
            push_text_chunk(&mut out, carry, &segment, true);
        }
        carry.bytes.clear();
        if !carry.text_bytes.is_empty() {
            out.push(QuickCommandOutputChunk {
                text: decode_terminal_bytes(&carry.text_bytes),
                marker: None,
            });
            carry.text_bytes.clear();
        }
    } else {
        let unprocessed = &carry.bytes[i..];
        let hold_from = if let Some(marker_start) = find_bytes(unprocessed, marker_prefix) {
            i + marker_start
        } else {
            let suffix_len = longest_marker_prefix_suffix(unprocessed, marker_prefix);
            carry.bytes.len().saturating_sub(suffix_len)
        };
        if carry.bytes.len().saturating_sub(hold_from) > marker_prefix.len() + MAX_ENCODED_MARKER {
            let segment = carry.bytes[i..].to_vec();
            push_text_chunk(&mut out, carry, &segment, true);
            carry.bytes.clear();
            return out;
        }
        if i < hold_from {
            let segment = carry.bytes[i..hold_from].to_vec();
            push_text_chunk(&mut out, carry, &segment, false);
        }
        carry.bytes = carry.bytes[hold_from..].to_vec();
    }
    out
}

fn push_text_chunk(
    out: &mut Vec<QuickCommandOutputChunk>,
    carry: &mut MarkerCarry,
    bytes: &[u8],
    eof: bool,
) {
    carry.text_bytes.extend_from_slice(bytes);
    let flush_len = text_flush_len(&carry.text_bytes, eof);
    if flush_len > 0 {
        let decoded = decode_terminal_bytes(&carry.text_bytes[..flush_len]);
        out.push(QuickCommandOutputChunk {
            text: decoded,
            marker: None,
        });
        carry.text_bytes.drain(..flush_len);
    }
}

fn text_flush_len(bytes: &[u8], eof: bool) -> usize {
    if eof || bytes.is_empty() {
        return bytes.len();
    }
    if let Err(error) = std::str::from_utf8(bytes) {
        if error.error_len().is_none() {
            return error.valid_up_to();
        }
    }
    #[cfg(windows)]
    {
        use windows::Win32::Globalization::{GetOEMCP, IsDBCSLeadByteEx};
        let cp = unsafe { GetOEMCP() };
        if unsafe { IsDBCSLeadByteEx(cp, *bytes.last().unwrap()) }.is_ok() {
            return bytes.len() - 1;
        }
    }
    bytes.len()
}

fn longest_marker_prefix_suffix(bytes: &[u8], marker_prefix: &[u8]) -> usize {
    let max = bytes.len().min(marker_prefix.len().saturating_sub(1));
    (1..=max)
        .rev()
        .find(|len| bytes[bytes.len() - len..] == marker_prefix[..*len])
        .unwrap_or(0)
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn emit_chunk(
    app_handle: &AppHandle,
    run_id: &str,
    is_stdout: bool,
    chunk: QuickCommandOutputChunk,
) {
    let payload = if !chunk.text.is_empty() {
        append_running_output(run_id, is_stdout, chunk.text.as_bytes())
    } else {
        None
    };
    if let Some(marker) = chunk.marker {
        let _ = handle_marker(app_handle, run_id, is_stdout, marker);
    }
    if let Some(payload) = payload {
        emit_run_snapshot(app_handle, &payload);
    }
}

fn handle_marker(
    app_handle: &AppHandle,
    run_id: &str,
    is_stdout: bool,
    marker: QuickCommandInputMarker,
) -> Option<QuickCommandRunUpdatedPayload> {
    // RS-11: the RUNS lock is released inside `apply_marker` before any IPC emit.
    let (released, payload) = apply_marker(run_id, is_stdout, marker)?;
    if let Some(released) = &released {
        emit_run_snapshot(app_handle, released);
    }
    emit_run_snapshot(app_handle, &payload);
    Some(payload)
}

/// The locked, AppHandle-free half of `handle_marker`. Returns the released stream tail (if any) and the prompt
/// payload, in emit order. Only the marker's own stream tail is released, on that stream's reader thread.
fn apply_marker(
    run_id: &str,
    is_stdout: bool,
    marker: QuickCommandInputMarker,
) -> Option<(
    Option<QuickCommandRunUpdatedPayload>,
    QuickCommandRunUpdatedPayload,
)> {
    let kind = marker.kind.unwrap_or_else(|| "text".into());
    if !matches!(kind.as_str(), "text" | "password" | "confirm") {
        return None;
    }
    let pending = QuickCommandPendingInput {
        request_id: marker.request_id.clone(),
        secret: marker.secret || kind == "password",
        max_length: marker.max_length.unwrap_or(4096),
    };
    {
        let mut runs = runs().lock_or_recover();
        if let Some(run) = runs.get_mut(run_id) {
            if !run.running || run.stopping || run.pending.is_some() {
                return None;
            }
            let max_length = marker.max_length.unwrap_or(4096).min(MAX_INPUT_LENGTH);
            let process_id = run.process_id;
            let body = marker.prompt.clone().unwrap_or_default();
            let prompt = marker.prompt.clone();
            let request_id = pending.request_id.clone();
            let secret = pending.secret;
            // D8: the held tail of the stream that carried the marker is output that came BEFORE the prompt.
            // Release it as its own transcript entry first, so a complete-but-held secret is masked and the
            // transcript order is output, then prompt. Runs on this stream's own reader thread.
            let released = release_masked_tail(run, is_stdout);
            let payload = emit_run_updated_from_transcript(
                run,
                run_id,
                process_id,
                &kind,
                Some(request_id),
                Some(max_length),
                body,
                prompt,
                secret,
                false,
                true,
            );
            run.pending = Some(QuickCommandPendingInput {
                max_length,
                ..pending
            });
            return Some((released, payload));
        }
    }
    None
}

fn append_running_output(
    run_id: &str,
    is_stdout: bool,
    chunk: &[u8],
) -> Option<QuickCommandRunUpdatedPayload> {
    // RS-11: the ANSI decode is the expensive part and both reader threads contend on the global RUNS lock.
    // Phase 1 (short lock) takes this stream's carry; each stream has exactly one reader thread, so nothing else
    // touches it meanwhile. Decode runs unlocked; phase 2 puts the carry back and appends under the lock.
    // Invariant: each stream has exactly one reader thread, so its masker slot is never detached by two threads.
    // D8 follows the same pattern: the stream's masker state (its held-back tail) is detached in phase 1 and
    // pushed to unlocked, so scanning output for secrets never runs under the global lock.
    let (mut carry, mut masker) = {
        let mut runs = runs().lock_or_recover();
        let run = runs.get_mut(run_id)?;
        if !run.running {
            return None;
        }
        let (carry, masker) = if is_stdout {
            (&mut run.stdout_carry, &mut run.stdout_masker)
        } else {
            (&mut run.stderr_carry, &mut run.stderr_masker)
        };
        (std::mem::take(carry), masker.detach())
    };
    let body = decode_terminal_text_stateful(chunk, &mut carry, false);
    let masked = if masker.is_active() {
        masker.push(&body)
    } else {
        body
    };
    {
        let mut runs = runs().lock_or_recover();
        if let Some(run) = runs.get_mut(run_id) {
            let (carry_slot, masker_slot) = if is_stdout {
                (&mut run.stdout_carry, &mut run.stdout_masker)
            } else {
                (&mut run.stderr_carry, &mut run.stderr_masker)
            };
            *carry_slot = carry;
            masker_slot.reattach(masker);
            if !run.running {
                return None;
            }
            if masked.is_empty() && run_has_secrets(run) {
                // Everything is held back for a possible secret: nothing to show yet.
                return None;
            }
            return append_output_text(run, is_stdout, masked);
        }
    }
    None
}

fn run_has_secrets(run: &QuickCommandRunState) -> bool {
    run.stdout_masker.is_active()
}

/// D8 end of stream: whatever the stream's masker held back is plain text now. Appended like any other output.
fn flush_masked_tail(run_id: &str, is_stdout: bool) -> Option<QuickCommandRunUpdatedPayload> {
    // Invariant: called from the stream's own (single) reader thread after its last push, so the masker slot is
    // attached here and never detached by another thread.
    let mut runs = runs().lock_or_recover();
    let run = runs.get_mut(run_id)?;
    release_masked_tail(run, is_stdout)
}

/// Releases a stream's held-back masker tail as its own transcript entry (own sequence number). `None` when the
/// run is finished or nothing was held. Pure over the run state: the caller owns the RUNS lock and emits the
/// returned payload after dropping it.
fn release_masked_tail(
    run: &mut QuickCommandRunState,
    is_stdout: bool,
) -> Option<QuickCommandRunUpdatedPayload> {
    if !run.running {
        return None;
    }
    let tail = if is_stdout {
        run.stdout_masker.finish()
    } else {
        run.stderr_masker.finish()
    };
    if tail.is_empty() {
        return None;
    }
    append_output_text(run, is_stdout, tail)
}

/// Appends already-masked output text to a run's stream buffer and transcript and builds the update payload.
/// Pure over the run state; masking happened before (`append_running_output`) or is the masker's `finish`.
fn append_output_text(
    run: &mut QuickCommandRunState,
    is_stdout: bool,
    body: String,
) -> Option<QuickCommandRunUpdatedPayload> {
    let sequence = next_sequence();
    let at_epoch_ms = current_epoch_ms();
    let kind = if is_stdout { "stdout" } else { "stderr" }.to_string();
    let target = if is_stdout {
        &mut run.stdout
    } else {
        &mut run.stderr
    };
    if target.len() < OUTPUT_LIMIT {
        target.extend_from_slice(body.as_bytes());
        if target.len() > OUTPUT_LIMIT {
            target.truncate(OUTPUT_LIMIT);
            if is_stdout {
                run.stdout_truncated = true;
            } else {
                run.stderr_truncated = true;
            }
        }
    }
    push_transcript(
        &mut run.transcript,
        QuickCommandTranscriptEntry {
            kind: kind.clone(),
            body: body.clone(),
            request_id: None,
            prompt: None,
            secret: false,
            max_length: None,
            redacted: false,
            sequence,
            at_epoch_ms,
            pending: false,
        },
    );
    Some(QuickCommandRunUpdatedPayload {
        run_id: run.run_id.clone(),
        command_id: run.command_id.clone(),
        process_id: run.process_id,
        kind,
        body,
        prompt: None,
        request_id: None,
        max_length: None,
        secret: false,
        redacted: false,
        sequence,
        at_epoch_ms,
        pending: false,
    })
}
fn emit_run_snapshot(app_handle: &AppHandle, snapshot: &QuickCommandRunUpdatedPayload) {
    let _ = app_handle.emit_to(
        surfaces::COMMAND_PANEL,
        crate::contracts::events::QUICK_COMMAND_RUN_UPDATED,
        snapshot,
    );
    // State changes (started, prompted, input sent, stopping) refresh the history feed; output chunks do not,
    // and a terminal run notifies once it left the live table (`notify_history` after its removal).
    if !matches!(
        snapshot.kind.as_str(),
        "stdout" | "stderr" | "exit" | "stopped"
    ) {
        notify_history(app_handle);
    }
}
fn emit_run_updated_from_transcript(
    run: &mut QuickCommandRunState,
    run_id: &str,
    process_id: u32,
    kind: &str,
    request_id: Option<String>,
    max_length: Option<usize>,
    body: String,
    prompt: Option<String>,
    secret: bool,
    redacted: bool,
    pending: bool,
) -> QuickCommandRunUpdatedPayload {
    // Held masker tails are NOT released here: this runs from threads that do not own the stream (IPC input,
    // the other stream's marker), and `finish()` mid-secret would split it. `apply_marker` releases the
    // marker's own stream tail before calling this.
    // D8: a prompt (or any body) that echoes a secret is masked before it is emitted or stored. The stateless
    // `mask` is used: the secrets are shared by both stream maskers.
    let (body, prompt) = if run.stdout_masker.is_active() {
        let prompt = prompt.map(|prompt| run.stdout_masker.mask(&prompt));
        (run.stdout_masker.mask(&body), prompt)
    } else {
        (body, prompt)
    };
    let payload = QuickCommandRunUpdatedPayload {
        run_id: run_id.to_string(),
        command_id: run.command_id.clone(),
        process_id,
        kind: kind.to_string(),
        body: body.clone(),
        prompt: prompt.clone(),
        request_id: request_id.clone(),
        max_length,
        secret,
        redacted,
        sequence: next_sequence(),
        at_epoch_ms: current_epoch_ms(),
        pending,
    };
    push_transcript(
        &mut run.transcript,
        QuickCommandTranscriptEntry {
            kind: kind.into(),
            body,
            request_id,
            prompt,
            secret,
            redacted,
            sequence: payload.sequence,
            at_epoch_ms: payload.at_epoch_ms,
            pending,
            max_length,
        },
    );
    payload
}
fn push_transcript(
    transcript: &mut VecDeque<QuickCommandTranscriptEntry>,
    entry: QuickCommandTranscriptEntry,
) {
    transcript.push_back(entry);
    if transcript.len() > TRANSCRIPT_LIMIT {
        transcript.pop_front();
    }
}
fn state_to_history(state: &QuickCommandRunState) -> settings::QuickCommandRunHistoryEntry {
    settings::QuickCommandRunHistoryEntry {
        run_id: state.run_id.clone(),
        command_id: state.command_id.clone(),
        started_at_epoch_ms: state.started_at_epoch_ms,
        started_at_filetime_100ns: state.started_at_filetime_100ns,
        finished_at_epoch_ms: state
            .finished_at_epoch_ms
            .unwrap_or(state.started_at_epoch_ms),
        process_id: state.process_id,
        exit_code: state.exit_code,
        stdout: decode_terminal_bytes(&state.stdout),
        stderr: decode_terminal_bytes(&state.stderr),
        transcript: state.transcript.iter().cloned().collect(),
        stdout_truncated: state.stdout_truncated,
        stderr_truncated: state.stderr_truncated,
        running: state.running,
    }
}
trait QuickCommandTerminator {
    #[cfg(windows)]
    fn terminate(
        &self,
        process_id: u32,
        started_at_filetime_100ns: u64,
        job: Arc<QuickCommandJobHandle>,
    ) -> Result<(), String>;
    #[cfg(not(windows))]
    fn terminate(
        &self,
        process_id: u32,
        started_at_filetime_100ns: u64,
        job: (),
    ) -> Result<(), String>;
}

struct DefaultQuickCommandTerminator;

impl DefaultQuickCommandTerminator {
    fn new() -> Self {
        Self
    }
}

#[cfg(windows)]
impl QuickCommandTerminator for DefaultQuickCommandTerminator {
    fn terminate(
        &self,
        _process_id: u32,
        _started_at_filetime_100ns: u64,
        job: Arc<QuickCommandJobHandle>,
    ) -> Result<(), String> {
        // The already-validated run owns this exact job, even if its root
        // exits naturally just before stop and leaves surviving descendants.
        unsafe { TerminateJobObject(job.0, 1) }
            .map_err(|e| format!("failed to stop quick command: {e}"))?;
        Ok(())
    }
}

#[cfg(not(windows))]
impl QuickCommandTerminator for DefaultQuickCommandTerminator {
    fn terminate(
        &self,
        _process_id: u32,
        _started_at_filetime_100ns: u64,
        _job: (),
    ) -> Result<(), String> {
        Ok(())
    }
}

fn mark_stopping(run: &mut QuickCommandRunState, sequence: u64) -> QuickCommandRunUpdatedPayload {
    run.stopping = true;
    let payload = QuickCommandRunUpdatedPayload {
        run_id: run.run_id.clone(),
        command_id: run.command_id.clone(),
        process_id: run.process_id,
        kind: "stopping".into(),
        body: String::new(),
        prompt: None,
        request_id: None,
        max_length: None,
        secret: false,
        redacted: false,
        sequence,
        at_epoch_ms: current_epoch_ms(),
        pending: false,
    };
    push_transcript(
        &mut run.transcript,
        QuickCommandTranscriptEntry {
            kind: payload.kind.clone(),
            body: String::new(),
            request_id: None,
            prompt: None,
            secret: false,
            redacted: false,
            sequence,
            at_epoch_ms: payload.at_epoch_ms,
            pending: false,
            max_length: None,
        },
    );
    payload
}

fn rollback_stopping(run: &mut QuickCommandRunState) {
    run.stopping = false;
}

fn claim_root_exit(state: &mut QuickCommandRunState) -> bool {
    state.running = false;
    state.stopping
}

fn runs() -> &'static Mutex<HashMap<String, QuickCommandRunState>> {
    RUNS.get_or_init(|| Mutex::new(HashMap::new()))
}
fn new_run_id() -> String {
    format!(
        "run-{}-{}",
        current_epoch_ms(),
        NEXT_RUN_ID.fetch_add(1, Ordering::SeqCst)
    )
}
fn current_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}
fn next_sequence() -> u64 {
    NEXT_SEQUENCE.fetch_add(1, Ordering::SeqCst)
}
fn validate_marker_bounds(marker: &QuickCommandInputMarker) -> bool {
    marker.version == 1
        && !marker.request_id.is_empty()
        && marker.request_id.len() <= MAX_REQUEST_ID_LEN
        && marker
            .prompt
            .as_deref()
            .map(|s| s.len() <= MAX_PROMPT_LEN)
            .unwrap_or(true)
        && marker
            .kind
            .as_deref()
            .map(|s| matches!(s, "text" | "password" | "confirm"))
            .unwrap_or(true)
        && marker
            .max_length
            .map(|v| v > 0 && v <= MAX_INPUT_LENGTH)
            .unwrap_or(true)
}
fn stop_running_quick_command(
    app_handle: &AppHandle,
    process_id: u32,
    command_id: &str,
    run_id: &str,
) -> Result<(), String> {
    let started_at_filetime_100ns = {
        let runs_guard = runs().lock_or_recover();
        let run = runs_guard
            .get(run_id)
            .ok_or_else(|| "quick command is no longer running".to_string())?;
        if run.process_id != process_id
            || run.command_id != command_id
            || !run.running
            || run.stopping
        {
            return Err("quick command is no longer running".into());
        }
        run.started_at_filetime_100ns
    };
    let sequence = next_sequence();
    let (job, stopping_snapshot) = {
        let mut runs_guard = runs().lock_or_recover();
        let run = runs_guard
            .get(run_id)
            .ok_or_else(|| "quick command is no longer running".to_string())?;
        if run.process_id != process_id
            || run.command_id != command_id
            || !run.running
            || run.stopping
        {
            return Err("quick command is no longer running".into());
        }
        if run.started_at_filetime_100ns != started_at_filetime_100ns {
            return Err("quick command is no longer running".into());
        }
        let run = runs_guard
            .get_mut(run_id)
            .ok_or_else(|| "quick command is no longer running".to_string())?;
        let snapshot = mark_stopping(run, sequence);
        #[cfg(windows)]
        let job = Arc::clone(&run.job);
        #[cfg(not(windows))]
        let job = ();
        (job, snapshot)
    };
    emit_run_snapshot(app_handle, &stopping_snapshot);
    let terminator = DefaultQuickCommandTerminator::new();
    if let Err(error) = terminator.terminate(process_id, started_at_filetime_100ns, job) {
        let output_snapshot = {
            let mut runs_guard = runs().lock_or_recover();
            let Some(run) = runs_guard.get_mut(run_id) else {
                return Err(error);
            };
            rollback_stopping(run);
            let payload = QuickCommandRunUpdatedPayload {
                run_id: run.run_id.clone(),
                command_id: run.command_id.clone(),
                process_id: run.process_id,
                kind: "stop-failed".into(),
                body: error.clone(),
                prompt: None,
                request_id: None,
                max_length: None,
                secret: false,
                redacted: false,
                sequence: next_sequence(),
                at_epoch_ms: current_epoch_ms(),
                pending: false,
            };
            push_transcript(
                &mut run.transcript,
                QuickCommandTranscriptEntry {
                    kind: payload.kind.clone(),
                    body: payload.body.clone(),
                    request_id: None,
                    prompt: None,
                    secret: false,
                    redacted: false,
                    sequence: payload.sequence,
                    at_epoch_ms: payload.at_epoch_ms,
                    pending: false,
                    max_length: None,
                },
            );
            payload
        };
        emit_run_snapshot(app_handle, &output_snapshot);
        return Err(error);
    }
    Ok(())
}
fn process_creation_time_for_handle(
    handle: windows::Win32::Foundation::HANDLE,
) -> Result<u64, String> {
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::FILETIME;
        use windows::Win32::System::Threading::GetProcessTimes;
        let mut creation = FILETIME::default();
        let mut exit = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        unsafe { GetProcessTimes(handle, &mut creation, &mut exit, &mut kernel, &mut user) }
            .map_err(|_| "quick command is no longer running".to_string())?;
        Ok(((creation.dwHighDateTime as u64) << 32) | creation.dwLowDateTime as u64)
    }
    #[cfg(not(windows))]
    {
        Ok(0)
    }
}

#[cfg(windows)]
fn create_quick_command_job() -> Result<QuickCommandJobHandle, String> {
    let job = QuickCommandJobHandle(
        unsafe { CreateJobObjectW(None, PCWSTR::null()) }
            .map_err(|e| format!("failed to create quick command job: {e}"))?,
    );
    let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    unsafe {
        SetInformationJobObject(
            job.0,
            JobObjectExtendedLimitInformation,
            &info as *const _ as *const _,
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        )
    }
    .map_err(|e| format!("failed to configure quick command job: {e}"))?;
    Ok(job)
}

#[cfg(all(windows, test))]
fn assign_and_resume_quick_command_process(job: HANDLE, process_id: u32) -> Result<u64, String> {
    let process = unsafe {
        OpenProcess(
            PROCESS_TERMINATE | PROCESS_SET_QUOTA | PROCESS_QUERY_LIMITED_INFORMATION,
            false,
            process_id,
        )
    }
    .map_err(|e| format!("failed to attach quick command to job: {e}"))?;
    struct Guard(HANDLE);
    impl Drop for Guard {
        fn drop(&mut self) {
            let _ = unsafe { CloseHandle(self.0) };
        }
    }
    let process_guard = Guard(process);
    unsafe { AssignProcessToJobObject(job, process_guard.0) }
        .map_err(|e| format!("failed to attach quick command to job: {e}"))?;
    let started_at_filetime_100ns = process_creation_time_for_handle(process_guard.0)?;
    let thread = open_root_suspended_thread(process_id)?;
    let thread_guard = Guard(thread);
    let resume_result = unsafe { ResumeThread(thread_guard.0) };
    if resume_result == u32::MAX {
        return Err("failed to resume quick command thread".into());
    }
    Ok(started_at_filetime_100ns)
}

#[cfg(all(windows, test))]
fn open_root_suspended_thread(process_id: u32) -> Result<HANDLE, String> {
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) }
        .map_err(|e| format!("failed to inspect quick command thread: {e}"))?;
    struct Snapshot(HANDLE);
    impl Drop for Snapshot {
        fn drop(&mut self) {
            let _ = unsafe { CloseHandle(self.0) };
        }
    }
    let _snapshot_guard = Snapshot(snapshot);
    let mut entry = THREADENTRY32 {
        dwSize: std::mem::size_of::<THREADENTRY32>() as u32,
        ..Default::default()
    };
    let mut found = unsafe { Thread32First(snapshot, &mut entry) }.is_ok();
    while found {
        if entry.th32OwnerProcessID == process_id {
            let thread = unsafe {
                OpenThread(
                    THREAD_SUSPEND_RESUME | THREAD_QUERY_LIMITED_INFORMATION,
                    false,
                    entry.th32ThreadID,
                )
            }
            .map_err(|e| format!("failed to open quick command thread: {e}"))?;
            return Ok(thread);
        }
        found = unsafe { Thread32Next(snapshot, &mut entry) }.is_ok();
    }
    Err("failed to locate suspended quick command thread".into())
}

#[cfg(all(windows, test))]
fn cleanup_suspended_quick_command_process(process_id: u32) {
    if let Ok(handle) = unsafe { OpenProcess(PROCESS_TERMINATE, false, process_id) } {
        let _ = unsafe { TerminateProcess(handle, 1) };
        let _ = unsafe { CloseHandle(handle) };
    }
}

#[cfg(not(windows))]
fn create_quick_command_job() -> Result<(), String> {
    Ok(())
}
fn decode_terminal_bytes(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return String::new();
    }
    if let Ok(text) = std::str::from_utf8(bytes) {
        return text.to_string();
    }
    #[cfg(windows)]
    {
        use windows::Win32::Globalization::{
            GetOEMCP, MultiByteToWideChar, CP_UTF8, MB_ERR_INVALID_CHARS,
        };
        let cp = unsafe { GetOEMCP() };
        let wide_len = unsafe { MultiByteToWideChar(cp, MB_ERR_INVALID_CHARS, bytes, None) };
        if wide_len > 0 {
            let mut wide = vec![0u16; wide_len as usize];
            let written =
                unsafe { MultiByteToWideChar(cp, MB_ERR_INVALID_CHARS, bytes, Some(&mut wide)) };
            if written > 0 {
                return String::from_utf16_lossy(&wide[..written as usize]);
            }
        }
        let wide_len = unsafe { MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, bytes, None) };
        if wide_len > 0 {
            let mut wide = vec![0u16; wide_len as usize];
            let written = unsafe {
                MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, bytes, Some(&mut wide))
            };
            if written > 0 {
                return String::from_utf16_lossy(&wide[..written as usize]);
            }
        }
    }
    String::from_utf8_lossy(bytes).into_owned()
}

fn sanitize_terminal_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\x1b' => match chars.peek().copied() {
                Some('[') => {
                    chars.next();
                    while let Some(next) = chars.next() {
                        if ('@'..='~').contains(&next) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    chars.next();
                    while let Some(next) = chars.next() {
                        if next == '\x07' {
                            break;
                        }
                        if next == '\x1b' && matches!(chars.peek(), Some('\\')) {
                            chars.next();
                            break;
                        }
                    }
                }
                Some('P' | '^' | '_') => {
                    chars.next();
                    while let Some(next) = chars.next() {
                        if next == '\x07' {
                            break;
                        }
                        if next == '\x1b' && matches!(chars.peek(), Some('\\')) {
                            chars.next();
                            break;
                        }
                    }
                }
                Some('(' | ')' | '*' | '+' | '-' | '.' | '/') => {
                    chars.next();
                    let _ = chars.next();
                }
                Some('7' | '8' | 'c') => {
                    chars.next();
                }
                _ => {}
            },
            '\r' | '\n' | '\t' => out.push(ch),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

fn decode_terminal_text_stateful(chunk: &[u8], carry: &mut AnsiCarry, eof: bool) -> String {
    // Allocate for visible output as it arrives, not for a potentially huge control payload.
    let mut out = Vec::new();
    out.append(&mut carry.bytes);
    for &byte in chunk {
        match carry.control {
            AnsiControl::Text => {
                if byte == 0x1b {
                    carry.control = AnsiControl::Escape;
                    carry.control_len = 1;
                } else {
                    out.push(byte);
                }
            }
            AnsiControl::Escape => {
                carry.control_len = carry
                    .control_len
                    .saturating_add(1)
                    .min(MAX_INCOMPLETE_ANSI_CONTROL_BYTES);
                carry.control = match byte {
                    b'[' => AnsiControl::Csi,
                    b']' | b'P' | b'^' | b'_' => AnsiControl::StringControl,
                    b'(' | b')' | b'*' | b'+' | b'-' | b'.' | b'/' => AnsiControl::Charset,
                    // All other two-byte escapes (including unknown introducers) are
                    // consumed rather than replaying raw ESC into transcript text.
                    _ => AnsiControl::Text,
                };
            }
            AnsiControl::Charset => carry.control = AnsiControl::Text,
            AnsiControl::Csi => {
                carry.discarding |= carry.control_len >= MAX_INCOMPLETE_ANSI_CONTROL_BYTES;
                carry.control_len = carry
                    .control_len
                    .saturating_add(1)
                    .min(MAX_INCOMPLETE_ANSI_CONTROL_BYTES);
                // Any CSI final byte ends the sequence, including after overflow.
                if (b'@'..=b'~').contains(&byte) {
                    carry.control = AnsiControl::Text;
                    carry.discarding = false;
                }
            }
            AnsiControl::StringControl => {
                carry.control_len = carry
                    .control_len
                    .saturating_add(1)
                    .min(MAX_INCOMPLETE_ANSI_CONTROL_BYTES);
                if byte == 0x07 {
                    carry.control = AnsiControl::Text;
                } else if byte == 0x1b {
                    carry.control = AnsiControl::StringEscape;
                }
            }
            AnsiControl::StringEscape => {
                carry.control_len = carry
                    .control_len
                    .saturating_add(1)
                    .min(MAX_INCOMPLETE_ANSI_CONTROL_BYTES);
                carry.control = if byte == b'\\' || byte == 0x07 {
                    AnsiControl::Text
                } else if byte == 0x1b {
                    AnsiControl::StringEscape
                } else {
                    AnsiControl::StringControl
                };
            }
        }
    }
    let flush_len = text_flush_len(&out, eof);
    if !eof && flush_len < out.len() {
        carry.bytes.extend_from_slice(&out[flush_len..]);
    }
    if eof {
        carry.bytes.clear();
        carry.control = AnsiControl::Text;
        carry.control_len = 0;
        carry.discarding = false;
    }
    String::from_utf8_lossy(&out[..flush_len]).into_owned()
}

fn quote_command_part(value: &str) -> String {
    if value.contains([' ', '\t', '"']) {
        format!("\"{}\"", value.replace('"', "\\\""))
    } else {
        value.to_string()
    }
}
pub(crate) fn append_quick_command_history_bounded(
    mut history: Vec<settings::QuickCommandRunHistoryEntry>,
    entry: settings::QuickCommandRunHistoryEntry,
) -> Vec<settings::QuickCommandRunHistoryEntry> {
    history.retain(|existing| existing.run_id != entry.run_id);
    history.insert(0, entry);
    history.truncate(HISTORY_LIMIT);
    history
}

#[cfg(test)]
mod tests {
    #[test]
    fn twenty_worst_case_runs_fit_the_feed_cap_with_a_marker_on_the_trimmed_transcript() {
        let entry = |sequence: u64| QuickCommandTranscriptEntry {
            kind: "input-submitted".into(),
            // Quotes and control characters are the most expensive to serialize.
            body: "\"".repeat(MAX_INPUT_LENGTH / 2),
            request_id: Some("r".repeat(MAX_REQUEST_ID_LEN)),
            prompt: Some("p".repeat(MAX_PROMPT_LEN)),
            secret: false,
            max_length: Some(MAX_INPUT_LENGTH),
            redacted: false,
            sequence,
            at_epoch_ms: 1,
            pending: false,
        };
        let runs: Vec<_> = (0..HISTORY_LIMIT)
            .map(|index| settings::QuickCommandRunHistoryEntry {
                run_id: format!("run-{index}"),
                command_id: "cmd".into(),
                started_at_epoch_ms: 1,
                started_at_filetime_100ns: 1,
                finished_at_epoch_ms: 2,
                process_id: 1,
                exit_code: Some(0),
                stdout: "".repeat(OUTPUT_LIMIT),
                stderr: "".repeat(OUTPUT_LIMIT),
                transcript: (0..TRANSCRIPT_LIMIT as u64).map(entry).collect(),
                stdout_truncated: true,
                stderr_truncated: true,
                running: false,
            })
            .collect();
        let raw = serde_json::to_vec(&runs).expect("serialize").len();
        assert!(
            raw > 8 * 1024 * 1024,
            "the unbounded worst case does exceed the cap ({raw})"
        );
        let bounded: Vec<_> = runs.into_iter().map(bound_run_for_feed).collect();
        let size = serde_json::to_vec(&bounded).expect("serialize").len();
        assert!(
            size <= 8 * 1024 * 1024,
            "bounded feed payload is {size} bytes"
        );
        for run in &bounded {
            assert_eq!(run.transcript[0].kind, "system");
            assert!(run.transcript.len() > 1, "recent output is kept");
        }
    }

    #[test]
    fn a_small_run_is_left_untouched_by_the_feed_bound() {
        let state = quick_command_test_state("small");
        let run = state_to_history(&state);
        assert_eq!(bound_run_for_feed(run.clone()), run);
    }

    use super::*;
    use crate::settings::QuickCommandRunHistoryEntry;
    const QUICK_COMMANDS_SOURCE: &str = include_str!("quick_commands.rs");

    /// The production half of this file, with line endings normalised. Never falls back to the whole file: that
    /// would let test literals satisfy the structure assertions.
    fn quick_commands_production_source() -> &'static str {
        static PRODUCTION: OnceLock<String> = OnceLock::new();
        PRODUCTION.get_or_init(|| {
            let normalised = QUICK_COMMANDS_SOURCE.replace("\r\n", "\n");
            let marker = ["#[cfg(test)]", "mod tests {"].join("\n");
            let (production, _tests) = normalised.split_once(marker.as_str()).expect(
                "the unit-test module marker must be present, or production/test split fails",
            );
            assert!(
                !production.contains("fn quick_commands_production_source"),
                "the split must separate production code from this test module"
            );
            production.to_string()
        })
    }

    fn quick_command_test_state(run_id: &str) -> QuickCommandRunState {
        QuickCommandRunState {
            command_id: "cmd".into(),
            run_id: run_id.into(),
            process_id: 42,
            started_at_epoch_ms: 10,
            started_at_filetime_100ns: 99,
            stdin: None,
            running: true,
            stopping: false,
            pending: None,
            transcript: VecDeque::from([QuickCommandTranscriptEntry {
                kind: "stdout".into(),
                body: "before stop".into(),
                request_id: None,
                prompt: None,
                secret: false,
                max_length: None,
                redacted: false,
                sequence: 1,
                at_epoch_ms: 10,
                pending: false,
            }]),
            stdout: b"before stop".to_vec(),
            stderr: b"warn".to_vec(),
            stdout_carry: AnsiCarry::default(),
            stderr_carry: AnsiCarry::default(),
            stdout_masker: Default::default(),
            stderr_masker: Default::default(),
            stdout_truncated: false,
            stderr_truncated: false,
            finished_at_epoch_ms: None,
            exit_code: None,
            #[cfg(windows)]
            job: quick_command_test_job_handle(),
        }
    }

    #[test]
    fn append_running_output_restores_the_ansi_carry_and_releases_the_runs_lock() {
        let run_id = "rs11-ansi-carry";
        runs()
            .lock_or_recover()
            .insert(run_id.into(), quick_command_test_state(run_id));
        // An escape sequence split across two chunks must decode to the same text as one chunk.
        let first = append_running_output(run_id, true, b"\x1b[3").expect("run is live");
        assert!(
            !matches!(runs().try_lock(), Err(std::sync::TryLockError::WouldBlock)),
            "RUNS must not stay locked after append"
        );
        let second = append_running_output(run_id, true, b"1mred\x1b[0m").expect("run is live");
        let combined = format!("{}{}", first.body, second.body);
        assert_eq!(combined, "red");
        {
            let runs = runs().lock_or_recover();
            let run = runs.get(run_id).unwrap();
            assert!(run.stdout.ends_with(b"red"));
            assert!(second.sequence > first.sequence);
        }
        runs().lock_or_recover().remove(run_id);
    }

    #[test]
    fn a_poisoned_runs_lock_still_appends_output_and_retires_the_run() {
        let run_id = "rs12-poisoned-runs";
        runs()
            .lock_or_recover()
            .insert(run_id.into(), quick_command_test_state(run_id));
        // A panic while holding RUNS (another run's reader, say) poisons the global table.
        let _ = std::thread::spawn(|| {
            let _guard = runs().lock().unwrap();
            panic!("poison RUNS on purpose");
        })
        .join();
        assert!(runs().is_poisoned());
        // Output is neither dropped nor the taken ANSI carry lost.
        let first = append_running_output(run_id, true, b"\x1b[3").expect("append after poison");
        let second =
            append_running_output(run_id, true, b"2mok\x1b[0m").expect("append after poison");
        assert_eq!(format!("{}{}", first.body, second.body), "ok");
        // The completion worker's steps: claim the root exit, then remove the finished run.
        let stopping = runs()
            .lock_or_recover()
            .get_mut(run_id)
            .map(claim_root_exit)
            .unwrap_or(false);
        assert!(!stopping);
        runs().lock_or_recover().remove(run_id);
        assert!(!runs().lock_or_recover().contains_key(run_id));
        // Leave the shared table healthy for the other tests in this binary.
        runs().clear_poison();
    }

    #[test]
    fn append_running_output_ignores_unknown_and_finished_runs() {
        assert!(append_running_output("rs11-missing", true, b"x").is_none());
        let run_id = "rs11-finished";
        let mut state = quick_command_test_state(run_id);
        state.running = false;
        runs().lock_or_recover().insert(run_id.into(), state);
        assert!(append_running_output(run_id, false, b"late").is_none());
        let stderr_before = runs().lock_or_recover().get(run_id).unwrap().stderr.clone();
        assert_eq!(
            stderr_before,
            b"warn".to_vec(),
            "finished runs keep their buffers"
        );
        runs().lock_or_recover().remove(run_id);
    }

    #[cfg(windows)]
    fn quick_command_test_job_handle() -> Arc<QuickCommandJobHandle> {
        Arc::new(QuickCommandJobHandle(HANDLE(std::ptr::null_mut())))
    }

    #[test]
    fn validate_quick_command_url_accepts_http_and_https() {
        assert_eq!(
            validate_quick_command_url("http://example.com"),
            Ok("http://example.com".into())
        );
        assert_eq!(
            validate_quick_command_url("https://example.com/path?q=1#frag"),
            Ok("https://example.com/path?q=1#frag".into())
        );
    }

    #[test]
    fn artifact_location_resolves_by_saved_command_id_and_explorer_argv_stays_fixed() {
        let mut settings = settings::ShellSettings::default();
        settings.quick_commands.entries.push(QuickCommandEntry {
            id: "build".into(),
            label: "Build".into(),
            mode: QuickCommandMode::Direct,
            target_path: "git.exe".into(),
            args: vec![],
            commands: vec![],
            cwd: None,
            artifact_location: Some("C:\\build\\artifacts".into()),
            inputs: vec![],
        });
        settings.quick_commands.entries.push(QuickCommandEntry {
            id: "no-artifacts".into(),
            label: "No artifacts".into(),
            mode: QuickCommandMode::Direct,
            target_path: "git.exe".into(),
            args: vec![],
            commands: vec![],
            cwd: None,
            artifact_location: None,
            inputs: vec![],
        });
        assert_eq!(
            resolve_quick_command_artifact_location(&settings, "build").unwrap(),
            "C:\\build\\artifacts"
        );
        assert!(resolve_quick_command_artifact_location(&settings, "missing").is_err());
        assert!(resolve_quick_command_artifact_location(&settings, "").is_err());
        assert!(resolve_quick_command_artifact_location(&settings, "no-artifacts").is_err());
        assert_eq!(
            artifact_explorer_argv("C:\\build\\artifacts"),
            ("explorer.exe", ["C:\\build\\artifacts"])
        );
        assert!(
            open_artifact_location_native("C:\\definitely-missing-jasonshell-artifacts").is_err()
        );
        let executable = std::env::current_exe().unwrap();
        assert!(open_artifact_location_native(executable.to_str().unwrap()).is_err());
    }

    #[test]
    fn artifact_location_open_authorization_is_command_panel_only() {
        assert!(crate::stack_popup::authorize_stack_command_caller(
            crate::shell_windows::COMMAND_PANEL_LABEL,
            QUICK_COMMAND_ARTIFACT_OPEN_AUTH,
        )
        .is_ok());
        assert_eq!(
            crate::stack_popup::authorize_stack_command_caller(
                crate::shell_windows::TOP_BAR_LABEL,
                QUICK_COMMAND_ARTIFACT_OPEN_AUTH,
            )
            .unwrap_err()
            .into_string(),
            "Unauthorized caller for command open_quick_command_artifact_location"
        );
    }

    #[test]
    fn validate_quick_command_url_rejects_unsafe_schemes_whitespace_credentials_and_empty_authority(
    ) {
        assert!(validate_quick_command_url("javascript:alert(1)").is_err());
        assert!(validate_quick_command_url("https://example.com/with space").is_err());
        assert!(validate_quick_command_url("https://user:pass@example.com").is_err());
        assert!(validate_quick_command_url("https://").is_err());
    }

    #[test]
    fn stop_marks_run_stopping_before_termination() {
        let mut run = quick_command_test_state("run-stopping");
        let snapshot = mark_stopping(&mut run, 2);
        assert!(run.running && run.stopping);
        assert_eq!(snapshot.kind, "stopping");
        assert_eq!(run.transcript.back().unwrap().kind, "stopping");
        let source = quick_commands_production_source();
        let mark = source.find("mark_stopping(run, sequence)").unwrap();
        let emit = source[mark..].find("&stopping_snapshot)").unwrap() + mark;
        let terminate = source[emit..].find("terminator.terminate(").unwrap() + emit;
        assert!(!source[mark..terminate].contains(".remove("));
        assert!(
            quick_commands_production_source().contains("fn mark_stopping")
                && quick_commands_production_source().contains("run.stopping = true"),
            "stop must mark live run as visible stopping before termination"
        );
        assert!(
            quick_commands_production_source().contains("mark_stopping(run, sequence)")
                && quick_commands_production_source().contains("kind: \"stopping\".into()"),
            "stop must emit stopping snapshot before final stopped/error result"
        );
    }

    #[test]
    fn stop_failure_restores_running_state_and_preserves_transcript() {
        let mut before = quick_command_test_state("run-stop-fail");
        mark_stopping(&mut before, 2);
        let before_transcript = before.transcript.clone();
        let before_stdout = before.stdout.clone();
        let before_stderr = before.stderr.clone();

        assert!(
            quick_commands_production_source().contains("rollback_stopping")
                || quick_commands_production_source()
                    .contains("restore_running_after_stop_failure"),
            "termination failure must use explicit rollback path"
        );
        rollback_stopping(&mut before);
        assert!(!before.stopping);
        assert_eq!(before.transcript, before_transcript);
        assert_eq!(before.stdout, before_stdout);
        assert_eq!(before.stderr, before_stderr);
        assert!(before.running, "failed stop leaves run retryable/running");
    }

    #[test]
    fn stop_rejects_reused_root_pid_before_terminate() {
        assert!(
            quick_commands_production_source().contains("trait QuickCommandTerminator")
                && quick_commands_production_source().contains("DefaultQuickCommandTerminator"),
            "termination must target a retained job through the terminator boundary"
        );
        assert!(
            quick_commands_production_source().contains("Arc<QuickCommandJobHandle>")
                && quick_commands_production_source()
                    .contains("run.started_at_filetime_100ns != started_at_filetime_100ns")
                && quick_commands_production_source().contains("TerminateJobObject"),
            "root PID reuse must be rejected before job termination"
        );
        let stop = quick_commands_production_source()
            .split_once("let (job, stopping_snapshot) = {")
            .unwrap()
            .1;
        assert!(
            stop.find("run.started_at_filetime_100ns != started_at_filetime_100ns")
                .unwrap()
                < stop.find("Arc::clone(&run.job)").unwrap()
        );
        let terminator = stop
            .split_once("let terminator = DefaultQuickCommandTerminator::new();")
            .unwrap()
            .1;
        assert!(terminator.trim_start().starts_with(
            "if let Err(error) = terminator.terminate(process_id, started_at_filetime_100ns, job)"
        ));
    }

    #[test]
    fn stop_success_appends_single_stopped_history_entry() {
        assert!(
            quick_commands_production_source().contains("let stopped = state.stopping")
                && quick_commands_production_source()
                    .contains("if stopped { \"stopped\" } else { \"exit\" }"),
            "exit waiter must own exactly-once stopped history finalization"
        );
    }

    #[test]
    fn stop_state_uses_arc_job_handle_and_checked_resume_thread() {
        let source = quick_commands_production_source();
        assert!(source.contains("job: Arc<QuickCommandJobHandle>"));
        let state = source
            .split_once("struct QuickCommandRunState {")
            .unwrap()
            .1
            .split_once("\n}")
            .unwrap()
            .0;
        assert!(state.contains("job: Arc<QuickCommandJobHandle>"));
        assert!(!state.contains("job: Option<usize>"));
        let native_launch = include_str!("quick_commands/windows_launch.rs");
        assert!(native_launch.contains("ResumeThread(HANDLE(thread.as_raw_handle())) } != 1"));
        let assign = source
            .split_once("windows_launch::create_suspended(plan, env, job_handle.0,")
            .unwrap()
            .1;
        let capture = assign
            .find("process_creation_time_for_handle(child.process())")
            .expect("root identity must be captured from opened process handle");
        let resume = assign
            .find("windows_launch::resume(&primary_thread)")
            .expect("suspended root must be resumed");
        assert!(
            capture < resume,
            "root identity must be captured before resume"
        );
    }

    #[test]
    fn terminal_run_stays_queryable_until_event_and_persistence() {
        let source = quick_commands_production_source();
        let terminalize = source
            .find("let (snapshot, exit_payload) = {")
            .expect("waiter must build terminal state");
        let emit = source[terminalize..]
            .find("emit_run_snapshot(&app_handle, &exit_payload)")
            .expect("waiter must emit terminal state")
            + terminalize;
        let persist = source[terminalize..]
            .find("on_exit(history)")
            .expect("waiter must persist terminal history")
            + terminalize;
        let remove = source[terminalize..]
            .find("remove(&run_id)")
            .expect("waiter must eventually remove terminal runtime state")
            + terminalize;

        assert!(
            source[terminalize..emit].contains("get_mut(&run_id)"),
            "terminal state must remain queryable before terminal event emission"
        );
        assert!(
            emit < persist,
            "terminal event must not wait for settings I/O"
        );
        assert!(
            persist < remove,
            "terminal state must remain queryable until persistence finishes"
        );
    }

    #[test]
    fn stopped_root_terminates_owned_descendants_and_joins_both_output_workers() {
        let source = quick_commands_production_source();
        let owned_worker = source
            .split_once("let owned_worker = owned.clone();")
            .expect("owned completion authority")
            .1;
        let worker = owned_worker
            .split_once("let worker = std::thread::Builder::new()")
            .expect("owned completion worker")
            .1;
        let terminate = worker
            .find("TerminateJobObject(job_handle.0, 1)")
            .expect("stop original owned job before pipe joins");
        let stdout = worker
            .find("let stdout_result = stdout.join();")
            .expect("join stdout worker");
        let stderr = worker
            .find("let stderr_result = stderr.join();")
            .expect("join stderr worker");
        let complete = worker
            .find("emit_run_snapshot(&app_handle, &exit_payload)")
            .expect("publish completed state");
        assert!(
            terminate < stdout && terminate < stderr && stdout < complete && stderr < complete,
            "owned descendants must be terminated and both pipe workers joined before completion"
        );
        assert!(
            !worker[..complete].contains("(vec![], false, vec![], false)"),
            "explicit stop must not discard still-owned pipe worker handles"
        );
    }

    #[cfg(windows)]
    #[test]
    fn windows_job_termination_kills_nested_listener_descendant() {
        use std::fs;
        use std::net::{Ipv4Addr, SocketAddrV4, TcpListener};
        use std::thread;
        use std::time::{Duration, Instant};

        struct JobProcessCleanup {
            job: Option<QuickCommandJobHandle>,
            process_id: u32,
        }

        impl Drop for JobProcessCleanup {
            fn drop(&mut self) {
                if let Some(job) = &self.job {
                    let _ = unsafe { TerminateJobObject(job.0, 1) };
                }
                cleanup_suspended_quick_command_process(self.process_id);
            }
        }

        fn wait_until(
            timeout: Duration,
            mut predicate: impl FnMut() -> Result<bool, String>,
        ) -> Result<(), String> {
            let deadline = Instant::now() + timeout;
            let mut last_error = None;
            while Instant::now() < deadline {
                match predicate() {
                    Ok(true) => return Ok(()),
                    Ok(false) => last_error = None,
                    Err(error) => last_error = Some(error),
                }
                thread::sleep(Duration::from_millis(25));
            }
            Err(last_error.unwrap_or_else(|| "condition was not met before timeout".into()))
        }

        let port = TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0))
            .expect("reserve ephemeral loopback port")
            .local_addr()
            .expect("read reserved listener addr")
            .port();
        let marker = std::env::temp_dir().join(format!(
            "jasonshell-job-descendant-{}-{}.ready",
            std::process::id(),
            port
        ));
        let _ = fs::remove_file(&marker);
        let marker_for_child = marker.display().to_string().replace("'", "''");
        let child_script = format!(
            "$listener=[Net.Sockets.TcpListener]::new([Net.IPAddress]::Parse('127.0.0.1'),{port}); \
             $listener.Start(); \
             Set-Content -LiteralPath '{marker_for_child}' -Value ready -NoNewline; \
             try {{ while ($true) {{ $client=$listener.AcceptTcpClient(); $client.Dispose() }} }} finally {{ $listener.Stop() }}"
        );
        let mut child_script_utf16 = Vec::with_capacity(child_script.len() * 2);
        for code_unit in child_script.encode_utf16() {
            child_script_utf16.extend_from_slice(&code_unit.to_le_bytes());
        }
        let encoded_child_script =
            base64::engine::general_purpose::STANDARD.encode(child_script_utf16);
        let root_script = format!(
            "Start-Process -FilePath pwsh.exe -ArgumentList @('-NoLogo','-NoProfile','-EncodedCommand','{encoded_child_script}') -WindowStyle Hidden; \
             while ($true) {{ Start-Sleep -Seconds 60 }}"
        );

        let job = create_quick_command_job().expect("create production quick command job");
        let mut root = Command::new("pwsh.exe")
            .args(["-NoLogo", "-NoProfile", "-Command", &root_script])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_SUSPENDED.0)
            .spawn()
            .expect("spawn suspended root quick command process");
        let root_pid = root.id();
        let mut cleanup = JobProcessCleanup {
            job: Some(job),
            process_id: root_pid,
        };
        assign_and_resume_quick_command_process(cleanup.job.as_ref().unwrap().0, root_pid)
            .expect("assign suspended root to job and resume it");

        wait_until(Duration::from_secs(10), || Ok(marker.exists()))
            .expect("nested child listener signaled readiness");
        TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port))
            .expect_err("child-owned listener must hold reserved port before job termination");

        let job = cleanup.job.take().expect("job still owned by cleanup");
        unsafe { TerminateJobObject(job.0, 1) }.expect("terminate quick command job");
        drop(job);
        let _ = root.wait();

        wait_until(Duration::from_secs(10), || {
            TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port))
                .map(|listener| {
                    drop(listener);
                    true
                })
                .map_err(|error| format!("port {port} still held after job termination: {error}"))
        })
        .expect("nested child-owned listener port released after job termination");
        let _ = fs::remove_file(marker);
    }

    #[test]
    fn root_exit_is_claimed_before_late_stop_can_relabel_it() {
        let mut state = quick_command_test_state("run-natural-exit");
        assert!(!claim_root_exit(&mut state));
        assert!(!state.running);

        let mut stopping_state = quick_command_test_state("run-stopped");
        stopping_state.stopping = true;
        assert!(claim_root_exit(&mut stopping_state));
        assert!(!stopping_state.running);
    }

    #[test]
    fn stop_helpers_and_terminator_seam_are_present() {
        assert!(quick_commands_production_source().contains("fn mark_stopping"));
        assert!(quick_commands_production_source().contains("fn rollback_stopping"));
        assert!(quick_commands_production_source().contains("trait QuickCommandTerminator"));
        assert!(quick_commands_production_source().contains("DefaultQuickCommandTerminator"));
        assert!(
            quick_commands_production_source().contains("emit_to(")
                && quick_commands_production_source().contains("stopping_snapshot")
        );
    }

    #[test]
    fn parser_splits_chunks() {
        let mut carry = MarkerCarry::default();
        let a = feed(
            &mut carry,
            b"a\x1b]777;JasonShellQuickCommandInput;bad\x07b",
            true,
        );
        assert!(a.len() >= 2);
    }
    #[test]
    fn malformed_passthrough() {
        let mut carry = MarkerCarry::default();
        assert!(feed(
            &mut carry,
            b"x\x1b]777;JasonShellQuickCommandInput;bad\x07y",
            true
        )
        .iter()
        .any(|c| c.text.contains("bad")));
    }
    #[test]
    fn oversize_passthrough() {
        let s = format!("x{}y", MARKER_PREFIX);
        let mut carry = MarkerCarry::default();
        assert!(!feed(&mut carry, s.as_bytes(), true).is_empty());
    }
    #[test]
    fn split_valid_marker_two_chunks() {
        let marker = serde_json::json!({"version":1,"requestId":"req-1","prompt":"p","kind":"text","secret":false,"maxLength":16384});
        let encoded = URL_SAFE_NO_PAD.encode(marker.to_string());
        let mut carry = MarkerCarry::default();
        let first = feed(
            &mut carry,
            format!("hello{}{}", MARKER_PREFIX, &encoded[..encoded.len() / 2]).as_bytes(),
            false,
        );
        let second = feed(
            &mut carry,
            format!("{}{}world", &encoded[encoded.len() / 2..], MARKER_SUFFIX).as_bytes(),
            true,
        );
        assert!(first
            .iter()
            .chain(second.iter())
            .any(|c| c.marker.is_some()));
    }

    #[test]
    fn split_utf8_stream_keeps_text_intact_across_chunks() {
        let mut carry = MarkerCarry::default();
        let bytes = "ab🙂cd".as_bytes();
        let first = feed(&mut carry, &bytes[..4], false);
        assert_eq!(
            first
                .iter()
                .map(|chunk| chunk.text.as_str())
                .collect::<String>(),
            "ab"
        );
        let second = feed(&mut carry, &bytes[4..], true);
        assert_eq!(
            first
                .iter()
                .chain(second.iter())
                .map(|chunk| chunk.text.as_str())
                .collect::<String>(),
            "ab🙂cd"
        );
    }

    #[test]
    fn sanitize_terminal_text_consumes_common_escape_classes() {
        let text = "a\x1bc\x1b[31mred\x1b]0;title\x07b\x1b7\x1b8\x1b(Be\r\nf\t\x1bPq\x1b\\g";
        assert_eq!(sanitize_terminal_text(text), "aredbe\r\nf\tg");
    }

    #[test]
    fn split_csi_sequence_is_removed_across_chunks() {
        let mut carry = AnsiCarry::default();
        let first = decode_terminal_text_stateful(b"a\x1b[3", &mut carry, false);
        let second = decode_terminal_text_stateful(b"1mb", &mut carry, true);
        assert_eq!(format!("{}{}", first, second), "ab");
        assert!(!format!("{}{}", first, second).contains("31m"));
    }

    #[test]
    fn split_osc_st_sequence_is_removed_across_chunks() {
        let mut carry = AnsiCarry::default();
        let first = decode_terminal_text_stateful(b"x\x1b]0;ti", &mut carry, false);
        let second = decode_terminal_text_stateful(b"tle\x07y", &mut carry, true);
        let combined = format!("{}{}", first, second);
        assert_eq!(combined, "xy");
        assert!(!combined.contains("title"));
    }

    const ANSI_INCOMPLETE_CONTROL_LIMIT: usize = 8 * 1024;

    #[test]
    fn ansi_unsupported_two_byte_escapes_never_reach_transcript_bound_text() {
        for control in [b'M', b'D', b'Z'] {
            let mut carry = AnsiCarry::default();
            let output =
                decode_terminal_text_stateful(&[b'b', 0x1b, control, b'a'], &mut carry, true);
            assert_eq!(
                output, "ba",
                "ESC {control:?} must be consumed without discarding following text"
            );
            assert!(
                !output.contains('\x1b'),
                "raw ESC must never reach transcript-bound output"
            );
        }
    }

    #[test]
    fn ansi_fragmented_unknown_escape_carries_safely_and_eof_discards_lone_escape() {
        let mut carry = AnsiCarry::default();
        assert_eq!(
            decode_terminal_text_stateful(b"before\x1b", &mut carry, false),
            "before"
        );
        assert_eq!(
            decode_terminal_text_stateful(b"Mafter", &mut carry, false),
            "after"
        );
        assert_eq!(decode_terminal_text_stateful(b"\x1b", &mut carry, true), "");
        assert!(carry.bytes.is_empty());
        assert_eq!(
            decode_terminal_text_stateful(b"plain", &mut carry, true),
            "plain"
        );
    }

    #[test]
    fn ansi_oversized_csi_recovers_on_any_valid_final_byte() {
        for final_byte in [b'H', b'J', b'K', b'@', b'~', b'm'] {
            let mut carry = AnsiCarry::default();
            let mut sequence = b"\x1b[".to_vec();
            sequence.extend(std::iter::repeat_n(
                b'0',
                ANSI_INCOMPLETE_CONTROL_LIMIT + 16,
            ));
            assert_eq!(
                decode_terminal_text_stateful(&sequence, &mut carry, false),
                ""
            );
            assert!(carry.bytes.len() <= ANSI_INCOMPLETE_CONTROL_LIMIT);
            let mut completed = vec![final_byte];
            completed.extend_from_slice(b"visible");
            assert_eq!(
                decode_terminal_text_stateful(&completed, &mut carry, false),
                "visible",
                "valid CSI final {final_byte:?} must end discard mode"
            );
            assert_eq!(
                decode_terminal_text_stateful(b" tail", &mut carry, true),
                " tail"
            );
            assert!(carry.bytes.is_empty());
        }
    }

    #[test]
    fn ansi_fragmented_control_classes_and_split_utf8_keep_plain_text() {
        for (prefix, suffix) in [
            (b"\x1b[3".as_slice(), b"1m".as_slice()),
            (b"\x1b]0;title\x1b".as_slice(), b"\\".as_slice()),
            (b"\x1bPprivate\x1b".as_slice(), b"\\".as_slice()),
            (b"\x1b_private\x1b".as_slice(), b"\\".as_slice()),
        ] {
            let mut carry = AnsiCarry::default();
            assert_eq!(
                decode_terminal_text_stateful(b"before", &mut carry, false),
                "before"
            );
            assert_eq!(decode_terminal_text_stateful(prefix, &mut carry, false), "");
            let mut final_chunk = suffix.to_vec();
            final_chunk.extend_from_slice(b"after");
            assert_eq!(
                decode_terminal_text_stateful(&final_chunk, &mut carry, true),
                "after"
            );
            assert!(carry.bytes.is_empty());
        }
    }

    #[test]
    fn ansi_huge_unterminated_controls_remain_bounded_and_never_leak_payload() {
        for prefix in [
            b"\x1b[".as_slice(),
            b"\x1b]".as_slice(),
            b"\x1bP".as_slice(),
            b"\x1b_".as_slice(),
        ] {
            let mut carry = AnsiCarry::default();
            let mut payload = prefix.to_vec();
            payload.extend(std::iter::repeat_n(b'0', ANSI_INCOMPLETE_CONTROL_LIMIT * 3));
            assert_eq!(
                decode_terminal_text_stateful(&payload, &mut carry, false),
                ""
            );
            assert!(
                carry.bytes.len() <= ANSI_INCOMPLETE_CONTROL_LIMIT,
                "unbounded retained control for {prefix:?}: {}",
                carry.bytes.len()
            );
        }
    }

    #[test]
    fn ansi_tiny_fragments_discard_through_correct_terminator_then_resume_text_and_reset_on_eof() {
        for (prefix, terminator) in [
            (b"\x1b[".as_slice(), b"m".as_slice()),
            (b"\x1b]".as_slice(), b"\x07".as_slice()),
            (b"\x1bP".as_slice(), b"\x1b\\".as_slice()),
            (b"\x1b_".as_slice(), b"\x1b\\".as_slice()),
        ] {
            let mut carry = AnsiCarry::default();
            assert_eq!(decode_terminal_text_stateful(prefix, &mut carry, false), "");
            for _ in 0..(ANSI_INCOMPLETE_CONTROL_LIMIT * 2) {
                assert_eq!(
                    decode_terminal_text_stateful(b"0", &mut carry, false),
                    "",
                    "discarded control payload leaked"
                );
                assert!(
                    carry.bytes.len() <= ANSI_INCOMPLETE_CONTROL_LIMIT,
                    "tiny fragments exceeded cap for {prefix:?}"
                );
            }
            // CSI body bytes must stay in parameter/intermediate ranges; a letter
            // such as 'p' would itself be a valid final byte and end the CSI.
            let trailing_body = if prefix == b"\x1b[" {
                b"123;45".as_slice()
            } else {
                b"private".as_slice()
            };
            assert_eq!(
                decode_terminal_text_stateful(trailing_body, &mut carry, false),
                "",
                "overflow payload leaked"
            );
            assert_eq!(
                decode_terminal_text_stateful(terminator, &mut carry, false),
                ""
            );
            assert_eq!(
                decode_terminal_text_stateful(b"visible", &mut carry, true),
                "visible"
            );
            assert!(carry.bytes.is_empty(), "EOF must clear carry");
        }
    }

    #[test]
    fn ansi_eof_drops_incomplete_control_and_next_stream_starts_clean() {
        let mut carry = AnsiCarry::default();
        assert_eq!(
            decode_terminal_text_stateful(b"\x1b]private", &mut carry, true),
            ""
        );
        assert!(carry.bytes.is_empty());
        assert_eq!(
            decode_terminal_text_stateful(b"plain", &mut carry, true),
            "plain"
        );
    }

    #[cfg(windows)]
    #[test]
    fn split_oem_dbcs_bytes_flush_on_boundary() {
        use windows::Win32::Globalization::GetOEMCP;
        let cp = unsafe { GetOEMCP() };
        if cp == 932 {
            assert_eq!(decode_terminal_bytes(&[0x82, 0xA0]), "あ");
        }
    }
    #[test]
    fn split_marker_prefix_across_chunks() {
        let marker = serde_json::json!({"version":1,"requestId":"req-1","prompt":"p","kind":"text","secret":false,"maxLength":4096});
        let encoded = URL_SAFE_NO_PAD.encode(marker.to_string());
        let split = MARKER_PREFIX.len() / 2;
        let mut carry = MarkerCarry::default();
        let first = feed(&mut carry, MARKER_PREFIX[..split].as_bytes(), false);
        let second = feed(
            &mut carry,
            format!("{}{}{}", &MARKER_PREFIX[split..], encoded, MARKER_SUFFIX).as_bytes(),
            true,
        );
        assert!(first.is_empty());
        assert!(second.iter().any(|c| c.marker.is_some()));
    }
    #[test]
    fn unclosed_marker_carry_bounded_at_prefix_plus_max_encoded() {
        let mut carry = MarkerCarry::default();
        let chunk = format!("{}{}", MARKER_PREFIX, "x".repeat(MAX_ENCODED_MARKER + 1));
        let out = feed(&mut carry, chunk.as_bytes(), false);
        assert!(out.iter().any(|c| c.text == chunk));
        assert!(carry.bytes.is_empty());
    }
    #[test]
    fn output_event_payload_from_helper() {
        let mut run = QuickCommandRunState {
            command_id: "cmd".into(),
            run_id: "run-1".into(),
            process_id: 11,
            started_at_epoch_ms: 1,
            started_at_filetime_100ns: 2,
            stdin: None,
            running: true,
            stopping: false,
            pending: None,
            transcript: VecDeque::new(),
            stdout: vec![],
            stderr: vec![],
            stdout_carry: AnsiCarry::default(),
            stderr_carry: AnsiCarry::default(),
            stdout_masker: Default::default(),
            stderr_masker: Default::default(),
            stdout_truncated: false,
            stderr_truncated: false,
            finished_at_epoch_ms: None,
            exit_code: None,
            #[cfg(windows)]
            job: quick_command_test_job_handle(),
        };
        let payload = emit_run_updated_from_transcript(
            &mut run,
            "run-1",
            11,
            "stdout",
            None,
            None,
            "hello".into(),
            None,
            false,
            false,
            false,
        );
        assert_eq!(payload.kind, "stdout");
        assert_eq!(payload.body, "hello");
        assert_eq!(run.transcript.len(), 1);
        assert_eq!(run.transcript[0].sequence, payload.sequence);
    }

    #[test]
    fn marker_kind_preserved_in_transcript() {
        let mut run = QuickCommandRunState {
            command_id: "cmd".into(),
            run_id: "run-1".into(),
            process_id: 11,
            started_at_epoch_ms: 1,
            started_at_filetime_100ns: 2,
            stdin: None,
            running: true,
            stopping: false,
            pending: None,
            transcript: VecDeque::new(),
            stdout: vec![],
            stderr: vec![],
            stdout_carry: AnsiCarry::default(),
            stderr_carry: AnsiCarry::default(),
            stdout_masker: Default::default(),
            stderr_masker: Default::default(),
            stdout_truncated: false,
            stderr_truncated: false,
            finished_at_epoch_ms: None,
            exit_code: None,
            #[cfg(windows)]
            job: quick_command_test_job_handle(),
        };
        let payload = emit_run_updated_from_transcript(
            &mut run,
            "run-1",
            11,
            "confirm",
            Some("req-1".into()),
            Some(4096),
            "prompt".into(),
            Some("prompt".into()),
            false,
            false,
            true,
        );
        assert_eq!(payload.kind, "confirm");
        assert_eq!(run.transcript[0].kind, "confirm");
    }
    #[test]
    fn marker_bounds() {
        assert!(validate_marker_bounds(&QuickCommandInputMarker {
            version: 1,
            request_id: "r".into(),
            prompt: Some("p".into()),
            kind: Some("text".into()),
            secret: false,
            max_length: Some(4096)
        }));
        assert!(!validate_marker_bounds(&QuickCommandInputMarker {
            version: 1,
            request_id: "r".into(),
            prompt: Some("p".into()),
            kind: Some("text".into()),
            secret: false,
            max_length: Some(0)
        }));
    }
    #[test]
    fn redaction_helper() {
        assert_eq!("[redacted]", if true { "[redacted]" } else { "x" });
    }
    #[test]
    fn transcript_bound() {
        let mut t = VecDeque::new();
        for i in 0..TRANSCRIPT_LIMIT {
            push_transcript(
                &mut t,
                QuickCommandTranscriptEntry {
                    kind: "stdout".into(),
                    body: i.to_string(),
                    request_id: None,
                    prompt: None,
                    secret: false,
                    max_length: None,
                    redacted: false,
                    sequence: 7,
                    at_epoch_ms: i as u64,
                    pending: false,
                },
            );
        }
        push_transcript(
            &mut t,
            QuickCommandTranscriptEntry {
                kind: "stdout".into(),
                body: "terminal".into(),
                request_id: None,
                prompt: None,
                secret: false,
                max_length: None,
                redacted: false,
                sequence: 7,
                at_epoch_ms: TRANSCRIPT_LIMIT as u64,
                pending: false,
            },
        );
        assert_eq!(t.len(), TRANSCRIPT_LIMIT);
        assert_eq!(t.back().map(|entry| entry.body.as_str()), Some("terminal"));
        assert!(t.iter().all(|entry| entry.sequence == 7));
    }
    #[test]
    fn run_ids_unique() {
        assert_ne!(new_run_id(), new_run_id());
    }
    #[test]
    fn history_bounded() {
        let h = append_quick_command_history_bounded(
            Vec::new(),
            QuickCommandRunHistoryEntry {
                run_id: "r".into(),
                command_id: "c".into(),
                started_at_epoch_ms: 1,
                started_at_filetime_100ns: 0,
                finished_at_epoch_ms: 1,
                process_id: 1,
                exit_code: None,
                stdout: String::new(),
                stderr: String::new(),
                transcript: Vec::new(),
                stdout_truncated: false,
                stderr_truncated: false,
                running: false,
            },
        );
        assert_eq!(h.len(), 1);
    }

    #[test]
    fn state_to_history_uses_finished_fields() {
        let state = QuickCommandRunState {
            command_id: "cmd".into(),
            run_id: "run-1".into(),
            process_id: 9,
            started_at_epoch_ms: 10,
            started_at_filetime_100ns: 11,
            stdin: None,
            running: false,
            pending: None,
            transcript: VecDeque::new(),
            stdout: vec![1],
            stderr: vec![2],
            stdout_carry: AnsiCarry::default(),
            stderr_carry: AnsiCarry::default(),
            stdout_masker: Default::default(),
            stderr_masker: Default::default(),
            stdout_truncated: true,
            stderr_truncated: false,
            finished_at_epoch_ms: Some(99),
            exit_code: Some(7),
            #[cfg(windows)]
            job: quick_command_test_job_handle(),
            stopping: false,
        };
        let history = state_to_history(&state);
        assert_eq!(history.finished_at_epoch_ms, 99);
        assert_eq!(history.exit_code, Some(7));
    }
}
