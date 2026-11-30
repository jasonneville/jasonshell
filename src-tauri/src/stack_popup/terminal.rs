use crate::settings::{self, TerminalProfile};
#[cfg(all(test, windows))]
#[path = "../../tests/fixtures/graceful_exit_terminal_probe.rs"]
pub(crate) mod shutdown_test_probe;
use super::terminal_stream::{FrameSink, TerminalStream, REPLAY_RING_BYTES};
use crate::shell_windows;
use crate::sync_ext::LockExt;
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use portable_pty::{native_pty_system, Child as PtyChild, CommandBuilder, MasterPty, PtySize};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tauri::ipc::{Channel, InvokeResponseBody, IpcResponse};
use tauri::{AppHandle, Emitter, Manager, State};
#[cfg(windows)]
use windows::core::PCWSTR;
#[cfg(windows)]
use windows::Win32::Storage::FileSystem::GetShortPathNameW;

pub(crate) const MAX_STACK_TERMINAL_SESSION_ID_LEN: usize = 48;
const MAX_STACK_TERMINAL_WRITE_BYTES: usize = 16 * 1024;
const STACK_TERMINAL_SESSION_PREFIX: &str = "stack-term-";

static STACK_TERMINAL_ID_COUNTER: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StackTerminalStartRequest {
    pub folder_path: String,
    #[serde(default)]
    pub profile: Option<TerminalProfile>,
    #[serde(default)]
    pub target_label: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StackTerminalWriteRequest {
    pub session_id: String,
    pub input: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StackTerminalResizeRequest {
    pub session_id: String,
    pub cols: u16,
    pub rows: u16,
    pub pixel_width: Option<u16>,
    pub pixel_height: Option<u16>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StackTerminalStopRequest {
    pub session_id: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StackTerminalRenameRequest {
    pub session_id: String,
    pub title: String,
}

#[derive(Clone, Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StackTerminalSessionSnapshot {
    pub session_id: String,
    pub profile: TerminalProfile,
    pub cwd: String,
    pub running: bool,
    pub title: String,
    #[specta(type = specta_typescript::Number)]
    pub created_at: u64,
    #[specta(type = Option<specta_typescript::Number>)]
    pub last_output_at: Option<u64>,
    pub command_count: u32,
    pub cols: u16,
    pub rows: u16,
    pub pixel_width: Option<u16>,
    pub pixel_height: Option<u16>,
}

/// One raw Channel message (see `terminal_stream` for the frame format). Sent as a raw body, never as
/// JSON; the specta shape only exists so the command signature is representable.
#[derive(Clone, Debug, specta::Type)]
pub struct TerminalFrame(pub Vec<u8>);

impl IpcResponse for TerminalFrame {
    fn body(self) -> tauri::Result<InvokeResponseBody> {
        Ok(InvokeResponseBody::Raw(self.0))
    }
}

struct ChannelSink(Channel<TerminalFrame>);

impl FrameSink for ChannelSink {
    fn send(&self, frame: Vec<u8>) -> Result<(), String> {
        self.0
            .send(TerminalFrame(frame))
            .map_err(|error| error.to_string())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TerminalProcessPlan {
    pub executable: PathBuf,
    pub args: Vec<String>,
    pub candidates: Vec<PathBuf>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct StackTerminalSize {
    cols: u16,
    rows: u16,
    pixel_width: Option<u16>,
    pixel_height: Option<u16>,
}

/// Managed Tauri state owning every Stack/panel terminal session behind its own mutex (audit RS-10).
///
/// Terminal read/write/resize/poll no longer serializes against clipboard, drag/drop, focus-hold and undo
/// bookkeeping, which live in `StackPopupWindowState` / `StackTransferState` behind their own locks. Lock order: no
/// code path holds the terminal lock together with either of those; the window then transfer order is documented
/// on `StackPopupWindowState`.
#[derive(Default)]
pub(crate) struct StackTerminalState {
    pub(crate) terminal_sessions: StackTerminalRegistry,
}

pub(crate) struct StackTerminalRegistry {
    sessions: HashMap<String, StackTerminalSession>,
    draining: HashMap<String, Arc<Mutex<TerminalDrain>>>,
    /// Sessions whose shell exited on its own. The PTY and process are reaped (see `drain`), but the
    /// session stays listed (`running: false`) and attachable (ring replay, then CLOSED) until the
    /// renderer stops it, its owner window resets, or the app shuts down. Not a live session: it holds
    /// no child, no PTY and no reader, and is bounded by [`MAX_EXITED_SESSIONS`].
    exited: HashMap<String, ExitedSession>,
}

/// Newest naturally exited sessions kept for replay; older ones are forgotten.
const MAX_EXITED_SESSIONS: usize = 32;
static EXITED_SEQUENCE: AtomicU64 = AtomicU64::new(1);

struct ExitedSession {
    snapshot: StackTerminalSessionSnapshot,
    target: String,
    stream: Arc<TerminalStream>,
    sequence: u64,
}

// A timed-out worker remains owned here. Retry observes the SAME worker; only
// a returned session may be retried by a new worker after the old one joined.
struct TerminalDrain {
    snapshot: StackTerminalSessionSnapshot,
    target: String,
    worker:
        Option<thread::JoinHandle<Result<StackTerminalSession, (StackTerminalSession, String)>>>,
    retained: Option<StackTerminalSession>,
    failed: bool,
}

impl Default for StackTerminalRegistry {
    fn default() -> Self {
        Self {
            sessions: HashMap::new(),
            draining: HashMap::new(),
            exited: HashMap::new(),
        }
    }
}

impl StackTerminalRegistry {
    fn insert(&mut self, session: StackTerminalSession) {
        self.sessions.insert(session.id.clone(), session);
    }

    fn request_stop(&mut self, session_id: &str) -> Result<Option<StackTerminalSession>, String> {
        validate_stack_terminal_session_id(session_id)?;
        Ok(self.sessions.remove(session_id))
    }

    fn session_mut(&mut self, session_id: &str) -> Result<&mut StackTerminalSession, String> {
        validate_stack_terminal_session_id(session_id)?;
        self.sessions
            .get_mut(session_id)
            .ok_or_else(|| "Terminal session not found".to_string())
    }

    fn remove(&mut self, session_id: &str) -> Result<StackTerminalSession, String> {
        validate_stack_terminal_session_id(session_id)?;
        self.sessions
            .remove(session_id)
            .ok_or_else(|| "Terminal session not found".to_string())
    }

    /// Records a natural shell exit: the session keeps its listing and its replay ring.
    fn mark_exited(&mut self, session_id: &str) {
        let Some(session) = self.sessions.get_mut(session_id) else {
            return;
        };
        session.running = false;
        let entry = ExitedSession {
            snapshot: session.snapshot(),
            target: session.target_label.clone(),
            stream: Arc::clone(&session.stream),
            sequence: EXITED_SEQUENCE.fetch_add(1, Ordering::Relaxed),
        };
        self.exited.insert(session_id.to_string(), entry);
        while self.exited.len() > MAX_EXITED_SESSIONS {
            let oldest = self
                .exited
                .iter()
                .min_by_key(|(_, entry)| entry.sequence)
                .map(|(id, _)| id.clone());
            match oldest {
                Some(id) => {
                    self.exited.remove(&id);
                }
                None => break,
            }
        }
    }

    /// Authorizes `caller_label` and returns the output stream of a live or exited session.
    fn authorized_stream(
        &self,
        caller_label: &str,
        session_id: &str,
        command: &str,
    ) -> Result<Arc<TerminalStream>, String> {
        validate_stack_terminal_session_id(session_id)?;
        if let Some(session) = self.sessions.get(session_id) {
            authorize_stack_terminal_session_target(caller_label, &session.target_label, command)?;
            return Ok(Arc::clone(&session.stream));
        }
        if let Some(entry) = self.exited.get(session_id) {
            authorize_stack_terminal_session_target(caller_label, &entry.target, command)?;
            return Ok(Arc::clone(&entry.stream));
        }
        Err("Terminal session not found".to_string())
    }

    /// Removes an exited entry for an authorized stop. `Ok(None)` when there is none.
    fn remove_exited(
        &mut self,
        caller_label: &str,
        session_id: &str,
        command: &str,
    ) -> Result<Option<StackTerminalSessionSnapshot>, String> {
        let Some(entry) = self.exited.get(session_id) else {
            return Ok(None);
        };
        authorize_stack_terminal_session_target(caller_label, &entry.target, command)?;
        Ok(self.exited.remove(session_id).map(|entry| entry.snapshot))
    }

    fn list_by_target(&self, target_label: Option<&str>) -> Vec<StackTerminalSessionSnapshot> {
        let mut sessions = self
            .sessions
            .values()
            .filter(|session| {
                target_label
                    .map(|label| session.target_label == label)
                    .unwrap_or(true)
            })
            .map(StackTerminalSession::snapshot)
            .collect::<Vec<_>>();
        sessions.extend(
            self.exited
                .iter()
                .filter(|(id, entry)| {
                    !self.sessions.contains_key(*id)
                        && target_label
                            .map(|label| entry.target == label)
                            .unwrap_or(true)
                })
                .map(|(_, entry)| entry.snapshot.clone()),
        );
        sessions.sort_by_key(|session| session.created_at);
        sessions
    }

    #[cfg(test)]
    fn rename(
        &mut self,
        session_id: &str,
        title: String,
    ) -> Result<StackTerminalSessionSnapshot, String> {
        let title = sanitize_stack_terminal_title(&title)?;
        let session = self.session_mut(session_id)?;
        session.title = title;
        Ok(session.snapshot())
    }

    fn request_stop_by_target(&mut self, target_label: &str) -> Vec<StackTerminalSession> {
        let ids = self
            .sessions
            .values()
            .filter(|session| session.target_label == target_label)
            .map(|session| session.id.clone())
            .collect::<Vec<_>>();
        let mut stopped = Vec::new();
        for id in ids {
            if let Some(session) = self.sessions.remove(&id) {
                stopped.push(session);
            }
        }
        stopped
    }

    #[cfg(test)]
    pub(crate) fn insert_test_session(&mut self, id: String, cwd: PathBuf) {
        self.insert_test_session_for_target(id, cwd, shell_windows::STACK_POPUP_LABEL.to_string());
    }

    #[cfg(test)]
    pub(crate) fn insert_test_session_for_target(
        &mut self,
        id: String,
        cwd: PathBuf,
        target_label: String,
    ) {
        self.sessions.insert(
            id.clone(),
            StackTerminalSession {
                id,
                profile: TerminalProfile::PowerShell,
                cwd,
                child: test_child(),
                reader: None,
                master: None,
                writer: None,
                input_buffer: String::new(),
                stream: TerminalStream::new(REPLAY_RING_BYTES),
                target_label,
                running: true,
                title: "PowerShell".to_string(),
                created_at: stack_terminal_epoch_ms(),
                last_output_at: None,
                command_count: 0,
                size: StackTerminalSize {
                    cols: 120,
                    rows: 30,
                    pixel_width: None,
                    pixel_height: None,
                },
                test_size: None,
            },
        );
    }

    #[cfg(test)]
    fn resize_test_session(
        &mut self,
        session_id: &str,
        cols: u16,
        rows: u16,
        pixel_width: Option<u16>,
        pixel_height: Option<u16>,
    ) -> Result<(), String> {
        validate_stack_terminal_resize_request(session_id, cols, rows, pixel_width, pixel_height)?;
        let session = self.session_mut(session_id)?;
        session.test_size = Some(StackTerminalSize {
            cols,
            rows,
            pixel_width,
            pixel_height,
        });
        Ok(())
    }

    #[cfg(test)]
    fn test_session_size(&self, session_id: &str) -> Option<StackTerminalSize> {
        self.sessions
            .get(session_id)
            .and_then(|session| session.test_size.clone())
    }

    #[cfg(test)]
    fn begin_test_operation(
        &mut self,
        session_id: &str,
    ) -> Result<StackTerminalTestOperation, String> {
        validate_stack_terminal_session_id(session_id)?;
        if self.sessions.contains_key(session_id) {
            Ok(StackTerminalTestOperation {})
        } else {
            Err("Terminal session not found".to_string())
        }
    }
}

#[cfg(test)]
struct StackTerminalTestOperation {}

struct StackTerminalSession {
    id: String,
    profile: TerminalProfile,
    cwd: PathBuf,
    child: Box<dyn PtyChild + Send>,
    reader: Option<thread::JoinHandle<()>>,
    #[allow(dead_code)]
    master: Option<Arc<Mutex<Box<dyn MasterPty + Send>>>>,
    writer: Option<Arc<Mutex<Box<dyn Write + Send>>>>,
    input_buffer: String,
    stream: Arc<TerminalStream>,
    target_label: String,
    running: bool,
    title: String,
    created_at: u64,
    last_output_at: Option<u64>,
    command_count: u32,
    size: StackTerminalSize,
    #[cfg(test)]
    test_size: Option<StackTerminalSize>,
}

impl Drop for StackTerminalSession {
    fn drop(&mut self) {
        // Ends the flusher thread; a stream nobody references has nothing left to deliver.
        self.stream.shutdown();
    }
}

pub(crate) async fn start_stack_terminal_session(
    app_handle: &AppHandle,
    state: &State<'_, Mutex<StackTerminalState>>,
    caller_label: &str,
    request: StackTerminalStartRequest,
) -> Result<StackTerminalSessionSnapshot, String> {
    let admission = crate::graceful_exit::admit_mutation(app_handle)?;
    let (cwd, shell_settings) = {
        let folder_path = request.folder_path.clone();
        let settings_app = app_handle.clone();
        crate::ipc::blocking::run_blocking("start_stack_terminal_prepare", move || {
            Ok((
                PathBuf::from(super::paths::normalize_existing_dir(&folder_path)?),
                settings::load_shell_settings_for_app(&settings_app)?,
            ))
        })
        .await?
    };
    let profile = request
        .profile
        .unwrap_or(shell_settings.stack_browser.terminal_profile);
    let target_label =
        terminal_session_target_label(caller_label, request.target_label.as_deref())?;
    let app_handle_for_spawn = app_handle.clone();
    let snapshot = tauri::async_runtime::spawn_blocking(move || {
        // The worker owns admission through registry publication, even if its
        // awaiting renderer disappears while ConPTY is being constructed.
        let _admission = admission;
        let session = spawn_terminal_session(
            Some(app_handle_for_spawn.clone()),
            profile,
            cwd,
            target_label,
        )?;
        let snapshot = session.snapshot();
        let state = app_handle_for_spawn.state::<Mutex<StackTerminalState>>();
        // A poisoned lock must not drop a newly created live child.
        let mut runtime = state.lock().unwrap_or_else(|poison| poison.into_inner());
        runtime.terminal_sessions.insert(session);
        Ok::<_, String>(snapshot)
    })
    .await
    .map_err(|error| format!("Failed to join terminal spawn task: {error}"))??;
    let _ = state;
    Ok(snapshot)
}

/// FIFO lane per terminal session for PTY writes and resizes (see ipc::lane).
pub(crate) static TERMINAL_IO_LANE: std::sync::LazyLock<crate::ipc::lane::KeyedLane> =
    std::sync::LazyLock::new(crate::ipc::lane::KeyedLane::new);

pub(crate) async fn write_stack_terminal_session(
    app_handle: &AppHandle,
    state: &State<'_, Mutex<StackTerminalState>>,
    caller_label: &str,
    request: StackTerminalWriteRequest,
) -> Result<StackTerminalSessionSnapshot, String> {
    let admission = crate::graceful_exit::admit_mutation(app_handle)?;
    let (target_label, writer) = {
        let mut runtime = state.lock_or_recover();
        let session = runtime.terminal_sessions.session_mut(&request.session_id)?;
        authorize_stack_terminal_session_target(
            caller_label,
            &session.target_label,
            crate::contracts::commands::WRITE_STACK_TERMINAL,
        )?;
        (
            session.target_label.clone(),
            session
                .writer
                .clone()
                .ok_or_else(|| "Terminal session writer is closed".to_string())?,
        )
    };
    if request.input.len() > MAX_STACK_TERMINAL_WRITE_BYTES {
        return Err(format!(
            "Terminal input is limited to {MAX_STACK_TERMINAL_WRITE_BYTES} bytes per write"
        ));
    }
    let input = request.input;
    let input_for_write = input.clone();
    // Per-session FIFO lane: the writer mutex alone is not fair, so rapid keystroke
    // writes could otherwise reorder on the blocking pool.
    TERMINAL_IO_LANE
        .run(&request.session_id, "write_stack_terminal", move || {
            let _admission = admission;
            let mut writer = writer
                .lock()
                .map_err(|_| "Failed to lock terminal writer".to_string())?;
            writer
                .write_all(input_for_write.as_bytes())
                .and_then(|_| writer.flush())
                .map_err(|error| format!("Failed to write terminal input: {error}"))
        })
        .await?;
    let snapshot = {
        let mut runtime = state.lock_or_recover();
        let session = runtime.terminal_sessions.session_mut(&request.session_id)?;
        if let Some(cwd) = session.observe_terminal_input_for_cwd(&input) {
            session.cwd = cwd;
            // Only a real change reaches the renderer, ordered with the output frames.
            session
                .stream
                .set_cwd(&stack_terminal_cwd_string(&session.cwd));
        }
        session.snapshot()
    };
    let _ = &target_label;
    Ok(snapshot)
}

pub(crate) async fn write_stack_terminal(
    app_handle: &AppHandle,
    state: &State<'_, Mutex<StackTerminalState>>,
    caller_label: &str,
    request: StackTerminalWriteRequest,
) -> Result<(), String> {
    write_stack_terminal_session(app_handle, state, caller_label, request)
        .await
        .map(|_| ())
}

pub(crate) fn resize_stack_terminal_session(
    state: &State<'_, Mutex<StackTerminalState>>,
    caller_label: &str,
    request: StackTerminalResizeRequest,
) -> Result<(), String> {
    validate_stack_terminal_session_id(&request.session_id)?;
    validate_stack_terminal_size(request.cols, request.rows)?;
    let master = {
        let mut runtime = state.lock_or_recover();
        let session = runtime.terminal_sessions.session_mut(&request.session_id)?;
        authorize_stack_terminal_session_target(
            caller_label,
            &session.target_label,
            crate::contracts::commands::RESIZE_STACK_TERMINAL,
        )?;
        session
            .master
            .clone()
            .ok_or_else(|| "Terminal PTY is unavailable".to_string())?
    };
    master
        .lock()
        .map_err(|_| "Failed to lock terminal PTY".to_string())?
        .resize(PtySize {
            rows: request.rows,
            cols: request.cols,
            pixel_width: request.pixel_width.unwrap_or(0),
            pixel_height: request.pixel_height.unwrap_or(0),
        })
        .map_err(|error| format!("Failed to resize Stack Browser terminal: {error}"))?;
    let mut runtime = state.lock_or_recover();
    let session = runtime.terminal_sessions.session_mut(&request.session_id)?;
    session.size = StackTerminalSize {
        cols: request.cols,
        rows: request.rows,
        pixel_width: request.pixel_width,
        pixel_height: request.pixel_height,
    };
    Ok(())
}

/// Looks the session up and authorizes `caller_label` against its target, exactly like write/resize.
fn authorized_session_stream(
    state: &State<'_, Mutex<StackTerminalState>>,
    caller_label: &str,
    session_id: &str,
    command: &str,
) -> Result<Arc<TerminalStream>, String> {
    let runtime = state.lock_or_recover();
    runtime
        .terminal_sessions
        .authorized_stream(caller_label, session_id, command)
}

/// Binds the renderer's Channel to the session's output stream. The renderer passes the stream position
/// it already holds (0 for a fresh surface); the replay from that position and the switch to live
/// delivery are atomic. Re-attaching replaces the previous channel.
pub(crate) fn attach_stack_terminal_session(
    state: &State<'_, Mutex<StackTerminalState>>,
    caller_label: &str,
    session_id: &str,
    from_offset: u64,
    owner: u64,
    channel: Channel<TerminalFrame>,
) -> Result<(), String> {
    let stream = authorized_session_stream(
        state,
        caller_label,
        session_id,
        crate::contracts::commands::ATTACH_STACK_TERMINAL_SESSION,
    )?;
    stream.attach_owned(from_offset, Arc::new(ChannelSink(channel)), owner)
}

/// The renderer received every byte before `offset`; opens the send window.
pub(crate) fn ack_stack_terminal_output(
    state: &State<'_, Mutex<StackTerminalState>>,
    caller_label: &str,
    session_id: &str,
    offset: u64,
    owner: u64,
) -> Result<(), String> {
    authorized_session_stream(
        state,
        caller_label,
        session_id,
        crate::contracts::commands::ACK_STACK_TERMINAL_OUTPUT,
    )?
    .ack_owned(owner, offset);
    Ok(())
}

/// Stops delivery to the attached channel; output keeps accumulating in the replay ring.
pub(crate) fn detach_stack_terminal_session(
    state: &State<'_, Mutex<StackTerminalState>>,
    caller_label: &str,
    session_id: &str,
    owner: u64,
) -> Result<(), String> {
    authorized_session_stream(
        state,
        caller_label,
        session_id,
        crate::contracts::commands::DETACH_STACK_TERMINAL_SESSION,
    )?
    .detach_owned(owner);
    Ok(())
}

pub(crate) fn stop_stack_terminal_session(
    app_handle: &AppHandle,
    state: &State<'_, Mutex<StackTerminalState>>,
    caller_label: &str,
    request: StackTerminalStopRequest,
) -> Result<StackTerminalSessionSnapshot, String> {
    let exited_snapshot = {
        let mut runtime = state.lock_or_recover();
        runtime.terminal_sessions.remove_exited(
            caller_label,
            &request.session_id,
            crate::contracts::commands::STOP_STACK_TERMINAL,
        )?
    };
    let target_label = {
        let mut runtime = state.lock_or_recover();
        if let Some(snapshot) = &exited_snapshot {
            if !runtime
                .terminal_sessions
                .draining
                .contains_key(&request.session_id)
                && !runtime
                    .terminal_sessions
                    .sessions
                    .contains_key(&request.session_id)
            {
                // A naturally exited session: nothing is left to drain, the renderer just closed it.
                return Ok(snapshot.clone());
            }
        }
        if let Some(slot) = runtime.terminal_sessions.draining.get(&request.session_id) {
            let target = slot
                .lock()
                .map_err(|_| "Terminal drain unavailable")?
                .target
                .clone();
            authorize_stack_terminal_session_target(
                caller_label,
                &target,
                crate::contracts::commands::STOP_STACK_TERMINAL,
            )?;
            target
        } else {
            let session = runtime.terminal_sessions.session_mut(&request.session_id)?;
            authorize_stack_terminal_session_target(
                caller_label,
                &session.target_label,
                crate::contracts::commands::STOP_STACK_TERMINAL,
            )?;
            session.target_label.clone()
        }
    };
    let Some(slot) = stage_terminal_drain(app_handle, state, &request.session_id, false)? else {
        let snapshot = StackTerminalSessionSnapshot {
            session_id: request.session_id,
            profile: TerminalProfile::WindowsTerminal,
            cwd: String::new(),
            running: false,
            title: "Terminal".to_string(),
            created_at: stack_terminal_epoch_ms(),
            last_output_at: None,
            command_count: 0,
            cols: 0,
            rows: 0,
            pixel_width: None,
            pixel_height: None,
        };
        emit_terminal_closed(app_handle, shell_windows::STACK_POPUP_LABEL, &snapshot);
        return Ok(snapshot);
    };
    let snapshot = wait_terminal_drain(app_handle, &slot)?;
    let mut runtime = state.lock().map_err(|_| "Terminal ownership unavailable")?;
    runtime
        .terminal_sessions
        .draining
        .remove(&request.session_id);
    // The exit watcher may have recorded a natural exit between the check above and staging.
    runtime.terminal_sessions.exited.remove(&request.session_id);
    let _ = target_label;
    Ok(snapshot)
}

fn request_terminal_stop(
    state: &State<'_, Mutex<StackTerminalState>>,
    session_id: &str,
) -> Result<Option<StackTerminalSession>, String> {
    let mut runtime = state.lock_or_recover();
    runtime.terminal_sessions.request_stop(session_id)
}

pub(crate) fn stop_stack_terminal(
    app_handle: &AppHandle,
    state: &State<'_, Mutex<StackTerminalState>>,
    caller_label: &str,
    request: StackTerminalStopRequest,
) -> Result<(), String> {
    stop_stack_terminal_session(app_handle, state, caller_label, request).map(|_| ())
}

pub(crate) fn list_stack_terminals(
    state: &State<'_, Mutex<StackTerminalState>>,
    caller_label: &str,
    target_label: Option<String>,
) -> Result<Vec<StackTerminalSessionSnapshot>, String> {
    let target_label = terminal_session_target_label(caller_label, target_label.as_deref())?;
    let runtime = state.lock_or_recover();
    Ok(runtime
        .terminal_sessions
        .list_by_target(Some(target_label.as_str())))
}

pub(crate) fn rename_stack_terminal(
    state: &State<'_, Mutex<StackTerminalState>>,
    caller_label: &str,
    request: StackTerminalRenameRequest,
) -> Result<StackTerminalSessionSnapshot, String> {
    validate_stack_terminal_session_id(&request.session_id)?;
    let title = sanitize_stack_terminal_title(&request.title)?;
    let mut runtime = state.lock_or_recover();
    let session = runtime.terminal_sessions.session_mut(&request.session_id)?;
    authorize_stack_terminal_session_target(
        caller_label,
        &session.target_label,
        crate::contracts::commands::RENAME_STACK_TERMINAL,
    )?;
    session.title = title;
    Ok(session.snapshot())
}

pub(crate) fn stop_terminal_sessions_for_target(
    app_handle: &AppHandle,
    state: &State<'_, Mutex<StackTerminalState>>,
    target_label: &str,
) -> Result<(), String> {
    let ids = {
        let mut runtime = state.lock().map_err(|_| "Terminal ownership unavailable")?;
        // Owner reset and shutdown also forget naturally exited sessions of this target.
        runtime
            .terminal_sessions
            .exited
            .retain(|_, entry| entry.target != target_label);
        let registry = &runtime.terminal_sessions;
        let mut ids = registry
            .sessions
            .values()
            .filter(|session| session.target_label == target_label)
            .map(|session| session.id.clone())
            .collect::<Vec<_>>();
        for (id, slot) in &registry.draining {
            if slot
                .lock()
                .map_err(|_| "Terminal drain ownership unavailable")?
                .target
                == target_label
            {
                ids.push(id.clone());
            }
        }
        ids
    };
    let mut failed = false;
    // Stage every session first, so one slow PTY never prevents the independent
    // owned sessions from receiving their stop request.
    let mut slots = Vec::new();
    for id in ids {
        match stage_terminal_drain(app_handle, state, &id, true) {
            Ok(Some(slot)) => slots.push((id, slot)),
            Ok(None) => {}
            Err(_) => failed = true,
        }
    }
    for (id, slot) in slots {
        match wait_terminal_drain(app_handle, &slot) {
            Ok(_) => {
                let mut runtime = state.lock().map_err(|_| "Terminal ownership unavailable")?;
                runtime.terminal_sessions.draining.remove(&id);
                runtime.terminal_sessions.exited.remove(&id);
                drop(runtime);
            }
            Err(_) => failed = true,
        }
    }
    if failed {
        Err("Owned terminal cleanup is incomplete; retry retained sessions".into())
    } else {
        Ok(())
    }
}

fn stage_terminal_drain(
    app: &AppHandle,
    state: &State<'_, Mutex<StackTerminalState>>,
    id: &str,
    cleanup: bool,
) -> Result<Option<Arc<Mutex<TerminalDrain>>>, String> {
    let mut runtime = state.lock().map_err(|_| "Terminal ownership unavailable")?;
    let registry = &mut runtime.terminal_sessions;
    if let Some(slot) = registry.draining.get(id) {
        return Ok(Some(slot.clone()));
    }
    let Some(session) = registry.request_stop(id)? else {
        return Ok(None);
    };
    let slot = Arc::new(Mutex::new(TerminalDrain {
        snapshot: session.snapshot(),
        target: session.target_label.clone(),
        worker: None,
        retained: Some(session),
        failed: false,
    }));
    registry.draining.insert(id.into(), slot.clone());
    launch_terminal_drain(app, &slot, cleanup)?;
    Ok(Some(slot))
}

pub(crate) fn reap_finished_terminal_drains(
    app: &AppHandle,
    state: &State<'_, Mutex<StackTerminalState>>,
) -> Result<(), String> {
    let slots = state
        .lock()
        .map_err(|_| "Terminal ownership unavailable")?
        .terminal_sessions
        .draining
        .iter()
        .map(|(id, slot)| (id.clone(), slot.clone()))
        .collect::<Vec<_>>();
    for (id, slot) in slots {
        let completed = {
            let mut slot = slot.lock().map_err(|_| "Terminal drain unavailable")?;
            if slot
                .worker
                .as_ref()
                .is_some_and(|worker| worker.is_finished())
            {
                match slot
                    .worker
                    .take()
                    .ok_or("Terminal worker unavailable")?
                    .join()
                {
                    Ok(Ok(session)) => {
                        slot.snapshot = session.snapshot();
                        true
                    }
                    Ok(Err((session, _))) => {
                        slot.retained = Some(session);
                        false
                    }
                    Err(_) => {
                        slot.failed = true;
                        false
                    }
                }
            } else {
                false
            }
        };
        if completed {
            state
                .lock()
                .map_err(|_| "Terminal ownership unavailable")?
                .terminal_sessions
                .draining
                .remove(&id);
        }
    }
    let _ = app;
    Ok(())
}

fn launch_terminal_drain(
    app: &AppHandle,
    slot: &Arc<Mutex<TerminalDrain>>,
    cleanup: bool,
) -> Result<(), String> {
    let mut slot = slot.lock().map_err(|_| "Terminal drain unavailable")?;
    if slot.worker.is_some() {
        return Ok(());
    }
    let admission = match crate::graceful_exit::admit_mutation(app) {
        Ok(admission) => Some(admission),
        Err(error) => {
            if !cleanup || !crate::graceful_exit::is_exit_accepted(app) {
                return Err(error);
            }
            None
        }
    };
    let Some(session) = slot.retained.take() else {
        return Ok(());
    };
    let app = app.clone();
    // The session is handed to the worker through a one-shot cell so that, if the OS cannot create the thread,
    // ownership comes back to `slot.retained` for a retry instead of being dropped with the closure.
    let handoff = Arc::new(Mutex::new(Some(session)));
    let worker_handoff = Arc::clone(&handoff);
    let spawned = crate::sync_ext::try_spawn_named("jasonshell-terminal-drain", move || {
        // Admission follows the ACTUAL worker across caller timeout/cancellation.
        // Only the committed native cleanup path may operate under the fence.
        let _admission = admission;
        let mut session = worker_handoff
            .lock_or_recover()
            .take()
            .expect("terminal drain handoff is taken exactly once");
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            drain_terminal_session(&mut session)
        }))
        .unwrap_or_else(|_| Err("Terminal drain worker panicked; ownership retained".into()));
        match result {
            Ok(()) => {
                session.running = false;
                // CLOSED follows the last output frame; the flusher exits once it is delivered.
                session.stream.finish(None, "stopped");
                session.stream.shutdown();
                // The closed event must not overtake the last output frame or the CLOSED frame.
                session.stream.wait_delivered(Duration::from_millis(500));
                emit_terminal_closed(&app, &session.target_label, &session.snapshot());
                Ok(session)
            }
            Err(error) => Err((session, error)),
        }
    });
    match spawned {
        Ok(worker) => {
            slot.worker = Some(worker);
            Ok(())
        }
        Err(error) => {
            slot.retained = handoff.lock_or_recover().take();
            Err(format!("Terminal drain worker could not start: {error}"))
        }
    }
}

fn wait_terminal_drain(
    app: &AppHandle,
    slot: &Arc<Mutex<TerminalDrain>>,
) -> Result<StackTerminalSessionSnapshot, String> {
    launch_terminal_drain(app, slot, true)?;
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        {
            let mut slot = slot.lock().map_err(|_| "Terminal drain unavailable")?;
            if slot.failed {
                return Err("Terminal worker failed; ownership retained".into());
            }
            if slot.worker.is_none() && slot.retained.is_none() && !slot.snapshot.running {
                return Ok(slot.snapshot.clone());
            }
            if slot
                .worker
                .as_ref()
                .is_some_and(|worker| worker.is_finished())
            {
                let worker = slot.worker.take().ok_or("Terminal worker unavailable")?;
                match worker.join() {
                    Ok(Ok(session)) => {
                        slot.snapshot = session.snapshot();
                        return Ok(slot.snapshot.clone());
                    }
                    Ok(Err((session, error))) => {
                        slot.retained = Some(session);
                        return Err(error);
                    }
                    Err(_) => {
                        slot.failed = true;
                        return Err("Terminal worker failed; ownership retained".into());
                    }
                }
            }
        }
        if Instant::now() >= deadline {
            return Err("Terminal worker still draining; retry retained worker".into());
        }
        thread::sleep(Duration::from_millis(10));
    }
}

fn drain_terminal_session(session: &mut StackTerminalSession) -> Result<(), String> {
    // From here the exit is ours (explicit stop or already-finished natural exit): the exit watcher
    // must not append its own "exited" text.
    session.stream.mark_stopping();
    let kill = session.child.kill();
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        match session.child.try_wait() {
            Ok(Some(_)) => break,
            Err(_) => return Err("Terminal exit could not be observed; ownership retained".into()),
            Ok(None) if Instant::now() >= deadline => {
                return Err(if kill.is_err() {
                    "Terminal termination failed; ownership retained"
                } else {
                    "Terminal is still running; ownership retained"
                }
                .into())
            }
            Ok(None) => thread::sleep(Duration::from_millis(10)),
        }
    }
    // An already-exited kill error is success ONLY after a successful wait.
    session
        .child
        .wait()
        .map_err(|_| "Terminal wait failed; ownership retained")?;
    session.writer.take();
    // ClosePseudoConsole and its last reader may block. This is the single
    // retained drain worker, never the Tauri/UI thread or runtime mutex.
    session.master.take();
    let deadline = Instant::now() + Duration::from_secs(2);
    while session
        .reader
        .as_ref()
        .is_some_and(|reader| !reader.is_finished())
    {
        if Instant::now() >= deadline {
            return Err("Terminal output reader still draining; ownership retained".into());
        }
        thread::sleep(Duration::from_millis(10));
    }
    if let Some(reader) = session.reader.take() {
        reader.join().map_err(|_| "Terminal output reader failed")?;
    }
    Ok(())
}

/// Native-only, no renderer-selected label/process. Covers both owned targets.
pub(crate) fn stop_all_owned_terminal_sessions(
    app: &AppHandle,
) -> Result<crate::graceful_exit::DrainReceipt, String> {
    let state = app.state::<Mutex<StackTerminalState>>();
    let panel = stop_terminal_sessions_for_target(app, &state, shell_windows::TERMINAL_PANEL_LABEL);
    let stack = stop_terminal_sessions_for_target(app, &state, shell_windows::STACK_POPUP_LABEL);
    panel.and(stack)?;
    Ok(crate::graceful_exit::DrainReceipt { finished: true })
}

pub(crate) fn get_stack_terminal_cwd(
    state: &State<'_, Mutex<StackTerminalState>>,
    caller_label: &str,
    session_id: String,
) -> Result<StackTerminalSessionSnapshot, String> {
    let mut runtime = state.lock_or_recover();
    let session = runtime.terminal_sessions.session_mut(&session_id)?;
    authorize_stack_terminal_session_target(
        caller_label,
        &session.target_label,
        crate::contracts::commands::GET_STACK_TERMINAL_CWD,
    )?;
    Ok(session.snapshot())
}

fn terminal_session_target_label(
    caller_label: &str,
    target_label: Option<&str>,
) -> Result<String, String> {
    let requested = target_label.unwrap_or(caller_label);
    if requested != caller_label {
        return Err(format!(
            "Terminal session target must match caller {caller_label}"
        ));
    }
    terminal_event_target_label(Some(requested))
}

fn authorize_stack_terminal_session_target(
    caller_label: &str,
    session_target_label: &str,
    command: &str,
) -> Result<(), String> {
    if session_target_label != caller_label {
        return Err(format!(
            "Unauthorized terminal session target for command {command}"
        ));
    }
    Ok(())
}

fn spawn_terminal_session(
    app_handle: Option<AppHandle>,
    profile: TerminalProfile,
    cwd: PathBuf,
    target_label: String,
) -> Result<StackTerminalSession, String> {
    let plan = terminal_process_plan(profile)?;
    let pty_system = native_pty_system();
    let pty_pair = pty_system
        .openpty(PtySize {
            rows: 30,
            cols: 120,
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|error| format!("Failed to create Stack Browser terminal PTY: {error}"))?;
    let mut command = CommandBuilder::new(plan.executable.to_string_lossy().to_string());
    command.args(&plan.args);
    apply_terminal_capability_environment(&mut command);
    let shell_integration = shell_integration_enabled();
    command.env(
        "JASONSHELL_TERMINAL_SHELL_INTEGRATION",
        if shell_integration { "1" } else { "0" },
    );
    if matches!(
        profile,
        TerminalProfile::WindowsTerminal | TerminalProfile::PowerShell
    ) {
        if let Some(path) = powershell_augmented_path() {
            command.env("PATH", path);
        }
        command.env("JASONSHELL_POWERSHELL_STARTUP", powershell_startup_script());
    }
    if shell_integration && matches!(profile, TerminalProfile::GitBash) {
        apply_git_bash_shell_integration(&mut command);
    }
    command.cwd(&cwd);
    // Obtain fallible PTY plumbing before creating a child: attachment failure
    // must not orphan a live process.
    let writer = pty_pair
        .master
        .take_writer()
        .map_err(|_| "Failed to attach terminal input")?;
    let reader = pty_pair
        .master
        .try_clone_reader()
        .map_err(|_| "Failed to attach terminal output")?;
    // The flusher exists before the child: a failure to start it must not orphan a live process.
    let stream = TerminalStream::new(REPLAY_RING_BYTES);
    stream.set_cwd(&stack_terminal_cwd_string(&cwd));
    stream
        .spawn_flusher()
        .map_err(|error| format!("Failed to start terminal output delivery: {error}"))?;
    let child = pty_pair.slave.spawn_command(command).map_err(|error| {
        stream.shutdown();
        format!(
            "Failed to start Stack Browser terminal profile {:?}: {error}",
            profile
        )
    })?;
    let session_id = new_stack_terminal_session_id();
    let reader = spawn_terminal_reader(reader, Arc::clone(&stream));
    #[cfg(windows)]
    if let Some(app_handle) = app_handle {
        if let Some(watch) = ExitWatch::duplicate_from(child.as_ref()) {
            spawn_exit_watcher(app_handle, session_id.clone(), Arc::clone(&stream), watch);
        }
    }
    #[cfg(not(windows))]
    let _ = app_handle;
    Ok(StackTerminalSession {
        id: session_id,
        profile,
        cwd,
        child,
        reader: Some(reader),
        master: Some(Arc::new(Mutex::new(pty_pair.master))),
        writer: Some(Arc::new(Mutex::new(writer))),
        input_buffer: String::new(),
        stream,
        target_label,
        running: true,
        title: default_terminal_title(profile),
        created_at: stack_terminal_epoch_ms(),
        last_output_at: None,
        command_count: 0,
        size: StackTerminalSize {
            cols: 120,
            rows: 30,
            pixel_width: None,
            pixel_height: None,
        },
        #[cfg(test)]
        test_size: None,
    })
}

/// PTY reads are large (the old 4 KiB reads multiplied the message count); the stream coalesces them.
const TERMINAL_READ_BUFFER_BYTES: usize = 64 * 1024;
/// After the shell exits, wait for the output pipe to go quiet this long (ConPTY may not report EOF).
const TERMINAL_EXIT_QUIET: Duration = Duration::from_millis(250);
const TERMINAL_EXIT_QUIET_MAX: Duration = Duration::from_secs(2);

/// Pumps PTY bytes into the stream. No decoding, no allocation per read, never blocks on the renderer.
fn spawn_terminal_reader<R>(mut reader: R, stream: Arc<TerminalStream>) -> thread::JoinHandle<()>
where
    R: Read + Send + 'static,
{
    crate::sync_ext::spawn_named("jasonshell-terminal-reader", move || {
        let mut buffer = vec![0_u8; TERMINAL_READ_BUFFER_BYTES];
        loop {
            match reader.read(&mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(count) => stream.push(&buffer[..count]),
            }
        }
        stream.reader_done();
    })
}

/// An owned duplicate of the child process handle, so a watcher thread can block on process exit
/// without touching the session registry and without outliving the handle's validity.
#[cfg(windows)]
struct ExitWatch(windows::Win32::Foundation::HANDLE);

// SAFETY: a process handle is a plain kernel object reference usable from any thread.
#[cfg(windows)]
unsafe impl Send for ExitWatch {}

#[cfg(windows)]
impl ExitWatch {
    fn duplicate_from(child: &dyn PtyChild) -> Option<Self> {
        use windows::Win32::Foundation::{DuplicateHandle, DUPLICATE_SAME_ACCESS, HANDLE};
        use windows::Win32::System::Threading::GetCurrentProcess;
        let raw = child.as_raw_handle()?;
        let mut duplicate = HANDLE::default();
        // SAFETY: `raw` is the live child handle owned by `child`; the duplicate is independently owned.
        unsafe {
            let current = GetCurrentProcess();
            DuplicateHandle(
                current,
                HANDLE(raw),
                current,
                &mut duplicate,
                0,
                false,
                DUPLICATE_SAME_ACCESS,
            )
            .ok()?;
        }
        Some(Self(duplicate))
    }

    /// `Some(exit code)` once the process ended; `None` on timeout or wait failure.
    fn wait(&self, timeout_ms: u32) -> Option<Option<u32>> {
        use windows::Win32::Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT};
        use windows::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject};
        // SAFETY: the handle is owned by `self` and valid until drop.
        let status = unsafe { WaitForSingleObject(self.0, timeout_ms) };
        if status == WAIT_TIMEOUT {
            return None;
        }
        if status != WAIT_OBJECT_0 {
            return Some(None);
        }
        let mut code = 0_u32;
        // SAFETY: as above.
        let read = unsafe { GetExitCodeProcess(self.0, &mut code) };
        Some(read.ok().map(|()| code))
    }
}

#[cfg(windows)]
impl Drop for ExitWatch {
    fn drop(&mut self) {
        // SAFETY: the duplicate is owned here and closed exactly once.
        unsafe {
            let _ = windows::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

/// Blocks (no polling of the registry, no UI-thread work) until the shell exits, then finishes the
/// stream: trailing "exited" text, one CLOSED frame after the last output, the registry flag, and the
/// drain that reaps the PTY. An explicit stop is handled by the drain worker instead.
#[cfg(windows)]
fn spawn_exit_watcher(
    app_handle: AppHandle,
    session_id: String,
    stream: Arc<TerminalStream>,
    watch: ExitWatch,
) {
    let _ = thread::Builder::new()
        .name("jasonshell-terminal-exit-watch".into())
        .spawn(move || {
            let code = loop {
                if stream.is_shutdown() {
                    return;
                }
                if let Some(code) = watch.wait(1000) {
                    break code;
                }
            };
            if stream.is_stopping() {
                return;
            }
            let deadline = Instant::now() + TERMINAL_EXIT_QUIET_MAX;
            while !stream.is_quiet(TERMINAL_EXIT_QUIET) && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(20));
            }
            if stream.is_stopping() {
                return;
            }
            let status = code.map_or_else(|| "unknown".to_string(), |code| code.to_string());
            stream.finish(
                Some(&format!("\r\nTerminal exited with status {status}\r\n")),
                "exited",
            );
            let state = app_handle.state::<Mutex<StackTerminalState>>();
            // The session stays listed (running: false) and attachable; only the PTY and process are reaped.
            state
                .lock_or_recover()
                .terminal_sessions
                .mark_exited(&session_id);
            // Natural root exit does not establish PTY/reader completion: retain a drain slot and reap
            // it from this thread (nothing else polls) once the worker finished.
            if let Ok(Some(slot)) = stage_terminal_drain(&app_handle, &state, &session_id, false) {
                if wait_terminal_drain(&app_handle, &slot).is_ok() {
                    state
                        .lock_or_recover()
                        .terminal_sessions
                        .draining
                        .remove(&session_id);
                }
            }
        });
}

fn apply_terminal_capability_environment(command: &mut CommandBuilder) {
    command.env("TERM", "xterm-256color");
    command.env("COLORTERM", "truecolor");
    command.env("TERM_PROGRAM", "JasonShell");
}

fn shell_integration_enabled() -> bool {
    std::env::var("JASONSHELL_TERMINAL_SHELL_INTEGRATION")
        .map(|value| value != "0" && !value.eq_ignore_ascii_case("false"))
        .unwrap_or(true)
}

fn apply_git_bash_shell_integration(command: &mut CommandBuilder) {
    command.env(
        "PROMPT_COMMAND",
        r#"__js_ec=$?; printf '\033]133;D;%s\a\033]133;CurrentDir;%s\a\033]133;A\a' "$__js_ec" "$PWD"; printf '\033]133;B\a'"#,
    );
}

impl StackTerminalSession {
    fn snapshot(&self) -> StackTerminalSessionSnapshot {
        StackTerminalSessionSnapshot {
            session_id: self.id.clone(),
            profile: self.profile,
            cwd: stack_terminal_cwd_string(&self.cwd),
            running: self.running,
            title: self.title.clone(),
            created_at: self.created_at,
            last_output_at: self.stream.last_output_epoch_ms().or(self.last_output_at),
            command_count: self.command_count,
            cols: self.size.cols,
            rows: self.size.rows,
            pixel_width: self.size.pixel_width,
            pixel_height: self.size.pixel_height,
        }
    }

    fn observe_terminal_input_for_cwd(&mut self, input: &str) -> Option<PathBuf> {
        let mut cwd = None;
        for ch in input.chars() {
            match ch {
                '\r' | '\n' => {
                    let line = std::mem::take(&mut self.input_buffer);
                    if let Some(next) = cwd_after_terminal_line(&self.cwd, &line) {
                        cwd = Some(next);
                    }
                }
                '\u{3}' => {
                    self.input_buffer.clear();
                }
                '\u{8}' | '\u{7f}' => {
                    self.input_buffer.pop();
                }
                '\u{1b}' => {}
                ch if !ch.is_control() => self.input_buffer.push(ch),
                _ => {}
            }
        }
        cwd
    }
}

pub(crate) fn terminal_process_plan(
    profile: TerminalProfile,
) -> Result<TerminalProcessPlan, String> {
    match profile {
        TerminalProfile::WindowsTerminal | TerminalProfile::PowerShell => Ok(TerminalProcessPlan {
            executable: trusted_cmd_path()?,
            args: vec![
                "/K".to_string(),
                powershell_cmd_launch_line(trusted_powershell_path()?),
            ],
            candidates: trusted_cmd_candidates(),
        }),
        TerminalProfile::GitBash => {
            let candidates = git_bash_candidates();
            let executable = candidates
                .iter()
                .find(|candidate| candidate.is_file())
                .cloned()
                .ok_or_else(|| {
                    "Git Bash was not found in a trusted install location".to_string()
                })?;
            Ok(TerminalProcessPlan {
                executable,
                args: vec!["--login".to_string(), "-i".to_string()],
                candidates,
            })
        }
    }
}

fn powershell_cmd_launch_line(powershell: PathBuf) -> String {
    let trusted_path =
        short_windows_path(&powershell).unwrap_or_else(|| powershell.to_string_lossy().to_string());
    let encoded_bootstrap =
        powershell_encoded_command("Invoke-Expression $env:JASONSHELL_POWERSHELL_STARTUP");
    format!(
        "{} {}",
        trusted_path,
        [
            "-NoLogo".to_string(),
            "-NoProfile".to_string(),
            "-ExecutionPolicy".to_string(),
            "Bypass".to_string(),
            "-NoExit".to_string(),
            "-EncodedCommand".to_string(),
            encoded_bootstrap,
        ]
        .join(" ")
    )
}

#[cfg(windows)]
fn short_windows_path(path: &Path) -> Option<String> {
    use std::os::windows::ffi::OsStrExt;

    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let required = unsafe { GetShortPathNameW(PCWSTR(wide.as_ptr()), None) };
    if required == 0 {
        return None;
    }
    let mut buffer = vec![0u16; required as usize + 1];
    let written = unsafe { GetShortPathNameW(PCWSTR(wide.as_ptr()), Some(&mut buffer)) };
    if written == 0 {
        return None;
    }
    Some(String::from_utf16_lossy(&buffer[..written as usize]))
}

#[cfg(not(windows))]
fn short_windows_path(path: &Path) -> Option<String> {
    Some(path.to_string_lossy().to_string())
}

fn powershell_augmented_path() -> Option<String> {
    let powershell = trusted_powershell_path().ok()?;
    let parent = powershell.parent()?;
    let existing = std::env::var_os("PATH").unwrap_or_default();
    let mut next = parent.as_os_str().to_os_string();
    next.push(";");
    next.push(existing);
    Some(next.to_string_lossy().to_string())
}

fn powershell_startup_script() -> String {
    [
        "$ErrorActionPreference = 'Continue'",
        "if (Get-Module -ListAvailable -Name PSReadLine) { Import-Module PSReadLine; Set-PSReadLineOption -Colors @{ InlinePrediction = \"`e[38;5;240m\"; ListPrediction = \"`e[38;5;244m\"; ListPredictionSelected = \"`e[48;5;238m\" }; try { Set-PSReadLineOption -PredictionSource None -ErrorAction Stop } catch {}; Set-PSReadLineKeyHandler -Key Tab -ScriptBlock { $beforeLine = $null; $beforeCursor = $null; [Microsoft.PowerShell.PSConsoleReadLine]::GetBufferState([ref]$beforeLine, [ref]$beforeCursor); $linePrefix = $beforeLine.Substring(0, $beforeCursor); $currentToken = ($linePrefix -split '\\s+')[-1].Trim([char]34, [char]39); if ($currentToken -and (Test-Path -LiteralPath $currentToken -PathType Container)) { [Microsoft.PowerShell.PSConsoleReadLine]::TabCompleteNext(); return }; [Microsoft.PowerShell.PSConsoleReadLine]::AcceptSuggestion(); $afterLine = $null; $afterCursor = $null; [Microsoft.PowerShell.PSConsoleReadLine]::GetBufferState([ref]$afterLine, [ref]$afterCursor); if ($beforeLine -eq $afterLine -and $beforeCursor -eq $afterCursor) { [Microsoft.PowerShell.PSConsoleReadLine]::TabCompleteNext() } }; Set-PSReadLineKeyHandler -Key Shift+Tab -Function TabCompletePrevious; Set-PSReadLineKeyHandler -Key Ctrl+Spacebar -Function MenuComplete }",
        "Set-Alias -Name ls -Value Get-ChildItem -Force -ErrorAction SilentlyContinue",
        "Set-Alias -Name ll -Value Get-ChildItem -Force -ErrorAction SilentlyContinue",
        "Set-Alias -Name clear -Value Clear-Host -Force -ErrorAction SilentlyContinue",
        "Set-Alias -Name cat -Value Get-Content -Force -ErrorAction SilentlyContinue",
        "Set-Alias -Name grep -Value Select-String -Force -ErrorAction SilentlyContinue",
        "function which { Get-Command @args }",
        r#"function prompt { $last = if ($global:LASTEXITCODE -is [int]) { $global:LASTEXITCODE } elseif ($?) { 0 } else { 1 }; $cwd = $executionContext.SessionState.Path.CurrentLocation.Path; $si = $env:JASONSHELL_TERMINAL_SHELL_INTEGRATION -ne '0' -and $env:JASONSHELL_TERMINAL_SHELL_INTEGRATION -ne 'false'; $jh = Get-History -Count 1 -ErrorAction SilentlyContinue; $jid = if ($jh) { [int64]$jh.Id } else { 0 }; $gap = ($null -ne $global:JasonShellLastHistoryId) -and ($jid -ne $global:JasonShellLastHistoryId); $global:JasonShellLastHistoryId = $jid; if ($si) { Write-Host -NoNewline "`e]133;D;$last`a`e]133;CurrentDir;$cwd`a" }; if ($gap) { $x = 0; $y = 1; try { $cp = $Host.UI.RawUI.CursorPosition; if ($cp) { $x = [int]$cp.X; $y = [int]$cp.Y } } catch { }; if ($x -ne 0) { Write-Host -NoNewline "`r`n" }; if ($x -ne 0 -or $y -ne 0) { Write-Host -NoNewline "`r`n" } }; if ($si) { Write-Host -NoNewline "`e]133;A`a" }; $gitLine = $null; $g = @('-c','core.fsmonitor=false','-c','protocol.ext.allow=never','-c','core.untrackedCache=false','-c','diff.external=','-c','core.pager=cat'); if (Get-Command git -ErrorAction SilentlyContinue) { $inside = git @g rev-parse --is-inside-work-tree 2>$null; if ($LASTEXITCODE -eq 0 -and $inside -eq 'true') { $fl = @(); $ok = $true; $cfg = git @g config --show-scope --name-only --get-regexp '^filter\.' 2>$null; if ($LASTEXITCODE -gt 1) { $ok = $false } elseif ($cfg) { foreach ($l in @($cfg)) { $p = ([string]$l).Split("`t", 2); if ($p.Count -ne 2 -or $p[1] -notmatch '^filter\.(.+)\.[^.]+$') { $ok = $false; break }; if ($p[0] -ne 'local' -and $p[0] -ne 'worktree') { continue }; $n = $Matches[1]; if ($n -match '[\s=\p{C}"\\]') { $ok = $false; break }; foreach ($s in '.clean=','.smudge=','.process=','.required=false') { $fl += '-c'; $fl += "filter.$n$s" } } }; if ($ok) { $g = $fl + $g; $branch = git @g symbolic-ref --quiet --short HEAD 2>$null; if (-not $branch) { $branch = git @g rev-parse --short HEAD 2>$null }; $raw = git @g status --porcelain=v1 -z 2>$null; $modified = 0; $deleted = 0; $untracked = 0; if ($raw) { foreach ($entry in ($raw -split "`0")) { if (-not $entry) { continue }; if ($entry.StartsWith('??')) { $untracked += 1; continue }; $xy = $entry.Substring(0, [Math]::Min(2, $entry.Length)); if ($xy.Contains('D')) { $deleted += 1 } else { $modified += 1 } } }; $parts = @($branch); if ($modified -gt 0) { $parts += "+$modified" }; if ($deleted -gt 0) { $parts += "-$deleted" }; if ($untracked -gt 0) { $parts += "?$untracked" }; $gitLine = $parts -join ' ' } } }; Write-Host -NoNewline "$($executionContext.SessionState.Path.CurrentLocation)$('>' * ($nestedPromptLevel + 1))"; if ($gitLine) { Write-Host -NoNewline " ($gitLine)" -ForegroundColor Cyan }; " " }"#,
    ]
    .join("; ")
}

fn powershell_encoded_command(script: &str) -> String {
    let bytes = script
        .encode_utf16()
        .flat_map(|unit| unit.to_le_bytes())
        .collect::<Vec<u8>>();
    BASE64.encode(bytes)
}

fn trusted_cmd_path() -> Result<PathBuf, String> {
    trusted_cmd_candidates()
        .into_iter()
        .find(|candidate| candidate.is_file())
        .ok_or_else(|| "cmd.exe was not found in a trusted Windows location".to_string())
}

fn trusted_cmd_candidates() -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(system_root) = std::env::var_os("SystemRoot") {
        candidates.push(PathBuf::from(system_root).join("System32").join("cmd.exe"));
    }
    candidates.push(PathBuf::from(r"C:\Windows\System32\cmd.exe"));
    candidates
}

fn trusted_powershell_path() -> Result<PathBuf, String> {
    // PowerShell 7 is preferred; fallback is WindowsPowerShell from System32.
    trusted_powershell_candidates()
        .into_iter()
        .find(|candidate| candidate.is_file())
        .ok_or_else(|| "PowerShell was not found in a trusted Windows location".to_string())
}

fn trusted_powershell_candidates() -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(program_files) = std::env::var_os("ProgramFiles") {
        candidates.push(
            PathBuf::from(program_files)
                .join("PowerShell")
                .join("7")
                .join("pwsh.exe"),
        );
    }
    candidates.push(PathBuf::from(r"C:\Program Files\PowerShell\7\pwsh.exe"));
    if let Some(system_root) = std::env::var_os("SystemRoot") {
        candidates.push(
            PathBuf::from(system_root)
                .join("System32")
                .join("WindowsPowerShell")
                .join("v1.0")
                .join("powershell.exe"),
        );
    }
    candidates.push(PathBuf::from(
        r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe",
    ));
    candidates
}

fn git_bash_candidates() -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(program_files) = std::env::var_os("ProgramFiles") {
        candidates.push(
            PathBuf::from(program_files)
                .join("Git")
                .join("bin")
                .join("bash.exe"),
        );
    }
    if let Some(program_files_x86) = std::env::var_os("ProgramFiles(x86)") {
        candidates.push(
            PathBuf::from(program_files_x86)
                .join("Git")
                .join("bin")
                .join("bash.exe"),
        );
    }
    candidates.push(PathBuf::from(r"C:\Program Files\Git\bin\bash.exe"));
    candidates
}

pub(crate) fn new_stack_terminal_session_id() -> String {
    let counter = STACK_TERMINAL_ID_COUNTER.fetch_add(1, Ordering::Relaxed);
    let epoch_ms = stack_terminal_epoch_ms();
    format!("{STACK_TERMINAL_SESSION_PREFIX}{epoch_ms:x}-{counter:x}")
}

fn stack_terminal_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis().min(u128::from(u64::MAX)) as u64)
        .unwrap_or_default()
}

fn default_terminal_title(profile: TerminalProfile) -> String {
    match profile {
        TerminalProfile::WindowsTerminal => "Windows Terminal",
        TerminalProfile::GitBash => "Git Bash",
        TerminalProfile::PowerShell => "PowerShell",
    }
    .to_string()
}

fn sanitize_stack_terminal_title(title: &str) -> Result<String, String> {
    let value = title.trim();
    if value.is_empty() {
        return Err("Terminal title is required".to_string());
    }
    if value.chars().count() > 64 || value.chars().any(|ch| ch.is_control()) {
        return Err("Terminal title is invalid".to_string());
    }
    Ok(value.to_string())
}

pub(crate) fn validate_stack_terminal_session_id(value: &str) -> Result<(), String> {
    if value.len() > MAX_STACK_TERMINAL_SESSION_ID_LEN
        || !value.starts_with(STACK_TERMINAL_SESSION_PREFIX)
        || !value
            .chars()
            .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-')
    {
        return Err("Terminal session id is invalid".to_string());
    }
    Ok(())
}

fn validate_stack_terminal_size(cols: u16, rows: u16) -> Result<(), String> {
    if cols == 0 || rows == 0 || cols > 600 || rows > 300 {
        return Err("Terminal size is outside supported bounds".to_string());
    }
    Ok(())
}

#[cfg(test)]
fn validate_stack_terminal_resize_request(
    session_id: &str,
    cols: u16,
    rows: u16,
    _pixel_width: Option<u16>,
    _pixel_height: Option<u16>,
) -> Result<(), String> {
    validate_stack_terminal_session_id(session_id)?;
    validate_stack_terminal_size(cols, rows)
}

#[cfg(test)]
pub(crate) fn cwd_after_terminal_input(current: &Path, input: &str) -> Option<PathBuf> {
    let mut cwd = None;
    let mut base = current.to_path_buf();
    for line in input.lines() {
        if let Some(next) = cwd_after_terminal_line(&base, line) {
            base = next.clone();
            cwd = Some(next);
        }
    }
    cwd
}

fn cwd_after_terminal_line(current: &Path, line: &str) -> Option<PathBuf> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    let rest = if lower == "cd" || lower == "chdir" {
        return Some(home_dir().unwrap_or_else(|| current.to_path_buf()));
    } else if lower.starts_with("cd ") {
        &trimmed[3..]
    } else if lower.starts_with("chdir ") {
        &trimmed[6..]
    } else if lower.starts_with("set-location ") {
        &trimmed[13..]
    } else if lower.starts_with("sl ") {
        &trimmed[3..]
    } else {
        return None;
    };
    let target = normalize_cd_target(rest)?;
    let next = if Path::new(&target).is_absolute() {
        PathBuf::from(target)
    } else {
        current.join(target)
    };
    if next.is_dir() {
        Some(std::fs::canonicalize(&next).unwrap_or(next))
    } else {
        None
    }
}

fn normalize_cd_target(rest: &str) -> Option<String> {
    let mut value = rest.trim();
    if value.starts_with("/d ") || value.starts_with("/D ") {
        value = value[3..].trim();
    }
    for flag in ["-LiteralPath", "-Path"] {
        if value
            .get(..flag.len())
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(flag))
        {
            value = value[flag.len()..].trim();
        }
    }
    if value.is_empty() || value.starts_with("/?") {
        return None;
    }
    Some(strip_matching_quotes(value).to_string())
}

fn strip_matching_quotes(value: &str) -> &str {
    if value.len() >= 2 {
        let bytes = value.as_bytes();
        if (bytes[0] == b'"' && bytes[value.len() - 1] == b'"')
            || (bytes[0] == b'\'' && bytes[value.len() - 1] == b'\'')
        {
            return &value[1..value.len() - 1];
        }
    }
    value
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
}

fn stack_terminal_cwd_string(cwd: &Path) -> String {
    display_stack_terminal_path(cwd)
}

fn display_stack_terminal_path(path: &Path) -> String {
    let value = path.to_string_lossy();
    if let Some(rest) = value.strip_prefix("\\\\?\\UNC\\") {
        return format!("\\\\{rest}");
    }
    value
        .strip_prefix("\\\\?\\")
        .unwrap_or(value.as_ref())
        .to_string()
}

fn terminal_event_target_label(target_label: Option<&str>) -> Result<String, String> {
    match target_label.unwrap_or(shell_windows::STACK_POPUP_LABEL) {
        shell_windows::STACK_POPUP_LABEL => Ok(shell_windows::STACK_POPUP_LABEL.to_string()),
        shell_windows::TERMINAL_PANEL_LABEL => Ok(shell_windows::TERMINAL_PANEL_LABEL.to_string()),
        other => Err(format!("Unsupported terminal event target: {other}")),
    }
}

fn emit_terminal_closed(
    app_handle: &AppHandle,
    target_label: &str,
    snapshot: &StackTerminalSessionSnapshot,
) {
    let _ = app_handle.emit_to(
        target_label,
        crate::contracts::events::STACK_TERMINAL_CLOSED,
        snapshot,
    );
}

#[cfg(test)]
fn test_child() -> Box<dyn PtyChild + Send> {
    let pty_system = native_pty_system();
    let pty_pair = pty_system
        .openpty(PtySize {
            rows: 1,
            cols: 1,
            pixel_width: 0,
            pixel_height: 0,
        })
        .unwrap();
    #[cfg(windows)]
    let command = CommandBuilder::new("cmd.exe");
    #[cfg(not(windows))]
    let command = CommandBuilder::new("sh");
    pty_pair.slave.spawn_command(command).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    #[test]
    fn terminal_profiles_have_fixed_process_plans() {
        let windows_terminal = terminal_process_plan(TerminalProfile::WindowsTerminal).unwrap();
        let powershell = terminal_process_plan(TerminalProfile::PowerShell).unwrap();
        let git_bash_candidates = git_bash_candidates();

        assert!(windows_terminal.executable.is_absolute());
        assert!(powershell.executable.is_absolute());
        assert!(windows_terminal.executable.ends_with(r"System32\cmd.exe"));
        assert!(
            !windows_terminal.executable.ends_with("powershell.exe")
                || windows_terminal.executable.is_absolute()
        );
        assert!(!windows_terminal
            .candidates
            .iter()
            .any(|candidate| candidate == Path::new("powershell.exe")));
        assert!(git_bash_candidates
            .iter()
            .any(|candidate| candidate.ends_with(r"Git\bin\bash.exe")));
        assert!(!git_bash_candidates
            .iter()
            .any(|candidate| candidate == Path::new("bash.exe")));
        assert!(!windows_terminal
            .args
            .iter()
            .any(|arg| arg.contains("cmd /c")));
        assert!(windows_terminal.args.iter().any(|arg| arg == "/K"));
        assert!(windows_terminal
            .args
            .iter()
            .any(|arg| arg.contains("-ExecutionPolicy Bypass")));
        assert!(windows_terminal
            .args
            .iter()
            .any(|arg| arg.contains("pwsh.exe ")));
        assert!(windows_terminal
            .args
            .iter()
            .any(|arg| arg.contains("-EncodedCommand")));
        assert!(windows_terminal
            .args
            .iter()
            .any(|arg| arg.contains("-NoProfile")));
        assert!(!windows_terminal
            .args
            .iter()
            .any(|arg| arg.contains("Set-Alias")));
        assert!(!windows_terminal
            .args
            .iter()
            .any(|arg| arg.contains("Set-PSReadLineKeyHandler")));
    }

    #[test]
    fn powershell_startup_is_hidden_and_preserves_tab_completion_cycling() {
        let startup_script = powershell_startup_script();
        assert!(startup_script.contains("InlinePrediction = \"`e[38;5;240m\""));
        assert!(startup_script.contains("ListPrediction = \"`e[38;5;244m\""));
        assert!(startup_script.contains("Set-PSReadLineOption -PredictionSource None"));
        assert!(!startup_script.contains("-Key RightArrow"));
        assert!(startup_script.contains("Set-PSReadLineKeyHandler -Key Tab -ScriptBlock"));
        assert!(startup_script.contains("$linePrefix = $beforeLine.Substring(0, $beforeCursor)"));
        assert!(startup_script
            .contains("$currentToken = ($linePrefix -split '\\s+')[-1].Trim([char]34, [char]39)"));
        assert!(startup_script.contains("Test-Path -LiteralPath $currentToken -PathType Container"));
        assert!(
            startup_script.contains("[Microsoft.PowerShell.PSConsoleReadLine]::AcceptSuggestion()")
        );
        assert!(
            startup_script.contains("[Microsoft.PowerShell.PSConsoleReadLine]::TabCompleteNext()")
        );
        assert!(startup_script
            .contains("if ($beforeLine -eq $afterLine -and $beforeCursor -eq $afterCursor)"));
        assert!(!startup_script
            .contains("Set-PSReadLineKeyHandler -Key Tab -Function AcceptSuggestion"));
        assert!(startup_script
            .contains("Set-PSReadLineKeyHandler -Key Shift+Tab -Function TabCompletePrevious"));
        assert!(startup_script
            .contains("Set-PSReadLineKeyHandler -Key Ctrl+Spacebar -Function MenuComplete"));
        assert!(startup_script.contains(
            "Set-Alias -Name ls -Value Get-ChildItem -Force -ErrorAction SilentlyContinue"
        ));
        assert!(!startup_script.contains("\"Clear-Host\","));
        assert!(startup_script.contains("function prompt"));
        assert!(startup_script.contains("git @g rev-parse --is-inside-work-tree"));
        assert!(startup_script.contains("git @g status --porcelain=v1 -z"));
        assert!(startup_script.contains("$parts = @($branch)"));
        assert!(startup_script.contains(
            "Write-Host -NoNewline \"$($executionContext.SessionState.Path.CurrentLocation)"
        ));
        assert!(!startup_script.contains(
            "Write-Host -NoNewline \"PS $($executionContext.SessionState.Path.CurrentLocation)"
        ));
        assert!(
            startup_script.contains("Write-Host -NoNewline \" ($gitLine)\" -ForegroundColor Cyan")
        );
        // No unconditional blank line: the separator is gated on a command having run since the last prompt.
        assert!(!startup_script.contains("Write-Host ''"));
        assert!(startup_script.contains(
            "$gap = ($null -ne $global:JasonShellLastHistoryId) -and ($jid -ne $global:JasonShellLastHistoryId)"
        ));
        assert!(startup_script.contains("$global:JasonShellLastHistoryId = $jid"));
        assert!(startup_script.contains("if ($gap) {"));
        assert!(startup_script.contains("$Host.UI.RawUI.CursorPosition"));
        assert!(startup_script.contains("if ($x -ne 0 -or $y -ne 0)"));
        // Separator is emitted after the 133;D / CurrentDir markers and before 133;A, never inside the output region.
        let sep = startup_script.find("if ($gap) {").expect("gap block");
        let end_marker = startup_script
            .find("Write-Host -NoNewline \"`e]133;D;$last`a`e]133;CurrentDir;$cwd`a\"")
            .expect("133;D marker write");
        let prompt_marker = startup_script
            .find("Write-Host -NoNewline \"`e]133;A`a\"")
            .expect("133;A marker write");
        assert!(end_marker < sep);
        assert!(sep < prompt_marker);
        assert!(!startup_script.contains("$parts = @(\"git\", $branch)"));
        assert!(startup_script.contains("$($executionContext.SessionState.Path.CurrentLocation)"));
        assert!(
            !startup_script.contains("PS $($executionContext.SessionState.Path.CurrentLocation)")
        );

        let encoded = powershell_encoded_command(&startup_script);
        assert!(!encoded.contains("Set-Alias"));
        assert!(!encoded.contains("Set-PSReadLineKeyHandler"));

        let launch_line =
            powershell_cmd_launch_line(PathBuf::from(r"C:\Program Files\PowerShell\7\pwsh.exe"));
        assert!(launch_line.contains("-NoProfile"));
        assert!(launch_line.contains("-EncodedCommand"));
        assert!(!launch_line.contains("-Command"));
        assert!(!launch_line.contains("Invoke-Expression $env:JASONSHELL_POWERSHELL_STARTUP"));
        assert!(!launch_line.contains("Set-Alias"));
        assert!(!launch_line.contains("Set-PSReadLineKeyHandler"));
    }

    #[test]
    fn powershell_conpty_session_stays_running_after_start() {
        let root = test_dir("conpty-start");
        let mut session = spawn_terminal_session(
            None,
            TerminalProfile::PowerShell,
            root.clone(),
            shell_windows::STACK_POPUP_LABEL.to_string(),
        )
        .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(300));
        let sink = super::super::terminal_stream::test_support::VecSink::new();
        session.stream.attach(0, sink.clone()).expect("attach");
        let output = String::from_utf8_lossy(
            &super::super::terminal_stream::test_support::collect_output(&sink),
        )
        .into_owned();
        assert!(
            matches!(session.child.try_wait(), Ok(None)),
            "PowerShell ConPTY session exited early with output: {output:?}"
        );
        assert!(
            !output.contains("is not recognized as an internal or external command"),
            "PowerShell launch command was quoted incorrectly: {output:?}"
        );
        let _ = session.child.kill();
        let _ = session.child.wait();
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn cmd_conpty_spawn_smoke() {
        let root = test_dir("conpty-cmd");
        let pty_system = native_pty_system();
        let pty_pair = pty_system
            .openpty(PtySize {
                rows: 30,
                cols: 120,
                pixel_width: 0,
                pixel_height: 0,
            })
            .unwrap();
        let mut command = CommandBuilder::new("cmd.exe");
        command.cwd(&root);
        let mut child = pty_pair.slave.spawn_command(command).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert!(child.try_wait().unwrap().is_none());
        let _ = child.kill();
        let _ = child.wait();
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn cmd_launches_pwsh_in_conpty() {
        let root = test_dir("conpty-cmd-pwsh");
        let pty_system = native_pty_system();
        let pty_pair = pty_system
            .openpty(PtySize {
                rows: 30,
                cols: 120,
                pixel_width: 0,
                pixel_height: 0,
            })
            .unwrap();
        let mut command = CommandBuilder::new("cmd.exe");
        command.args([
            "/K",
            r#""C:\Program Files\PowerShell\7\pwsh.exe" -NoLogo -ExecutionPolicy Bypass -NoExit"#,
        ]);
        command.cwd(&root);
        let mut child = pty_pair.slave.spawn_command(command).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(500));
        assert!(child.try_wait().unwrap().is_none());
        let _ = child.kill();
        let _ = child.wait();
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn terminal_reader_forwards_raw_bytes_untouched_even_when_utf8_is_split_across_reads() {
        struct Chunks(std::collections::VecDeque<Vec<u8>>);
        impl Read for Chunks {
            fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
                let Some(chunk) = self.0.pop_front() else {
                    return Ok(0);
                };
                buffer[..chunk.len()].copy_from_slice(&chunk);
                Ok(chunk.len())
            }
        }
        let reads = vec![
            vec![0xE2, 0x94],
            vec![0x80, b' ', b'O', b'K'],
            b"bad".to_vec(),
            vec![0xF0, 0x9F],
        ];
        let expected: Vec<u8> = reads.iter().flatten().copied().collect();
        let stream = TerminalStream::new(REPLAY_RING_BYTES);
        let reader = spawn_terminal_reader(Chunks(reads.into()), Arc::clone(&stream));
        reader.join().expect("reader thread");
        let sink = super::super::terminal_stream::test_support::VecSink::new();
        stream.attach(0, sink.clone()).expect("attach");
        // No Rust-side decoding: an incomplete trailing sequence is delivered as-is; the renderer's
        // streaming decoder completes or replaces it.
        assert_eq!(
            super::super::terminal_stream::test_support::collect_output(&sink),
            expected
        );
        assert!(
            stream.is_quiet(Duration::from_secs(60)),
            "reader reported completion"
        );
    }

    #[test]
    fn terminal_frames_are_raw_response_bodies_not_json() {
        let body = TerminalFrame(vec![1, 0, 1, 2, 3]).body().expect("body");
        assert!(matches!(body, InvokeResponseBody::Raw(bytes) if bytes == vec![1, 0, 1, 2, 3]));
    }

    #[test]
    fn terminal_attach_authorizes_the_caller_against_the_session_target() {
        let mut registry = StackTerminalRegistry::default();
        registry.insert_test_session_for_target(
            "stack-term-attach".into(),
            PathBuf::from("C:/"),
            shell_windows::TERMINAL_PANEL_LABEL.to_string(),
        );
        let session = registry.session_mut("stack-term-attach").expect("session");
        let command = crate::contracts::commands::ATTACH_STACK_TERMINAL_SESSION;
        assert!(authorize_stack_terminal_session_target(
            shell_windows::TERMINAL_PANEL_LABEL,
            &session.target_label,
            command
        )
        .is_ok());
        assert!(authorize_stack_terminal_session_target(
            shell_windows::STACK_POPUP_LABEL,
            &session.target_label,
            command
        )
        .is_err());
        assert!(validate_stack_terminal_session_id("../escape").is_err());
    }

    #[test]
    fn display_paths_strip_extended_windows_prefix() {
        assert_eq!(
            display_stack_terminal_path(Path::new(r"\\?\C:\dev")),
            r"C:\dev"
        );
        assert_eq!(
            display_stack_terminal_path(Path::new(r"\\?\UNC\server\share")),
            r"\\server\share"
        );
        assert_eq!(display_stack_terminal_path(Path::new(r"C:\dev")), r"C:\dev");
    }

    #[test]
    fn write_stack_terminal_session_authorizes_before_writer_clone() {
        let source = include_str!("terminal.rs");
        let write_fn = source
            .split("pub(crate) async fn write_stack_terminal_session(")
            .nth(1)
            .expect("write fn present");
        let auth_pos = write_fn
            .find("authorize_stack_terminal_session_target")
            .expect("auth guard present");
        let writer_pos = write_fn.find(".writer").expect("writer clone present");
        assert!(auth_pos < writer_pos);
    }

    #[test]
    fn generated_terminal_session_ids_are_bounded() {
        let first = new_stack_terminal_session_id();
        let second = new_stack_terminal_session_id();

        assert_ne!(first, second);
        assert!(validate_stack_terminal_session_id(&first).is_ok());
        assert!(first.len() <= MAX_STACK_TERMINAL_SESSION_ID_LEN);
        assert!(validate_stack_terminal_session_id("../bad").is_err());
        assert!(validate_stack_terminal_session_id(&"x".repeat(80)).is_err());
    }

    #[test]
    fn cd_commands_update_tracked_terminal_cwd() {
        let root = test_dir("cwd");
        let nested = root.join("nested");
        std::fs::create_dir_all(&nested).unwrap();

        let updated =
            cwd_after_terminal_input(&root, &format!("cd {}\n", quote_arg(&nested))).unwrap();
        assert_eq!(
            std::fs::canonicalize(updated).unwrap(),
            std::fs::canonicalize(&nested).unwrap()
        );

        let relative = cwd_after_terminal_input(&nested, "cd ..\n").unwrap();
        assert_eq!(
            std::fs::canonicalize(relative).unwrap(),
            std::fs::canonicalize(&root).unwrap()
        );

        assert!(cwd_after_terminal_input(&root, "npm run check\n").is_none());
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn terminal_runtime_state_keeps_more_than_four_active_sessions() {
        let mut registry = StackTerminalRegistry::default();
        for index in 0..6 {
            registry.insert_test_session(format!("stack-term-{index}"), PathBuf::from(r"C:\dev"));
        }

        assert_eq!(registry.list_by_target(None).len(), 6);
    }

    #[test]
    fn terminal_stop_request_transfers_ownership_without_resurrection() {
        let mut registry = StackTerminalRegistry::default();
        let session_id = "stack-term-race";

        assert!(registry.request_stop(session_id).unwrap().is_none());
        registry.insert_test_session(session_id.to_string(), PathBuf::from(r"C:\dev"));
        let mut stopped = registry.request_stop(session_id).unwrap().unwrap();
        assert_eq!(stopped.id, session_id);
        assert_eq!(stopped.cwd, PathBuf::from(r"C:\dev"));
        assert!(registry.session_mut(session_id).is_err());
        assert!(registry.request_stop(session_id).unwrap().is_none());

        // Cleanup owns the removed session. Updating or dropping that detached
        // value cannot restore it to the registry, unlike the former fake
        // test-only tombstone consumer, which had no production caller.
        stopped.running = false;
        assert!(!stopped.snapshot().running);
        assert!(registry.list_by_target(None).is_empty());
        drop(stopped);
        assert!(registry.session_mut(session_id).is_err());
        assert!(registry.remove(session_id).is_err());
    }

    #[test]
    fn terminal_registry_lists_and_renames_target_scoped_sessions() {
        let mut registry = StackTerminalRegistry::default();
        registry.insert_test_session_for_target(
            "stack-term-panel".to_string(),
            PathBuf::from(r"C:\dev\panel"),
            shell_windows::TERMINAL_PANEL_LABEL.to_string(),
        );
        registry.insert_test_session_for_target(
            "stack-term-popup".to_string(),
            PathBuf::from(r"C:\dev\popup"),
            shell_windows::STACK_POPUP_LABEL.to_string(),
        );

        let panel_sessions = registry.list_by_target(Some(shell_windows::TERMINAL_PANEL_LABEL));
        assert_eq!(panel_sessions.len(), 1);
        assert_eq!(panel_sessions[0].session_id, "stack-term-panel");
        assert_eq!(panel_sessions[0].title, "PowerShell");
        assert!(panel_sessions[0].created_at > 0);

        let renamed = registry
            .rename("stack-term-panel", "API server".to_string())
            .unwrap();
        assert_eq!(renamed.title, "API server");
        assert_eq!(
            registry.list_by_target(Some(shell_windows::TERMINAL_PANEL_LABEL))[0].title,
            "API server"
        );
    }

    #[test]
    fn terminal_registry_stops_only_requested_target_sessions() {
        let mut registry = StackTerminalRegistry::default();
        registry.insert_test_session_for_target(
            "stack-term-panel-a".to_string(),
            PathBuf::from(r"C:\dev\panel-a"),
            shell_windows::TERMINAL_PANEL_LABEL.to_string(),
        );
        registry.insert_test_session_for_target(
            "stack-term-panel-b".to_string(),
            PathBuf::from(r"C:\dev\panel-b"),
            shell_windows::TERMINAL_PANEL_LABEL.to_string(),
        );
        registry.insert_test_session_for_target(
            "stack-term-popup".to_string(),
            PathBuf::from(r"C:\dev\popup"),
            shell_windows::STACK_POPUP_LABEL.to_string(),
        );

        let stopped = registry.request_stop_by_target(shell_windows::TERMINAL_PANEL_LABEL);
        assert_eq!(stopped.len(), 2);
        assert!(registry
            .list_by_target(Some(shell_windows::TERMINAL_PANEL_LABEL))
            .is_empty());
        assert_eq!(
            registry
                .list_by_target(Some(shell_windows::STACK_POPUP_LABEL))
                .len(),
            1
        );
        let mut stopped_ids = stopped
            .iter()
            .map(|session| session.id.as_str())
            .collect::<Vec<_>>();
        stopped_ids.sort_unstable();
        assert_eq!(stopped_ids, ["stack-term-panel-a", "stack-term-panel-b"]);
        assert!(stopped
            .iter()
            .all(|session| session.target_label == shell_windows::TERMINAL_PANEL_LABEL));
        for id in stopped_ids {
            assert!(registry.session_mut(id).is_err());
            assert!(registry.request_stop(id).unwrap().is_none());
        }
        assert!(registry
            .request_stop_by_target(shell_windows::TERMINAL_PANEL_LABEL)
            .is_empty());
        drop(stopped);
        let survivor = registry.session_mut("stack-term-popup").unwrap();
        assert_eq!(survivor.target_label, shell_windows::STACK_POPUP_LABEL);
        assert_eq!(survivor.cwd, PathBuf::from(r"C:\dev\popup"));
        assert!(survivor.running);
    }

    #[test]
    fn terminal_resize_request_rejects_invalid_session_and_bounds() {
        assert!(
            validate_stack_terminal_resize_request("../bad", 80, 24, Some(800), Some(400)).is_err()
        );
        assert!(validate_stack_terminal_resize_request(
            "stack-term-good",
            0,
            24,
            Some(800),
            Some(400)
        )
        .is_err());
        assert!(validate_stack_terminal_resize_request(
            "stack-term-good",
            80,
            0,
            Some(800),
            Some(400)
        )
        .is_err());
        assert!(validate_stack_terminal_resize_request(
            "stack-term-good",
            601,
            24,
            Some(800),
            Some(400)
        )
        .is_err());
        assert!(validate_stack_terminal_resize_request(
            "stack-term-good",
            80,
            301,
            Some(800),
            Some(400)
        )
        .is_err());
        assert!(
            validate_stack_terminal_resize_request("stack-term-good", 80, 24, None, None).is_ok()
        );
    }

    #[test]
    fn terminal_resize_test_session_records_requested_size() {
        let mut registry = StackTerminalRegistry::default();
        registry.insert_test_session("stack-term-resize".to_string(), PathBuf::from(r"C:\dev"));

        registry
            .resize_test_session("stack-term-resize", 132, 43, Some(1200), Some(700))
            .unwrap();

        assert_eq!(
            registry.test_session_size("stack-term-resize").unwrap(),
            StackTerminalSize {
                cols: 132,
                rows: 43,
                pixel_width: Some(1200),
                pixel_height: Some(700)
            }
        );
    }

    #[test]
    fn terminal_registry_keeps_live_session_visible_during_operations() {
        let mut registry = StackTerminalRegistry::default();
        registry.insert_test_session("stack-term-live".to_string(), PathBuf::from(r"C:\dev"));

        let _operation = registry.begin_test_operation("stack-term-live").unwrap();

        assert!(
            registry.session_mut("stack-term-live").is_ok(),
            "live terminal sessions must not disappear from registry during poll/write/resize"
        );
    }

    #[test]
    fn terminal_session_target_defaults_to_caller_and_rejects_foreign_target() {
        assert_eq!(
            terminal_session_target_label(shell_windows::STACK_POPUP_LABEL, None).unwrap(),
            shell_windows::STACK_POPUP_LABEL
        );
        assert_eq!(
            terminal_session_target_label(
                shell_windows::TERMINAL_PANEL_LABEL,
                Some(shell_windows::TERMINAL_PANEL_LABEL)
            )
            .unwrap(),
            shell_windows::TERMINAL_PANEL_LABEL
        );
        assert!(terminal_session_target_label(
            shell_windows::STACK_POPUP_LABEL,
            Some(shell_windows::TERMINAL_PANEL_LABEL)
        )
        .is_err());
    }

    #[test]
    fn terminal_session_target_auth_rejects_mismatched_caller() {
        assert!(authorize_stack_terminal_session_target(
            shell_windows::STACK_POPUP_LABEL,
            shell_windows::STACK_POPUP_LABEL,
            crate::contracts::commands::WRITE_STACK_TERMINAL,
        )
        .is_ok());
        assert!(authorize_stack_terminal_session_target(
            shell_windows::STACK_POPUP_LABEL,
            shell_windows::TERMINAL_PANEL_LABEL,
            crate::contracts::commands::WRITE_STACK_TERMINAL,
        )
        .is_err());
    }

    #[test]
    fn terminal_list_target_defaults_to_caller_and_rejects_other_target() {
        assert_eq!(
            terminal_session_target_label(shell_windows::STACK_POPUP_LABEL, None).unwrap(),
            shell_windows::STACK_POPUP_LABEL
        );
        assert!(terminal_session_target_label(
            shell_windows::STACK_POPUP_LABEL,
            Some(shell_windows::TERMINAL_PANEL_LABEL)
        )
        .is_err());
    }

    fn exited_registry(id: &str) -> (StackTerminalRegistry, Arc<TerminalStream>) {
        let mut registry = StackTerminalRegistry::default();
        registry.insert_test_session_for_target(
            id.to_string(),
            PathBuf::from("C:/"),
            shell_windows::TERMINAL_PANEL_LABEL.to_string(),
        );
        let stream = Arc::clone(&registry.sessions.get(id).expect("session").stream);
        (registry, stream)
    }

    #[test]
    fn a_naturally_exited_session_stays_listed_and_attachable_after_its_pty_is_reaped() {
        use super::super::terminal_stream::test_support::{
            collect_output, decode, Decoded, VecSink,
        };
        let id = "stack-term-exited";
        let (mut registry, stream) = exited_registry(id);
        stream.push(b"hello");
        stream.finish(Some("[exited]"), "exited");
        registry.mark_exited(id);
        // The drain moves the live session (child, PTY, reader) out of the registry.
        drop(registry.request_stop(id).expect("stop"));
        let panel = shell_windows::TERMINAL_PANEL_LABEL;
        let listed = registry.list_by_target(Some(panel));
        assert_eq!(listed.len(), 1);
        assert!(!listed[0].running, "exited session is not running");
        assert!(
            registry.sessions.is_empty(),
            "no live session is held for it"
        );
        let attached = registry
            .authorized_stream(
                panel,
                id,
                crate::contracts::commands::ATTACH_STACK_TERMINAL_SESSION,
            )
            .expect("still attachable");
        let sink = VecSink::new();
        attached.attach(0, sink.clone()).expect("attach");
        let decoded: Vec<_> = sink.frames().iter().map(|frame| decode(frame)).collect();
        assert_eq!(collect_output(&sink), b"hello[exited]");
        assert_eq!(decoded.last(), Some(&Decoded::Closed("exited".into())));
        assert!(registry
            .authorized_stream(
                shell_windows::STACK_POPUP_LABEL,
                id,
                crate::contracts::commands::ATTACH_STACK_TERMINAL_SESSION
            )
            .is_err());
        assert!(registry
            .list_by_target(Some(shell_windows::STACK_POPUP_LABEL))
            .is_empty());
    }

    #[test]
    fn attaching_while_the_drain_is_in_flight_uses_the_exited_entry() {
        let id = "stack-term-draining";
        let (mut registry, stream) = exited_registry(id);
        stream.finish(None, "exited");
        registry.mark_exited(id);
        // Live session and exited entry coexist until the drain takes the session: listed once.
        assert_eq!(registry.list_by_target(None).len(), 1);
        assert!(registry
            .authorized_stream(
                shell_windows::TERMINAL_PANEL_LABEL,
                id,
                crate::contracts::commands::ACK_STACK_TERMINAL_OUTPUT
            )
            .is_ok());
    }

    #[test]
    fn explicit_stop_removes_the_session_and_forgets_exited_entries_on_request() {
        let id = "stack-term-stop";
        let (mut registry, _stream) = exited_registry(id);
        drop(registry.request_stop(id).expect("stop"));
        assert!(
            registry.list_by_target(None).is_empty(),
            "an explicit stop leaves nothing listed"
        );
        assert!(registry
            .authorized_stream(
                shell_windows::TERMINAL_PANEL_LABEL,
                id,
                crate::contracts::commands::ATTACH_STACK_TERMINAL_SESSION
            )
            .is_err());

        let exited_id = "stack-term-closed-by-renderer";
        let (mut registry, stream) = exited_registry(exited_id);
        stream.finish(None, "exited");
        registry.mark_exited(exited_id);
        drop(registry.request_stop(exited_id).expect("drain"));
        let stop = crate::contracts::commands::STOP_STACK_TERMINAL;
        assert!(registry
            .remove_exited(shell_windows::STACK_POPUP_LABEL, exited_id, stop)
            .is_err());
        let removed = registry
            .remove_exited(shell_windows::TERMINAL_PANEL_LABEL, exited_id, stop)
            .expect("authorized")
            .expect("entry");
        assert!(!removed.running);
        assert!(registry.list_by_target(None).is_empty());
        assert!(registry
            .remove_exited(shell_windows::TERMINAL_PANEL_LABEL, exited_id, stop)
            .expect("second stop")
            .is_none());
    }

    #[test]
    fn exited_sessions_are_bounded_to_the_newest() {
        let mut registry = StackTerminalRegistry::default();
        for index in 0..(MAX_EXITED_SESSIONS + 8) {
            let id = format!("stack-term-bulk-{index}");
            registry.insert_test_session(id.clone(), PathBuf::from("C:/"));
            registry.mark_exited(&id);
        }
        assert_eq!(registry.exited.len(), MAX_EXITED_SESSIONS);
        assert!(!registry.exited.contains_key("stack-term-bulk-0"));
        assert!(registry
            .exited
            .contains_key(&format!("stack-term-bulk-{}", MAX_EXITED_SESSIONS + 7)));
    }

    fn test_dir(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "jasonshell-stack-terminal-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    fn quote_arg(path: &Path) -> String {
        format!("\"{}\"", path.to_string_lossy())
    }
}
