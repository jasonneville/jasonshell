//! Single instance enforcement and argv forwarding over a per-user named pipe.
//!
//! - A per-session, per-user named mutex is created in `main` before any shell
//!   mutation. The first process keeps running; later launches forward their
//!   argv and exit.
//! - Forwarding uses `\\.\pipe\JasonShell-<session>-<SID-hash>`: created by the
//!   first instance with `FILE_FLAG_FIRST_PIPE_INSTANCE`, a DACL granting access
//!   only to the current user SID, remote clients rejected, byte mode, and a
//!   single instance of the pipe (the name cannot be squatted while we live).
//! - Frames are `u32` little-endian length + JSON, at most `MAX_FRAME` bytes,
//!   every read and write has a deadline (overlapped I/O with `CancelIoEx`), and
//!   a stalled client costs the server at most `io_timeout`.
//! - The server never executes payloads. It hands argv to the handler, which is
//!   the existing `automation` validator plus an allow-list gate.
//!
//! Exit codes of a forwarding client: 0 accepted, 2 rejected, 3 error/timeout
//! reported by the running instance, 4 mutex held but the pipe is unreachable.

use super::win::{self, pcwstr, wide, OwnedHandle};
use serde::{Deserialize, Serialize};
use std::io;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    GetLastError, LocalFree, ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, ERROR_FILE_NOT_FOUND,
    ERROR_IO_PENDING, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, HANDLE, HLOCAL, WAIT_OBJECT_0,
    WAIT_TIMEOUT,
};
use windows::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, ReadFile, WriteFile, FILE_FLAGS_AND_ATTRIBUTES, FILE_FLAG_FIRST_PIPE_INSTANCE,
    FILE_FLAG_OVERLAPPED, FILE_SHARE_MODE, OPEN_EXISTING, PIPE_ACCESS_DUPLEX,
    SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT,
};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, WaitNamedPipeW, PIPE_READMODE_BYTE,
    PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
};
use windows::Win32::System::Threading::{
    CreateEventW, SetEvent, WaitForMultipleObjects, WaitForSingleObject,
};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};

pub const MAX_FRAME: usize = 16 * 1024;
const MAX_ARGV: usize = 32;
const PROTOCOL_VERSION: u32 = 1;
pub const CLIENT_CONNECT_TIMEOUT: Duration = Duration::from_millis(2500);
pub const IO_TIMEOUT: Duration = Duration::from_secs(2);

pub const EXIT_ACCEPTED: i32 = 0;
pub const EXIT_REJECTED: i32 = 2;
pub const EXIT_ERROR: i32 = 3;
pub const EXIT_UNREACHABLE: i32 = 4;

// ---------------------------------------------------------------- protocol

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub v: u32,
    pub argv: Vec<String>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ReplyStatus {
    Accepted,
    Rejected,
    Error,
    /// The running instance has accepted exit; a relaunch should wait for the
    /// instance mutex to free up and become the primary itself.
    Exiting,
}

/// `code` and `data` are optional and skipped when absent, so an old server's reply still parses and a plain
/// reply keeps its three keys.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Reply {
    pub v: u32,
    pub status: ReplyStatus,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<serde_json::Value>,
}

impl Reply {
    pub fn new(status: ReplyStatus, message: impl Into<String>) -> Self {
        Self {
            v: PROTOCOL_VERSION,
            status,
            message: message.into(),
            code: None,
            data: None,
        }
    }

    pub fn with_code(mut self, code: impl Into<String>) -> Self {
        self.code = Some(code.into());
        self
    }

    pub fn with_data(mut self, data: serde_json::Value) -> Self {
        self.data = Some(data);
        self
    }
}

pub fn encode_frame<T: Serialize>(value: &T) -> Result<Vec<u8>, String> {
    let payload = serde_json::to_vec(value).map_err(|error| error.to_string())?;
    if payload.is_empty() || payload.len() > MAX_FRAME {
        return Err("message exceeds the forwarding size limit".to_string());
    }
    let mut frame = Vec::with_capacity(4 + payload.len());
    frame.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    frame.extend_from_slice(&payload);
    Ok(frame)
}

pub fn frame_length_is_valid(length: u32) -> bool {
    length != 0 && length as usize <= MAX_FRAME
}

pub fn parse_request(payload: &[u8]) -> Result<Request, String> {
    let request: Request = serde_json::from_slice(payload)
        .map_err(|_| "forwarded message is not a valid request".to_string())?;
    if request.v != PROTOCOL_VERSION {
        return Err("unsupported forwarding protocol version".to_string());
    }
    if request.argv.len() > MAX_ARGV {
        return Err("too many forwarded arguments".to_string());
    }
    Ok(request)
}

// ------------------------------------------------------------------- names

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstanceNames {
    pub mutex: String,
    pub pipe: String,
}

pub fn names_for(session: u32, sid: &str) -> InstanceNames {
    let hash = win::sid_hash(sid);
    InstanceNames {
        mutex: format!("Local\\JasonShell.Instance.{hash}"),
        pipe: format!("\\\\.\\pipe\\JasonShell-{session}-{hash}"),
    }
}

pub fn names_for_current() -> Option<InstanceNames> {
    Some(names_for(
        win::current_session_id(),
        &win::current_user_sid_string()?,
    ))
}

/// DACL: full access for exactly one SID, nothing inherited, nobody else.
pub fn pipe_sddl(sid: &str) -> String {
    format!("D:P(A;;GA;;;{sid})")
}

// ------------------------------------------------------------------- mutex

pub enum Acquire {
    First(OwnedHandle),
    AlreadyRunning,
}

/// A security descriptor built from SDDL, freed on drop.
pub(crate) struct SecurityDescriptor {
    attributes: SECURITY_ATTRIBUTES,
    descriptor: PSECURITY_DESCRIPTOR,
}

impl SecurityDescriptor {
    pub(crate) fn from_sddl(sddl: &str) -> io::Result<Self> {
        let sddl = wide(sddl);
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        // SAFETY: the SDDL buffer outlives the call; the result is freed in Drop.
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                pcwstr(&sddl),
                SDDL_REVISION_1,
                &mut descriptor,
                None,
            )
        }
        .map_err(|error| io_error(&error))?;
        Ok(Self {
            attributes: SECURITY_ATTRIBUTES {
                nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: descriptor.0,
                bInheritHandle: false.into(),
            },
            descriptor,
        })
    }

    pub(crate) fn attributes(&self) -> *const SECURITY_ATTRIBUTES {
        &self.attributes
    }
}

impl Drop for SecurityDescriptor {
    fn drop(&mut self) {
        // SAFETY: the descriptor came from ConvertString...; freed exactly once.
        let _ = unsafe { LocalFree(Some(HLOCAL(self.descriptor.0))) };
    }
}

pub fn acquire_mutex(name: &str) -> io::Result<Acquire> {
    acquire_mutex_with_sddl(name, None)
}

/// Creates (or finds) the instance mutex. Production passes a DACL granting the
/// current user, so an elevated and a medium-integrity launch of the same user
/// see one object instead of the second getting `ACCESS_DENIED`.
pub fn acquire_mutex_with_sddl(name: &str, sddl: Option<&str>) -> io::Result<Acquire> {
    use windows::Win32::System::Threading::CreateMutexW;
    let name = wide(name);
    let descriptor = sddl.map(SecurityDescriptor::from_sddl).transpose()?;
    // SAFETY: the name buffer and the descriptor outlive the call.
    let handle = unsafe {
        CreateMutexW(
            descriptor.as_ref().map(SecurityDescriptor::attributes),
            false,
            pcwstr(&name),
        )
    }
    .map_err(|error| io_error(&error))?;
    let handle = OwnedHandle(handle);
    // SAFETY: read immediately after CreateMutexW on the same thread.
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        return Ok(Acquire::AlreadyRunning);
    }
    Ok(Acquire::First(handle))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MutexFailure {
    /// Someone owns the mutex (we just cannot open it): act as a second launch.
    AlreadyRunning,
    /// Cannot tell: do not start a second shell.
    FailClosed,
}

/// What a failed `CreateMutexW` means. `ACCESS_DENIED` means the object exists
/// with a DACL that excludes us (typically an elevated first instance); any other
/// failure is resolved by probing the forwarding pipe, and refuses to start a
/// second shell when even that is silent.
pub fn mutex_failure_policy(
    error: &io::Error,
    pipe_reachable: impl FnOnce() -> bool,
) -> MutexFailure {
    if error.raw_os_error() == Some(ERROR_ACCESS_DENIED.0 as i32) || pipe_reachable() {
        MutexFailure::AlreadyRunning
    } else {
        MutexFailure::FailClosed
    }
}

/// The user SID must own the server end of the pipe we are about to talk to.
pub fn server_owner_ok(server_sid: Option<&str>, current_sid: Option<&str>) -> bool {
    matches!((server_sid, current_sid), (Some(server), Some(current)) if server == current)
}

/// Reply text is untrusted: drop control characters other than newline (no
/// terminal escape sequences) and bound the length before printing.
pub fn sanitize_message(text: &str) -> String {
    text.chars()
        .filter(|character| !character.is_control() || *character == '\n')
        .take(2000)
        .collect()
}

fn io_error(error: &windows::core::Error) -> io::Error {
    io::Error::from_raw_os_error((error.code().0 & 0xFFFF) as i32)
}

// ------------------------------------------------------------ overlapped io

struct Event(OwnedHandle);

impl Event {
    fn new() -> io::Result<Self> {
        // SAFETY: anonymous manual-reset event.
        let handle = unsafe { CreateEventW(None, true, false, PCWSTR::null()) }
            .map_err(|error| io_error(&error))?;
        Ok(Self(OwnedHandle(handle)))
    }

    fn raw(&self) -> HANDLE {
        self.0.raw()
    }
}

/// Finishes an overlapped operation that was just started: waits for it, the
/// optional `stop` event, or the deadline; cancels on timeout/stop.
fn complete(
    pipe: HANDLE,
    overlapped: &mut OVERLAPPED,
    event: &Event,
    started: windows::core::Result<()>,
    deadline: Instant,
    stop: Option<HANDLE>,
) -> io::Result<u32> {
    match started {
        Ok(()) => {}
        Err(error) if error.code() == ERROR_IO_PENDING.to_hresult() => {
            let remaining = deadline.saturating_duration_since(Instant::now());
            let millis = remaining.as_millis().min(0xFFFF_FFFE) as u32;
            let handles: Vec<HANDLE> = match stop {
                Some(stop) => vec![event.raw(), stop],
                None => vec![event.raw()],
            };
            // SAFETY: both handles are valid for the duration of the wait.
            let wait = unsafe { WaitForMultipleObjects(&handles, false, millis) };
            if wait != WAIT_OBJECT_0 {
                let mut transferred = 0;
                // SAFETY: cancels our own pending operation, then waits for the
                // cancellation to finish so `overlapped` can be reused/dropped.
                unsafe {
                    let _ = CancelIoEx(pipe, Some(overlapped));
                    let _ = GetOverlappedResult(pipe, overlapped, &mut transferred, true);
                }
                return Err(if wait == WAIT_TIMEOUT {
                    io::Error::from(io::ErrorKind::TimedOut)
                } else {
                    io::Error::from(io::ErrorKind::Interrupted)
                });
            }
        }
        Err(error) => return Err(io_error(&error)),
    }
    let mut transferred = 0;
    // SAFETY: the operation has completed (event signaled or finished inline).
    unsafe { GetOverlappedResult(pipe, overlapped, &mut transferred, false) }
        .map_err(|error| io_error(&error))?;
    Ok(transferred)
}

fn read_exact(pipe: HANDLE, buffer: &mut [u8], deadline: Instant) -> io::Result<()> {
    let event = Event::new()?;
    let mut filled = 0;
    while filled < buffer.len() {
        let mut overlapped = OVERLAPPED {
            hEvent: event.raw(),
            ..Default::default()
        };
        // SAFETY: the slice and the OVERLAPPED outlive the completed operation.
        let started = unsafe {
            ReadFile(
                pipe,
                Some(&mut buffer[filled..]),
                None,
                Some(&mut overlapped),
            )
        };
        let read = complete(pipe, &mut overlapped, &event, started, deadline, None)?;
        if read == 0 {
            return Err(io::Error::from(io::ErrorKind::UnexpectedEof));
        }
        filled += read as usize;
    }
    Ok(())
}

fn write_all(pipe: HANDLE, data: &[u8], deadline: Instant) -> io::Result<()> {
    let event = Event::new()?;
    let mut written = 0;
    while written < data.len() {
        let mut overlapped = OVERLAPPED {
            hEvent: event.raw(),
            ..Default::default()
        };
        // SAFETY: the slice and the OVERLAPPED outlive the completed operation.
        let started =
            unsafe { WriteFile(pipe, Some(&data[written..]), None, Some(&mut overlapped)) };
        let sent = complete(pipe, &mut overlapped, &event, started, deadline, None)?;
        if sent == 0 {
            return Err(io::Error::from(io::ErrorKind::WriteZero));
        }
        written += sent as usize;
    }
    Ok(())
}

fn read_frame(pipe: HANDLE, deadline: Instant) -> Result<Vec<u8>, FrameError> {
    let mut header = [0_u8; 4];
    read_exact(pipe, &mut header, deadline).map_err(FrameError::Io)?;
    let length = u32::from_le_bytes(header);
    if !frame_length_is_valid(length) {
        return Err(FrameError::BadLength);
    }
    let mut payload = vec![0_u8; length as usize];
    read_exact(pipe, &mut payload, deadline).map_err(FrameError::Io)?;
    Ok(payload)
}

enum FrameError {
    Io(io::Error),
    BadLength,
}

// ------------------------------------------------------------------ server

/// Creates the (only) pipe instance. Fails when the name is already in use.
pub fn create_pipe_instance(name: &str, sid: &str) -> io::Result<OwnedHandle> {
    let descriptor = SecurityDescriptor::from_sddl(&pipe_sddl(sid))?;
    let name = wide(name);
    // SAFETY: the descriptor's attributes and the name buffer outlive the call.
    let handle = unsafe {
        CreateNamedPipeW(
            pcwstr(&name),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            (MAX_FRAME + 4) as u32,
            (MAX_FRAME + 4) as u32,
            0,
            Some(descriptor.attributes()),
        )
    };
    if handle.is_invalid() {
        // SAFETY: read immediately after the failed call.
        let code = unsafe { GetLastError() };
        return Err(io::Error::from_raw_os_error(code.0 as i32));
    }
    Ok(OwnedHandle(handle))
}

/// Handler that ignores who the client is; production uses [`ClientHandler`].
#[cfg(test)]
pub type Handler = dyn Fn(Vec<String>) -> Reply + Send + Sync + 'static;

/// Facts about the pipe client that the server read from the OS, never from the payload.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClientInfo {
    /// Whether the client process image is this server's own executable; `None` when that could not be established
    /// (callers that care must treat `None` as "no").
    pub image_matches: Option<bool>,
}

/// A handler that receives the argv and the [`ClientInfo`] of the connected client.
pub type ClientHandler = dyn Fn(Vec<String>, ClientInfo) -> Reply + Send + Sync + 'static;

#[derive(Clone, Copy)]
pub struct ServerConfig {
    pub io_timeout: Duration,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            io_timeout: IO_TIMEOUT,
        }
    }
}

#[allow(dead_code)]
pub struct PipeServer {
    stop: Arc<Event>,
    stopped: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl PipeServer {
    #[cfg(test)]
    pub fn start(
        pipe: OwnedHandle,
        handler: Arc<Handler>,
        config: ServerConfig,
    ) -> io::Result<Self> {
        Self::start_with_client_info(
            pipe,
            Arc::new(move |argv, _client: ClientInfo| handler(argv)),
            config,
        )
    }

    pub fn start_with_client_info(
        pipe: OwnedHandle,
        handler: Arc<ClientHandler>,
        config: ServerConfig,
    ) -> io::Result<Self> {
        let stop = Arc::new(Event::new()?);
        let stopped = Arc::new(AtomicBool::new(false));
        let thread_stop = Arc::clone(&stop);
        let thread_stopped = Arc::clone(&stopped);
        let thread = std::thread::Builder::new()
            .name("jasonshell-instance-pipe".into())
            .spawn(move || serve(pipe, handler, config, thread_stop, thread_stopped))?;
        Ok(Self {
            stop,
            stopped,
            thread: Some(thread),
        })
    }

    #[allow(dead_code)] // production serves until process exit; tests stop it
    pub fn stop(mut self) {
        self.stopped.store(true, Ordering::Release);
        // SAFETY: the event handle is owned by `self.stop`.
        let _ = unsafe { SetEvent(self.stop.raw()) };
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn serve(
    pipe: OwnedHandle,
    handler: Arc<ClientHandler>,
    config: ServerConfig,
    stop: Arc<Event>,
    stopped: Arc<AtomicBool>,
) {
    let Ok(connect_event) = Event::new() else {
        FORWARDING_LIVE.store(0, Ordering::Release);
        return;
    };
    let mut backoff = SERVE_BACKOFF_MIN;
    while !stopped.load(Ordering::Acquire) {
        let mut overlapped = OVERLAPPED {
            hEvent: connect_event.raw(),
            ..Default::default()
        };
        // SAFETY: the pipe handle and OVERLAPPED outlive the completed operation.
        let started = unsafe { ConnectNamedPipe(pipe.raw(), Some(&mut overlapped)) };
        let connected = match started {
            Err(error) if error.code() == ERROR_PIPE_CONNECTED.to_hresult() => Ok(0),
            other => complete(
                pipe.raw(),
                &mut overlapped,
                &connect_event,
                other,
                Instant::now() + Duration::from_secs(3600),
                Some(stop.raw()),
            ),
        };
        match connected {
            Ok(_) => {
                serve_client(pipe.raw(), &*handler, config);
                backoff = SERVE_BACKOFF_MIN;
            }
            // The stop event fired: the only reason to leave the loop.
            Err(error) if error.kind() == io::ErrorKind::Interrupted => break,
            Err(error) if error.kind() == io::ErrorKind::TimedOut => continue,
            Err(_) => {
                // e.g. ERROR_NO_DATA: a client connected and closed before the
                // server started. The instance is still ours; reset it and keep
                // serving, with a bounded backoff so a persistent fault cannot spin.
                // SAFETY: the instance is ours.
                let _ = unsafe { DisconnectNamedPipe(pipe.raw()) };
                // SAFETY: waiting on our own stop event.
                let _ = unsafe { WaitForSingleObject(stop.raw(), backoff.as_millis() as u32) };
                backoff = (backoff * 2).min(SERVE_BACKOFF_MAX);
                continue;
            }
        }
        // SAFETY: the instance is ours; disconnecting readies it for the next client.
        let _ = unsafe { DisconnectNamedPipe(pipe.raw()) };
    }
    // The server is gone: forwarding must no longer be advertised as wired.
    FORWARDING_LIVE.store(0, Ordering::Release);
}

const SERVE_BACKOFF_MIN: Duration = Duration::from_millis(50);
const SERVE_BACKOFF_MAX: Duration = Duration::from_millis(500);

fn serve_client(pipe: HANDLE, handler: &ClientHandler, config: ServerConfig) {
    let deadline = Instant::now() + config.io_timeout;
    let client = ClientInfo {
        image_matches: win::pipe_client_is_current_image(pipe),
    };
    let reply = match read_frame(pipe, deadline) {
        Err(FrameError::Io(_)) => return, // stalled or vanished client: drop it
        Err(FrameError::BadLength) => Reply::new(
            ReplyStatus::Error,
            "forwarded message length is out of range",
        ),
        Ok(payload) => match parse_request(&payload) {
            Err(message) => Reply::new(ReplyStatus::Error, message),
            Ok(request) => handler(request.argv, client),
        },
    };
    if let Ok(frame) = encode_frame(&reply) {
        let _ = write_all(pipe, &frame, Instant::now() + config.io_timeout);
        // Let the client read the reply before the instance is disconnected:
        // it closes its end after reading, which completes this read with EOF.
        let mut one = [0_u8; 1];
        let _ = read_exact(pipe, &mut one, Instant::now() + Duration::from_secs(1));
    }
}

// ------------------------------------------------------------------ client

#[derive(Debug)]
pub enum ClientError {
    Unreachable,
    Timeout,
    TooLarge,
    Protocol(String),
}

#[derive(Clone, Copy)]
pub struct ClientConfig {
    pub connect_timeout: Duration,
    pub io_timeout: Duration,
}

impl Default for ClientConfig {
    fn default() -> Self {
        Self {
            connect_timeout: CLIENT_CONNECT_TIMEOUT,
            io_timeout: IO_TIMEOUT,
        }
    }
}

pub fn connect_client(name: &str, timeout: Duration) -> Result<OwnedHandle, ClientError> {
    let wide_name = wide(name);
    let deadline = Instant::now() + timeout;
    loop {
        // SAFETY: the name buffer outlives the call. SQOS identification level
        // keeps a hostile server from impersonating this client.
        let opened = unsafe {
            CreateFileW(
                pcwstr(&wide_name),
                0xC000_0000, // GENERIC_READ | GENERIC_WRITE
                FILE_SHARE_MODE(0),
                None,
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED
                    | FILE_FLAGS_AND_ATTRIBUTES(
                        SECURITY_SQOS_PRESENT.0 | SECURITY_IDENTIFICATION.0,
                    ),
                None,
            )
        };
        match opened {
            Ok(handle) => return Ok(OwnedHandle(handle)),
            Err(error) => {
                let busy = error.code() == ERROR_PIPE_BUSY.to_hresult();
                let missing = error.code() == ERROR_FILE_NOT_FOUND.to_hresult();
                if !busy && !missing {
                    return Err(ClientError::Unreachable);
                }
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    return Err(if busy {
                        ClientError::Timeout
                    } else {
                        ClientError::Unreachable
                    });
                }
                if busy {
                    // SAFETY: the name buffer outlives the call.
                    let _ = unsafe {
                        WaitNamedPipeW(pcwstr(&wide_name), remaining.as_millis().min(250) as u32)
                    };
                } else {
                    std::thread::sleep(remaining.min(Duration::from_millis(50)));
                }
            }
        }
    }
}

pub fn forward(name: &str, argv: &[String], config: ClientConfig) -> Result<Reply, ClientError> {
    let request = Request {
        v: PROTOCOL_VERSION,
        argv: argv.to_vec(),
    };
    if argv.len() > MAX_ARGV {
        return Err(ClientError::TooLarge);
    }
    let frame = encode_frame(&request).map_err(|_| ClientError::TooLarge)?;
    let pipe = connect_client(name, config.connect_timeout)?;
    // Only talk to a server run by this user (a squatted pipe name is not ours).
    let server_sid = win::pipe_server_user_sid(pipe.raw());
    if !server_owner_ok(
        server_sid.as_deref(),
        win::current_user_sid_string().as_deref(),
    ) {
        return Err(ClientError::Protocol(
            "the pipe server is not owned by the current user".into(),
        ));
    }
    let deadline = Instant::now() + config.io_timeout;
    write_all(pipe.raw(), &frame, deadline).map_err(map_client_io)?;
    let payload = match read_frame(pipe.raw(), deadline) {
        Ok(payload) => payload,
        Err(FrameError::Io(error)) => return Err(map_client_io(error)),
        Err(FrameError::BadLength) => {
            return Err(ClientError::Protocol("reply length out of range".into()))
        }
    };
    serde_json::from_slice::<Reply>(&payload)
        .map_err(|_| ClientError::Protocol("reply is not valid".into()))
}

fn map_client_io(error: io::Error) -> ClientError {
    match error.kind() {
        io::ErrorKind::TimedOut => ClientError::Timeout,
        _ => ClientError::Protocol(error.to_string()),
    }
}

/// Maps a client result to (message for stdout, process exit code).
pub fn client_outcome(result: Result<Reply, ClientError>) -> (String, i32) {
    match result {
        Ok(reply) => {
            let code = exit_code_of(reply.status);
            (super::forward::render_client_output(&reply, false), code)
        }
        Err(ClientError::Unreachable) => (
            "JasonShell is already running but its control pipe is unreachable; not starting a second shell."
                .to_string(),
            EXIT_UNREACHABLE,
        ),
        Err(ClientError::Timeout) => (
            "JasonShell is already running but did not answer in time.".to_string(),
            EXIT_ERROR,
        ),
        Err(ClientError::TooLarge) => (
            "forwarded arguments are too large".to_string(),
            EXIT_REJECTED,
        ),
        Err(ClientError::Protocol(message)) => (
            format!(
                "forwarding to the running JasonShell failed: {}",
                sanitize_message(&message)
            ),
            EXIT_ERROR,
        ),
    }
}

fn exit_code_of(status: ReplyStatus) -> i32 {
    match status {
        ReplyStatus::Accepted => EXIT_ACCEPTED,
        ReplyStatus::Rejected => EXIT_REJECTED,
        ReplyStatus::Error | ReplyStatus::Exiting => EXIT_ERROR,
    }
}

/// `client_outcome` with `--json` presentation: client-side only, the exit code never depends on it. A failure
/// that never produced a server reply is rendered through the same one-line envelope.
pub fn client_outcome_for(result: Result<Reply, ClientError>, json: bool) -> (String, i32) {
    if !json {
        return client_outcome(result);
    }
    match result {
        Ok(reply) => {
            let code = exit_code_of(reply.status);
            (super::forward::render_client_output(&reply, true), code)
        }
        Err(error) => {
            let (message, code) = client_outcome(Err(error));
            let (status, label) = match code {
                EXIT_REJECTED => (ReplyStatus::Rejected, "invalidArguments"),
                EXIT_UNREACHABLE => (ReplyStatus::Error, "unreachable"),
                _ => (ReplyStatus::Error, "failed"),
            };
            let reply = Reply::new(status, message).with_code(label);
            (super::forward::render_client_output(&reply, true), code)
        }
    }
}

// --------------------------------------------------------- process wiring

static INSTANCE_MUTEX: OnceLock<OwnedHandle> = OnceLock::new();
static PENDING_PIPE: Mutex<Option<(OwnedHandle, String)>> = Mutex::new(None);
static SERVER: Mutex<Option<PipeServer>> = Mutex::new(None);
static FORWARDING_LIVE: AtomicU8 = AtomicU8::new(0);

/// `"wired"` while the pipe server is accepting forwarded argv, else `"unavailable"`.
pub fn forwarding_status() -> &'static str {
    if FORWARDING_LIVE.load(Ordering::Acquire) == 1 {
        "wired"
    } else {
        "unavailable"
    }
}

pub enum Entry {
    /// Continue as the shell.
    Primary,
    /// Exit the process with this code (a forwarding client or help request).
    Exit(i32),
}

/// First thing `main` does after helper dispatch and before any shell mutation.
pub fn enter(args: &[String]) -> Entry {
    if args.len() == 1 && matches!(args[0].as_str(), "--help" | "-h") {
        print_to_console(super::forward::HELP_TEXT);
        return Entry::Exit(0);
    }
    // The watchdog compares this against the marker owner to defeat PID reuse.
    if let Some(start) = win::current_process_creation_time() {
        super::marker::note_owner_start(start);
    }
    #[cfg(debug_assertions)]
    if std::env::var_os("JASONSHELL_ALLOW_MULTIPLE_INSTANCES").is_some_and(|value| value == "1") {
        eprintln!("JASONSHELL_ALLOW_MULTIPLE_INSTANCES=1: single-instance enforcement disabled");
        return Entry::Primary;
    }
    let (Some(names), Some(sid)) = (names_for_current(), win::current_user_sid_string()) else {
        eprintln!("warning: could not derive the single-instance names; running unguarded");
        return Entry::Primary;
    };
    let sddl = instance_mutex_sddl(&sid);
    match acquire_mutex_with_sddl(&names.mutex, Some(&sddl)) {
        Ok(Acquire::First(handle)) => become_primary(handle, &names, &sid),
        Ok(Acquire::AlreadyRunning) => forward_or_take_over(args, &names, &sid, &sddl),
        Err(error) => {
            let policy = mutex_failure_policy(&error, || {
                connect_client(&names.pipe, Duration::from_millis(250)).is_ok()
            });
            match policy {
                MutexFailure::AlreadyRunning => forward_or_take_over(args, &names, &sid, &sddl),
                MutexFailure::FailClosed => {
                    print_to_console(&format!(
                        "JasonShell could not verify that no other instance is running ({error}); not starting a second shell."
                    ));
                    Entry::Exit(EXIT_UNREACHABLE)
                }
            }
        }
    }
}

/// DACL for the instance mutex: the current user only (same object for an
/// elevated and a non-elevated launch of that user).
pub fn instance_mutex_sddl(sid: &str) -> String {
    format!("D:(A;;GA;;;{sid})")
}

fn become_primary(handle: OwnedHandle, names: &InstanceNames, sid: &str) -> Entry {
    let _ = INSTANCE_MUTEX.set(handle);
    // Claim the pipe name now so nothing can squat it before the server thread
    // starts once the app handle exists.
    match create_pipe_instance(&names.pipe, sid) {
        Ok(pipe) => {
            if let Ok(mut pending) = PENDING_PIPE.lock() {
                *pending = Some((pipe, names.pipe.clone()));
            }
        }
        Err(error) => eprintln!("warning: argv forwarding pipe unavailable: {error}"),
    }
    Entry::Primary
}

/// Forwards argv to the running instance. When that instance is exiting or its
/// pipe is not (yet/any more) reachable, waits a bounded time for the instance
/// mutex to free up and becomes the primary instead of failing the relaunch.
fn forward_or_take_over(args: &[String], names: &InstanceNames, sid: &str, sddl: &str) -> Entry {
    match forward_or_take_over_core(args, names, sddl, TakeoverConfig::default()) {
        TakeoverResult::Primary(handle) => become_primary(handle, names, sid),
        TakeoverResult::Done(result) => {
            let (message, code) = client_outcome_for(result, super::forward::wants_json(args));
            print_to_console(&message);
            Entry::Exit(code)
        }
    }
}

/// Time budget of one relaunch. The whole attempt (first forward, retries and
/// mutex polling) stays inside `budget` plus one short retry connect: a relaunch
/// never hangs, and past the deadline it exits instead of starting a shell.
#[derive(Clone, Copy, Debug)]
pub struct TakeoverConfig {
    pub budget: Duration,
    pub pause: Duration,
    /// Connect timeout of the first forward (a just-started primary may not have
    /// its server up yet); capped by `budget`.
    pub first_connect: Duration,
    /// Connect timeout of every later forward (the pipe is either there or not).
    pub retry_connect: Duration,
}

impl Default for TakeoverConfig {
    fn default() -> Self {
        Self {
            budget: Duration::from_secs(5),
            pause: Duration::from_millis(100),
            first_connect: CLIENT_CONNECT_TIMEOUT,
            retry_connect: Duration::from_millis(200),
        }
    }
}

pub enum TakeoverResult {
    /// The previous instance is gone and this process now holds the mutex.
    Primary(OwnedHandle),
    Done(Result<Reply, ClientError>),
}

/// Whether a forward outcome means "the instance is going away or broken": exit
/// accepted, no pipe, or a protocol failure from a primary that is dying (its
/// pipe closing mid-exchange).
fn takeover_is_retryable(result: &Result<Reply, ClientError>) -> bool {
    match result {
        Ok(reply) => reply.status == ReplyStatus::Exiting,
        Err(ClientError::Unreachable) | Err(ClientError::Protocol(_)) => true,
        Err(ClientError::Timeout) | Err(ClientError::TooLarge) => false,
    }
}

pub fn forward_or_take_over_core(
    args: &[String],
    names: &InstanceNames,
    sddl: &str,
    config: TakeoverConfig,
) -> TakeoverResult {
    let started = Instant::now();
    let deadline = started + config.budget;
    let mut first = true;
    loop {
        let connect_timeout = if first {
            config.first_connect.min(config.budget)
        } else {
            config.retry_connect
        };
        first = false;
        let result = forward(
            &names.pipe,
            args,
            ClientConfig {
                connect_timeout,
                io_timeout: IO_TIMEOUT.min(config.budget.max(Duration::from_millis(200))),
            },
        );
        if !takeover_is_retryable(&result) {
            return TakeoverResult::Done(result);
        }
        if let Ok(Acquire::First(handle)) = acquire_mutex_with_sddl(&names.mutex, Some(sddl)) {
            // Only while still inside the budget: past it, the user has been
            // told "failed" and a late shell start would surprise them.
            if Instant::now() < deadline {
                return TakeoverResult::Primary(handle);
            }
            drop(handle);
            return TakeoverResult::Done(result);
        }
        if Instant::now() >= deadline {
            return TakeoverResult::Done(match result {
                Ok(_) => Ok(Reply::new(
                    ReplyStatus::Exiting,
                    "JasonShell is exiting; try again in a moment.",
                )),
                other => other,
            });
        }
        std::thread::sleep(config.pause);
    }
}

/// Starts the forwarding server once the app handle exists.
pub fn start_server(handler: Arc<ClientHandler>) {
    let Some((pipe, _name)) = PENDING_PIPE
        .lock()
        .ok()
        .and_then(|mut pending| pending.take())
    else {
        return;
    };
    match PipeServer::start_with_client_info(pipe, handler, ServerConfig::default()) {
        Ok(server) => {
            if let Ok(mut slot) = SERVER.lock() {
                *slot = Some(server);
                FORWARDING_LIVE.store(1, Ordering::Release);
            }
        }
        Err(error) => eprintln!("warning: could not start the forwarding server: {error}"),
    }
}

/// Prints to the attached console even though the binary is a GUI-subsystem
/// executable: a redirected stdout is used as is; otherwise attach to the
/// parent console and write to `CONOUT$`.
pub fn print_to_console(text: &str) {
    use std::io::Write;
    use windows::Win32::System::Console::{
        AttachConsole, GetStdHandle, ATTACH_PARENT_PROCESS, STD_OUTPUT_HANDLE,
    };

    // SAFETY: plain handle query.
    let std_handle = unsafe { GetStdHandle(STD_OUTPUT_HANDLE) };
    if matches!(std_handle, Ok(handle) if !handle.is_invalid() && !handle.0.is_null()) {
        let mut out = std::io::stdout().lock();
        let _ = writeln!(out, "{text}");
        let _ = out.flush();
        return;
    }
    // SAFETY: attaching to the parent's console has no memory-safety contract.
    if unsafe { AttachConsole(ATTACH_PARENT_PROCESS) }.is_ok() {
        if let Ok(mut console) = std::fs::OpenOptions::new().write(true).open("CONOUT$") {
            let _ = writeln!(console, "{text}");
        }
    }
}

#[cfg(test)]
#[path = "single_instance_tests.rs"]
mod tests;
