//! Clipboard history: text only, memory only, off by default.
//!
//! Nothing here is `Serialize`, written to disk, logged or sent over IPC. Full text leaves this module
//! only through [`ClipboardHistory::text`], which the paste and copy actions call by opaque entry id;
//! everything else sees single-line previews. History holds at most [`MAX_ENTRIES`] entries of at most
//! [`MAX_ENTRY_BYTES`] bytes and is cleared when it is switched off, when the session locks and when the
//! shell exits. Clipboards that opt out of history (documented Windows formats) and our own writes
//! (speech, snips, copy actions) are never captured.

use std::collections::VecDeque;
use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;
use tauri::AppHandle;

pub(crate) const MAX_ENTRIES: usize = 25;
pub(crate) const MAX_ENTRY_BYTES: usize = 16 * 1024;
pub(crate) const PREVIEW_CHARS: usize = 120;
const OWN_WRITE_MEMORY: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ClipboardClearReason {
    Disabled,
    SessionLock,
    Exit,
}

struct Entry {
    id: String,
    text: String,
    preview: String,
}

/// A search hit: an opaque id and a single-line preview, never the full text.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct ClipboardMatch {
    pub id: String,
    pub preview: String,
}

impl fmt::Debug for ClipboardMatch {
    /// The preview is a piece of what was copied: it never reaches a log line or an assertion message.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ClipboardMatch")
            .field("id", &self.id)
            .field("preview_chars", &self.preview.chars().count())
            .finish()
    }
}

#[derive(Default)]
pub(crate) struct ClipboardHistory {
    enabled: bool,
    entries: VecDeque<Entry>,
}

impl fmt::Debug for ClipboardHistory {
    /// Counts only: stored text and previews must never reach a log line.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ClipboardHistory")
            .field("enabled", &self.enabled)
            .field("entries", &self.entries.len())
            .finish()
    }
}

static NEXT_ENTRY_ID: AtomicU64 = AtomicU64::new(1);

fn next_entry_id() -> String {
    format!("c-{}", NEXT_ENTRY_ID.fetch_add(1, Ordering::Relaxed))
}

impl ClipboardHistory {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    #[cfg(test)]
    pub(crate) fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// Switching off clears everything immediately; switching on starts empty.
    pub(crate) fn set_enabled(&mut self, enabled: bool) {
        if enabled {
            self.enabled = true;
        } else {
            self.clear(ClipboardClearReason::Disabled);
        }
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns the entry id. `None` when disabled, blank or over the size cap (skipped, never truncated).
    /// An exact repeat moves the existing entry to the front and keeps its id.
    pub(crate) fn record(&mut self, text: String) -> Option<String> {
        if !self.enabled || text.trim().is_empty() || text.len() > MAX_ENTRY_BYTES {
            return None;
        }
        if let Some(index) = self.entries.iter().position(|entry| entry.text == text) {
            let entry = self.entries.remove(index)?;
            let id = entry.id.clone();
            self.entries.push_front(entry);
            return Some(id);
        }
        let entry = Entry {
            id: next_entry_id(),
            preview: preview_of(&text),
            text,
        };
        let id = entry.id.clone();
        self.entries.push_front(entry);
        self.entries.truncate(MAX_ENTRIES);
        Some(id)
    }

    /// Data is dropped for every reason. `Disabled` and `Exit` also stop recording; a session lock only
    /// clears data, the setting stays.
    pub(crate) fn clear(&mut self, reason: ClipboardClearReason) {
        self.entries.clear();
        if matches!(
            reason,
            ClipboardClearReason::Disabled | ClipboardClearReason::Exit
        ) {
            self.enabled = false;
        }
    }

    /// Newest first. An empty query lists everything; otherwise a case-insensitive substring match
    /// over the full text (a match beyond the preview still counts).
    pub(crate) fn search(&self, query: &str, limit: usize) -> Vec<ClipboardMatch> {
        let needle = query.to_lowercase();
        self.entries
            .iter()
            .filter(|entry| needle.is_empty() || entry.text.to_lowercase().contains(&needle))
            .take(limit)
            .map(|entry| ClipboardMatch {
                id: entry.id.clone(),
                preview: entry.preview.clone(),
            })
            .collect()
    }

    /// The full text of one entry, for copy or paste by id.
    pub(crate) fn text(&self, id: &str) -> Option<String> {
        self.entries
            .iter()
            .find(|entry| entry.id == id)
            .map(|entry| entry.text.clone())
    }

    pub(crate) fn remove(&mut self, id: &str) -> bool {
        match self.entries.iter().position(|entry| entry.id == id) {
            Some(index) => {
                self.entries.remove(index);
                true
            }
            None => false,
        }
    }
}

/// Control characters and any whitespace collapse to one space; cut at [`PREVIEW_CHARS`] characters.
fn preview_of(text: &str) -> String {
    let mut collapsed = String::new();
    let mut pending_space = false;
    for character in text.chars() {
        if character.is_control() || character.is_whitespace() {
            pending_space = !collapsed.is_empty();
            continue;
        }
        if pending_space {
            collapsed.push(' ');
            pending_space = false;
        }
        collapsed.push(character);
    }
    let mut chars = collapsed.chars();
    let mut preview: String = chars.by_ref().take(PREVIEW_CHARS).collect();
    if chars.next().is_some() {
        preview.push('…');
    }
    preview
}

/// Registered clipboard formats that mean "do not keep this". These are the documented Windows opt-out
/// formats that password managers and other sensitive sources set. No vendor-specific names are listed:
/// none could be verified against a local source, and an unverified name would only look protective.
pub(crate) const PASSWORD_MANAGER_FORMATS: &[&str] = &[
    "ExcludeClipboardContentFromMonitorProcessing",
    "CanIncludeInClipboardHistory",
    "CanUploadToCloudClipboard",
    "Clipboard Viewer Ignore",
];

/// Formats that carry a DWORD permission: only an explicit non-zero value allows capture.
const PERMISSION_FORMATS: &[&str] = &["CanIncludeInClipboardHistory", "CanUploadToCloudClipboard"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ObservedFormat {
    pub name: String,
    pub dword: Option<u32>,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct ClipboardObservation {
    pub sequence: u32,
    pub text: Option<String>,
    pub formats: Vec<ObservedFormat>,
    pub owner_is_self: bool,
}

impl fmt::Debug for ClipboardObservation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ClipboardObservation")
            .field("sequence", &self.sequence)
            .field("has_text", &self.text.is_some())
            .field("formats", &self.formats.len())
            .field("owner_is_self", &self.owner_is_self)
            .finish()
    }
}

/// The clipboard sequence numbers of our own recent writes (bounded).
#[derive(Debug, Default)]
pub(crate) struct OwnWriteLedger {
    sequences: VecDeque<u32>,
}

impl OwnWriteLedger {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn note_own_write(&mut self, sequence: u32) {
        if self.sequences.len() == OWN_WRITE_MEMORY {
            self.sequences.pop_front();
        }
        self.sequences.push_back(sequence);
    }

    pub(crate) fn is_own(&self, sequence: u32) -> bool {
        self.sequences.contains(&sequence)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SkipReason {
    NoText,
    Empty,
    TooLarge,
    ExcludedFormat,
    OwnWrite,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) enum CaptureDecision {
    Capture(String),
    Skip(SkipReason),
}

impl fmt::Debug for CaptureDecision {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Capture(_) => f.write_str("Capture(..)"),
            Self::Skip(reason) => f.debug_tuple("Skip").field(reason).finish(),
        }
    }
}

fn format_excludes(format: &ObservedFormat) -> bool {
    let listed = |names: &[&str]| {
        names
            .iter()
            .any(|name| name.eq_ignore_ascii_case(&format.name))
    };
    if listed(PERMISSION_FORMATS) {
        return !matches!(format.dword, Some(value) if value != 0);
    }
    listed(PASSWORD_MANAGER_FORMATS)
}

/// Order: own write, excluded format, then text presence, blankness and size.
pub(crate) fn decide_capture(
    observation: &ClipboardObservation,
    ledger: &OwnWriteLedger,
) -> CaptureDecision {
    if observation.owner_is_self || ledger.is_own(observation.sequence) {
        return CaptureDecision::Skip(SkipReason::OwnWrite);
    }
    if observation.formats.iter().any(format_excludes) {
        return CaptureDecision::Skip(SkipReason::ExcludedFormat);
    }
    let Some(text) = observation.text.as_ref() else {
        return CaptureDecision::Skip(SkipReason::NoText);
    };
    if text.trim().is_empty() {
        return CaptureDecision::Skip(SkipReason::Empty);
    }
    if text.len() > MAX_ENTRY_BYTES {
        return CaptureDecision::Skip(SkipReason::TooLarge);
    }
    CaptureDecision::Capture(text.clone())
}

/// Formats whose mere presence forbids reading the clipboard text at all.
const HARD_EXCLUSION_FORMATS: &[&str] = &[
    "ExcludeClipboardContentFromMonitorProcessing",
    "Clipboard Viewer Ignore",
];

/// True when these formats forbid reading the text: a hard marker, a permission format that does not
/// explicitly allow capture, or a clipboard with more formats than the listener enumerates (the rest
/// could carry a marker, so it is treated as excluded). Pure, so the listener's choice is testable.
pub(crate) fn blocks_text_read(formats: &[ObservedFormat], truncated: bool) -> bool {
    truncated || formats.iter().any(format_excludes)
}

/// Whether `name` is a format the listener must read a DWORD for (it decides capture, not the name).
pub(crate) fn is_permission_format(name: &str) -> bool {
    PERMISSION_FORMATS
        .iter()
        .any(|candidate| candidate.eq_ignore_ascii_case(name))
}

/// Whether `name` is a marker that stops the listener before it reads any data at all.
pub(crate) fn is_hard_exclusion_format(name: &str) -> bool {
    HARD_EXCLUSION_FORMATS
        .iter()
        .any(|candidate| candidate.eq_ignore_ascii_case(name))
}

/// How long a clipboard change settles before it is read: a writer that sets several formats, or our own
/// writer that is still publishing, finishes inside this window.
pub(crate) const CAPTURE_DEBOUNCE: Duration = Duration::from_millis(120);
/// How often a debounced read re-checks that none of our own writes is in flight.
pub(crate) const OWN_WRITE_RECHECK: Duration = Duration::from_millis(50);
/// Longest a read waits for an own write; an observation still undecidable after this is dropped.
pub(crate) const MAX_OWN_WRITE_WAIT: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OfferReadiness {
    Ready,
    WaitForOwnWrite,
    /// Own writes never settled in time: the observation might be ours, so it is dropped.
    GiveUp,
}

/// Decides whether a debounced observation may be read now. Never reads while an own write is running.
pub(crate) fn offer_readiness(own_writes_in_flight: usize, waited: Duration) -> OfferReadiness {
    if own_writes_in_flight == 0 {
        OfferReadiness::Ready
    } else if waited >= MAX_OWN_WRITE_WAIT {
        OfferReadiness::GiveUp
    } else {
        OfferReadiness::WaitForOwnWrite
    }
}

/// The clipboard sequence numbers an own write produced: everything after `before` up to and including
/// `after` (a write can bump the counter more than once: set, then flush), newest last, at most the
/// ledger's memory. Counter wrap-around is handled; a counter that moved backwards yields just `after`.
pub(crate) fn own_write_sequences(before: u32, after: u32) -> Vec<u32> {
    let advanced = after.wrapping_sub(before);
    if advanced == 0 || after == 0 {
        return Vec::new();
    }
    if advanced > 1_000_000 {
        return vec![after];
    }
    let count = (advanced as usize).min(OWN_WRITE_MEMORY);
    (0..count)
        .map(|offset| after.wrapping_sub((count - 1 - offset) as u32))
        .collect()
}

static OWN_WRITES_IN_FLIGHT: AtomicUsize = AtomicUsize::new(0);
static SHUTTING_DOWN: AtomicBool = AtomicBool::new(false);
/// Bumped whenever the preview surfaces are purged. A search remembers the value it started under, so rows
/// it builds from history that has since been cleared are recognised as dead.
static PURGE_EPOCH: AtomicU64 = AtomicU64::new(0);

pub(crate) fn purge_epoch() -> u64 {
    PURGE_EPOCH.load(Ordering::SeqCst)
}

/// Whether clipboard rows of a search that started under `epoch` may still be shown or resolved.
pub(crate) fn rows_current(epoch: u64) -> bool {
    !shutting_down() && epoch == purge_epoch()
}

/// How many own clipboard writes are running right now.
pub(crate) fn own_writes_in_flight() -> usize {
    OWN_WRITES_IN_FLIGHT.load(Ordering::SeqCst)
}

/// True once graceful exit began; the listener also checks it before it starts.
pub(crate) fn shutting_down() -> bool {
    SHUTTING_DOWN.load(Ordering::SeqCst)
}

fn current_clipboard_sequence() -> u32 {
    #[cfg(target_os = "windows")]
    {
        // SAFETY: takes no arguments and only reads a counter.
        unsafe { windows::Win32::System::DataExchange::GetClipboardSequenceNumber() }
    }
    #[cfg(not(target_os = "windows"))]
    {
        0
    }
}

/// Held for the whole of an own clipboard write. While any guard lives the listener reads nothing; on
/// drop (also on a panic) the sequence numbers the write produced are noted as ours, and only then is the
/// write marked finished, so a reader that sees "nothing in flight" also sees the ledger entry.
pub(crate) struct OwnWriteGuard {
    sequence_before: u32,
}

impl OwnWriteGuard {
    pub(crate) fn begin() -> Self {
        OWN_WRITES_IN_FLIGHT.fetch_add(1, Ordering::SeqCst);
        Self {
            sequence_before: current_clipboard_sequence(),
        }
    }
}

impl Drop for OwnWriteGuard {
    fn drop(&mut self) {
        let sequences = own_write_sequences(self.sequence_before, current_clipboard_sequence());
        {
            let mut ledger = own_writes();
            for sequence in sequences {
                ledger.note_own_write(sequence);
            }
        }
        OWN_WRITES_IN_FLIGHT.fetch_sub(1, Ordering::SeqCst);
    }
}

static HISTORY: OnceLock<Mutex<ClipboardHistory>> = OnceLock::new();
static OWN_WRITES: OnceLock<Mutex<OwnWriteLedger>> = OnceLock::new();

/// The process-wide history. Hold the guard briefly and never across IO.
pub(crate) fn shared() -> std::sync::MutexGuard<'static, ClipboardHistory> {
    HISTORY
        .get_or_init(|| Mutex::new(ClipboardHistory::new()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn own_writes() -> std::sync::MutexGuard<'static, OwnWriteLedger> {
    OWN_WRITES
        .get_or_init(|| Mutex::new(OwnWriteLedger::new()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Calls the decision with the shared ledger and records a capture. Returns whether anything was kept.
/// An own write that is running right now, or a shell that is exiting, keeps everything out.
pub(crate) fn offer(observation: &ClipboardObservation) -> bool {
    if own_writes_in_flight() > 0 || shutting_down() {
        return false;
    }
    let decision = decide_capture(observation, &own_writes());
    match decision {
        CaptureDecision::Capture(text) => {
            let mut history = shared();
            // Exit may have cleared between the check above and this lock: nothing is kept afterwards.
            !shutting_down() && history.record(text).is_some()
        }
        CaptureDecision::Skip(_) => false,
    }
}

/// Whether a search row id (`clipboard:<entry id>`) still names a live entry of an enabled history. Rows
/// built before a purge fail this, so a search that raced the purge cannot bring previews back.
pub(crate) fn row_is_live(row_id: &str) -> bool {
    let Some(entry_id) = row_id.strip_prefix("clipboard:") else {
        return false;
    };
    !shutting_down() && shared().text(entry_id).is_some()
}

/// Notes one sequence number on the shared ledger (production notes them through [`OwnWriteGuard`]).
#[cfg(test)]
pub(crate) fn note_own_write(sequence: u32) {
    own_writes().note_own_write(sequence);
}

/// Drops every surface that could still show clipboard previews: the resolvable search rows and the
/// panel's stored payload (which also hides the panel when it shows any).
fn clear_surfaces(app: &AppHandle) {
    PURGE_EPOCH.fetch_add(1, Ordering::SeqCst);
    crate::search::actions::clear_registry();
    crate::search_panel::purge_clipboard_rows(app);
}

/// Session lock, disconnect and suspend: the data goes, the setting stays. The previews go with it.
pub(crate) fn clear_on_pause(app: &AppHandle) {
    shared().clear(ClipboardClearReason::SessionLock);
    clear_surfaces(app);
}

/// Applies `search.clipboardHistory`: starts or stops the listener and clears on disable (previews
/// included). Blocking (thread start/stop), so call it off the UI thread. Does nothing once the shell
/// is exiting, so a late settings write cannot start capturing again.
pub(crate) fn apply_setting(app: &AppHandle, enabled: bool) {
    if shutting_down() {
        return;
    }
    if enabled {
        shared().set_enabled(true);
        #[cfg(target_os = "windows")]
        crate::clipboard_listener::start();
    } else {
        // Nothing may be read once the data is gone: clear first, then stop the listener, then clear
        // again for a read that was already in flight.
        shared().set_enabled(false);
        #[cfg(target_os = "windows")]
        crate::clipboard_listener::stop();
        shared().set_enabled(false);
        clear_surfaces(app);
    }
}

static DESIRED: AtomicBool = AtomicBool::new(false);
static WORKER_RUNNING: AtomicBool = AtomicBool::new(false);

/// Asks for `search.clipboardHistory` to take effect. Never blocks the caller (settings commits call this
/// under their write lock): one worker applies the latest request, so quick toggles end in the last
/// state and never overlap.
pub(crate) fn request_setting(app: &AppHandle, enabled: bool) {
    DESIRED.store(enabled, Ordering::SeqCst);
    if WORKER_RUNNING.swap(true, Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    let spawned = std::thread::Builder::new()
        .name("jasonshell-clipboard-setting".into())
        .spawn(move || loop {
            let wanted = DESIRED.load(Ordering::SeqCst);
            apply_setting(&app, wanted);
            WORKER_RUNNING.store(false, Ordering::SeqCst);
            // A request that arrived before the flag cleared saw it set and returned: pick it up here.
            if DESIRED.load(Ordering::SeqCst) == wanted
                || WORKER_RUNNING.swap(true, Ordering::SeqCst)
            {
                break;
            }
        });
    if spawned.is_err() {
        WORKER_RUNNING.store(false, Ordering::SeqCst);
    }
}

/// Graceful exit: from here on `apply_setting`, `offer` and the listener's start do nothing. The data and
/// the search rows and stored previews that came from it are dropped first, then the listener stops (a
/// bounded wait well inside the 3 s exit budget), then anything a read in flight added is dropped too.
pub(crate) fn stop_and_clear(app: &AppHandle) {
    SHUTTING_DOWN.store(true, Ordering::SeqCst);
    PURGE_EPOCH.fetch_add(1, Ordering::SeqCst);
    shared().clear(ClipboardClearReason::Exit);
    crate::search::actions::clear_registry();
    crate::search_panel::drop_clipboard_payload(app);
    #[cfg(target_os = "windows")]
    crate::clipboard_listener::stop();
    shared().clear(ClipboardClearReason::Exit);
}
