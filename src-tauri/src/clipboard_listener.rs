//! The clipboard-format listener behind clipboard history (Windows only, only while the setting is on).
//!
//! It owns its own message-only window on its own thread: the shell lifecycle window gates lock and exit
//! and must never wait on `OpenClipboard`. `WM_CLIPBOARDUPDATE` only arms a debounce timer; when the
//! clipboard has settled and none of our own writes is in flight, it opens the clipboard once, reads the
//! sequence number, owner, format names and text while holding it (so they describe the same content),
//! closes it, hands the observation to [`crate::clipboard_history::offer`] and forgets it. Nothing is
//! logged: the text never leaves memory.
//!
//! Residual risk, stated plainly: reading a delayed-rendered format asks its owner to render it, which
//! can block this thread until the owner answers. A window that is hung is skipped, and the wait never
//! touches the UI thread or the exit budget (`stop` is bounded); it can only delay a capture.

use crate::clipboard_history::{
    blocks_text_read, is_hard_exclusion_format, is_permission_format, offer_readiness,
    own_writes_in_flight, ClipboardObservation, ObservedFormat, OfferReadiness, CAPTURE_DEBOUNCE,
    MAX_ENTRY_BYTES, OWN_WRITE_RECHECK,
};
use std::cell::Cell;
use std::sync::mpsc;
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HANDLE, HGLOBAL, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::DataExchange::{
    AddClipboardFormatListener, CloseClipboard, EnumClipboardFormats, GetClipboardData,
    GetClipboardFormatNameW, GetClipboardOwner, GetClipboardSequenceNumber, OpenClipboard,
    RemoveClipboardFormatListener,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
    GetWindowThreadProcessId, IsHungAppWindow, KillTimer, PostMessageW, PostQuitMessage,
    RegisterClassW, SetTimer, TranslateMessage, HWND_MESSAGE, MSG, WINDOW_EX_STYLE, WINDOW_STYLE,
    WM_CLIPBOARDUPDATE, WM_CLOSE, WM_DESTROY, WM_TIMER, WNDCLASSW,
};

/// The debounce timer of the listener window.
const SETTLE_TIMER: usize = 1;
const CF_UNICODETEXT: u32 = 13;

thread_local! {
    /// When the latest clipboard change arrived, on the listener thread: the debounce and the wait for own
    /// writes are measured from it.
    static LAST_CHANGE: Cell<Option<Instant>> = const { Cell::new(None) };
}
const FIRST_REGISTERED_FORMAT: u32 = 0xC000;
const OPEN_RETRIES: u32 = 8;
const OPEN_RETRY_DELAY: Duration = Duration::from_millis(15);
const STOP_WAIT: Duration = Duration::from_millis(750);
/// Anything larger than this many UTF-16 units is never read: the history skips it anyway.
const MAX_READ_UNITS: usize = MAX_ENTRY_BYTES * 2;
const MAX_FORMATS: usize = 128;
const FORMAT_NAME_UNITS: usize = 128;

struct Running {
    hwnd: isize,
    stopped: mpsc::Receiver<()>,
}

static LISTENER: Mutex<Option<Running>> = Mutex::new(None);

fn listener() -> std::sync::MutexGuard<'static, Option<Running>> {
    LISTENER
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Starts the listener thread unless it already runs. A failure leaves history capturing nothing.
pub(crate) fn start() {
    let mut running = listener();
    if running.is_some() || crate::clipboard_history::shutting_down() {
        return;
    }
    let (ready_tx, ready_rx) = mpsc::channel::<Result<isize, ()>>();
    let (stopped_tx, stopped_rx) = mpsc::channel::<()>();
    let spawned = thread::Builder::new()
        .name("jasonshell-clipboard-listener".into())
        .spawn(move || {
            run_message_loop(&ready_tx);
            let _ = stopped_tx.send(());
        });
    if spawned.is_err() {
        return;
    }
    if let Ok(Ok(hwnd)) = ready_rx.recv_timeout(Duration::from_secs(2)) {
        *running = Some(Running {
            hwnd,
            stopped: stopped_rx,
        });
        // Exit may have begun while the thread started: its stop found nothing to stop.
        if crate::clipboard_history::shutting_down() {
            drop(running);
            stop();
        }
    }
}

/// Asks the window to close and waits a short, bounded time for the thread to end.
pub(crate) fn stop() {
    let Some(running) = listener().take() else {
        return;
    };
    // SAFETY: posts to a window of our own listener thread; a window that is already gone fails harmlessly.
    let _ = unsafe {
        PostMessageW(
            Some(HWND(running.hwnd as *mut _)),
            WM_CLOSE,
            WPARAM(0),
            LPARAM(0),
        )
    };
    let _ = running.stopped.recv_timeout(STOP_WAIT);
}

fn run_message_loop(ready: &mpsc::Sender<Result<isize, ()>>) {
    let class_name = w!("JasonShellClipboardListener");
    // SAFETY: standard window-class registration and creation on this thread; every pointer outlives its call.
    let hwnd = unsafe {
        let instance = GetModuleHandleW(PCWSTR::null()).unwrap_or_default();
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance.into(),
            lpszClassName: class_name,
            ..Default::default()
        };
        // A repeat registration (restart after a stop) fails harmlessly: the class already exists.
        RegisterClassW(&class);
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class_name,
            w!(""),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            Some(instance.into()),
            None,
        )
    };
    let Ok(hwnd) = hwnd else {
        let _ = ready.send(Err(()));
        return;
    };
    // SAFETY: `hwnd` is the window created above, owned by this thread.
    if unsafe { AddClipboardFormatListener(hwnd) }.is_err() {
        let _ = unsafe { DestroyWindow(hwnd) };
        let _ = ready.send(Err(()));
        return;
    }
    let _ = ready.send(Ok(hwnd.0 as isize));
    let mut message = MSG::default();
    // SAFETY: the standard message loop; it ends when WM_DESTROY posts WM_QUIT.
    while unsafe { GetMessageW(&mut message, None, 0, 0) }.as_bool() {
        unsafe {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_CLIPBOARDUPDATE => {
            // Nothing is read now: a repeated change re-arms the timer, so a burst of formats from one copy
            // (or our own write still publishing) is read once, after it settled.
            LAST_CHANGE.with(|last| last.set(Some(Instant::now())));
            arm_timer(hwnd, CAPTURE_DEBOUNCE);
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == SETTLE_TIMER => {
            // SAFETY: stops this window's own timer.
            let _ = unsafe { KillTimer(Some(hwnd), SETTLE_TIMER) };
            let waited = LAST_CHANGE
                .with(Cell::get)
                .map_or(Duration::ZERO, |changed| changed.elapsed());
            match offer_readiness(own_writes_in_flight(), waited) {
                OfferReadiness::Ready => {
                    if let Some(observation) = read_observation(hwnd) {
                        crate::clipboard_history::offer(&observation);
                    }
                }
                OfferReadiness::WaitForOwnWrite => arm_timer(hwnd, OWN_WRITE_RECHECK),
                OfferReadiness::GiveUp => {}
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            // SAFETY: destroys this thread's own window.
            let _ = unsafe { DestroyWindow(hwnd) };
            LRESULT(0)
        }
        WM_DESTROY => {
            // SAFETY: the listener was added for this window; quitting ends the loop.
            unsafe {
                let _ = KillTimer(Some(hwnd), SETTLE_TIMER);
                let _ = RemoveClipboardFormatListener(hwnd);
                PostQuitMessage(0);
            }
            LRESULT(0)
        }
        // SAFETY: the default procedure for messages this window does not handle.
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

struct OpenedClipboard;

impl OpenedClipboard {
    fn open(owner: HWND) -> Option<Self> {
        for attempt in 0..OPEN_RETRIES {
            // SAFETY: opens the clipboard for this window; paired with the close in `Drop`.
            if unsafe { OpenClipboard(Some(owner)) }.is_ok() {
                return Some(Self);
            }
            if attempt + 1 < OPEN_RETRIES {
                thread::sleep(OPEN_RETRY_DELAY);
            }
        }
        None
    }
}

impl Drop for OpenedClipboard {
    fn drop(&mut self) {
        // SAFETY: closes the clipboard this guard opened.
        let _ = unsafe { CloseClipboard() };
    }
}

fn arm_timer(hwnd: HWND, delay: Duration) {
    let milliseconds = u32::try_from(delay.as_millis()).unwrap_or(u32::MAX);
    // SAFETY: (re)arms this window's own timer; a failure only means this change is not read.
    let _ = unsafe { SetTimer(Some(hwnd), SETTLE_TIMER, milliseconds, None) };
}

/// Whether the window that owns the clipboard belongs to this process, and whether it is not responding.
fn owner_state() -> (bool, bool) {
    // SAFETY: plain queries; an ownerless clipboard reports an error.
    let Ok(owner) = (unsafe { GetClipboardOwner() }) else {
        return (false, false);
    };
    let mut process_id = 0_u32;
    unsafe { GetWindowThreadProcessId(owner, Some(&mut process_id)) };
    if process_id == std::process::id() {
        return (true, false);
    }
    // SAFETY: a plain query; a destroyed window reports false.
    (false, unsafe { IsHungAppWindow(owner) }.as_bool())
}

/// One short hold of the clipboard: sequence, owner, formats and (only when nothing forbids it) the raw
/// text are read together, so they describe the same content; the text is decoded after it is released.
fn read_observation(hwnd: HWND) -> Option<ClipboardObservation> {
    let clipboard = OpenedClipboard::open(hwnd)?;
    // Read while the clipboard is held: nobody can change it between this number and the data below.
    // SAFETY: reads the current sequence number.
    let sequence = unsafe { GetClipboardSequenceNumber() };
    let (owner_is_self, owner_hung) = owner_state();
    if owner_is_self {
        // Our own write: never read it, never keep it.
        return Some(ClipboardObservation {
            sequence,
            text: None,
            formats: Vec::new(),
            owner_is_self,
        });
    }
    if owner_hung {
        // Rendering a format of a hung owner would block; the change is skipped.
        return None;
    }
    let (formats, truncated) = read_formats();
    // A clipboard that opted out (or has more formats than were examined) is not read at all.
    let units = (!blocks_text_read(&formats, truncated))
        .then(read_text_units)
        .flatten();
    drop(clipboard);
    Some(ClipboardObservation {
        sequence,
        text: units.map(|units| String::from_utf16_lossy(&units)),
        formats,
        owner_is_self,
    })
}

/// The registered format names and permission DWORDs, and whether more formats remained than were
/// examined. Enumeration stops at the first hard marker: nothing past it can allow capture.
fn read_formats() -> (Vec<ObservedFormat>, bool) {
    let mut formats = Vec::new();
    let mut format = 0_u32;
    for _ in 0..MAX_FORMATS {
        // SAFETY: the clipboard is open on this thread.
        format = unsafe { EnumClipboardFormats(format) };
        if format == 0 {
            return (formats, false);
        }
        if format < FIRST_REGISTERED_FORMAT {
            continue;
        }
        let mut name = [0_u16; FORMAT_NAME_UNITS];
        // SAFETY: the buffer is a fixed array of the stated length.
        let length = unsafe { GetClipboardFormatNameW(format, &mut name) };
        if length <= 0 {
            continue;
        }
        let name = String::from_utf16_lossy(&name[..length as usize]);
        let hard_marker = is_hard_exclusion_format(&name);
        let dword = permission_dword(format, &name);
        formats.push(ObservedFormat { name, dword });
        if hard_marker {
            return (formats, false);
        }
    }
    // SAFETY: the clipboard is open on this thread.
    let more = unsafe { EnumClipboardFormats(format) } != 0;
    (formats, more)
}

fn permission_dword(format: u32, name: &str) -> Option<u32> {
    if !is_permission_format(name) {
        return None;
    }
    // SAFETY: the clipboard is open; the handle stays valid until it closes.
    let handle = unsafe { GetClipboardData(format) }.ok()?;
    let memory = HGLOBAL(handle.0);
    // SAFETY: bounds-checked read of at least four bytes from locked global memory.
    unsafe {
        if GlobalSize(memory) < std::mem::size_of::<u32>() {
            return None;
        }
        let pointer = GlobalLock(memory);
        if pointer.is_null() {
            return None;
        }
        let value = std::ptr::read_unaligned(pointer.cast::<u32>());
        let _ = GlobalUnlock(memory);
        Some(value)
    }
}

/// The UTF-16 units of the text up to its terminator, copied out of the clipboard's memory.
fn read_text_units() -> Option<Vec<u16>> {
    // SAFETY: the clipboard is open.
    let handle: HANDLE = unsafe { GetClipboardData(CF_UNICODETEXT) }.ok()?;
    let memory = HGLOBAL(handle.0);
    // SAFETY: the size is checked before the read and the locked memory is unlocked on every path.
    unsafe {
        let units = GlobalSize(memory) / std::mem::size_of::<u16>();
        if units == 0 || units > MAX_READ_UNITS {
            return None;
        }
        let pointer = GlobalLock(memory).cast::<u16>();
        if pointer.is_null() {
            return None;
        }
        let slice = std::slice::from_raw_parts(pointer, units);
        let length = slice.iter().position(|unit| *unit == 0).unwrap_or(units);
        let copy = slice[..length].to_vec();
        let _ = GlobalUnlock(memory);
        Some(copy)
    }
}
