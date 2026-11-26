//! Security lane C (WIN-33 + SEC-13): dictation paste-back clipboard hygiene.
//!
//! These tests are written against seams that do not exist yet (see the acceptance document). The fixer
//! wires them by adding to `main.rs`:
//!
//! ```ignore
//! #[cfg(test)]
//! mod speech_paste_back_sec_tests;
//! ```
//!
//! Real clipboard tests are serialized by `CLIPBOARD_LOCK`, use a hidden message-only window as the raw
//! clipboard owner and put the developer's clipboard back afterwards.
#![cfg(target_os = "windows")]

use crate::speech_clipboard::{
    fits_snapshot_cap, paste_with_restore, restore_allowed, snapshot_includes_format,
    write_unicode_text, ClipboardFailure, PasteRestore, MAX_SNAPSHOT_BYTES,
};
use crate::speech_target::{
    integrity_blocks_paste, modifier_release_plan, process_integrity_rid, HeldModifiers,
    ModifierPlan, SpeechPasteFailure, MODIFIER_RELEASE_MAX_WAIT,
};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HANDLE, HGLOBAL, HWND};
use windows::Win32::System::DataExchange::{
    CloseClipboard, CountClipboardFormats, EmptyClipboard, EnumClipboardFormats, GetClipboardData,
    GetClipboardFormatNameW, GetClipboardSequenceNumber, OpenClipboard, RegisterClipboardFormatW,
    SetClipboardData,
};
use windows::Win32::System::Memory::{
    GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, HWND_MESSAGE, WINDOW_EX_STYLE, WINDOW_STYLE,
};

const CF_UNICODETEXT: u32 = 13;
const EXCLUDE_MONITOR: &str = "ExcludeClipboardContentFromMonitorProcessing";
const CAN_INCLUDE_HISTORY: &str = "CanIncludeInClipboardHistory";
const CAN_UPLOAD_CLOUD: &str = "CanUploadToCloudClipboard";
const BLOB_FORMAT: &str = "JasonShellSecLaneCBlob";

static CLIPBOARD_LOCK: Mutex<()> = Mutex::new(());

/// Cross-process guard: other `cargo test` processes on the same desktop (snipping/stack-popup clipboard
/// tests, other lanes) share the one global clipboard. Every real-clipboard test holds this named mutex
/// (and `CLIPBOARD_LOCK`) for its whole run. Other crate test files that touch the real clipboard are
/// reported rather than modified: they live in the snipping helper process and `tests/` binaries.
struct CrossProcessLock(Option<windows::Win32::Foundation::HANDLE>);

impl CrossProcessLock {
    fn acquire() -> Self {
        use windows::Win32::System::Threading::{CreateMutexW, WaitForSingleObject};
        let Ok(handle) =
            (unsafe { CreateMutexW(None, false, w!("Local\\JasonShell-clipboard-tests")) })
        else {
            return Self(None);
        };
        // Bounded wait: a stuck holder must not hang the suite forever (abandoned mutexes also return).
        let _ = unsafe { WaitForSingleObject(handle, 120_000) };
        Self(Some(handle))
    }
}

impl Drop for CrossProcessLock {
    fn drop(&mut self) {
        use windows::Win32::Foundation::CloseHandle;
        use windows::Win32::System::Threading::ReleaseMutex;
        if let Some(handle) = self.0.take() {
            unsafe {
                let _ = ReleaseMutex(handle);
                let _ = CloseHandle(handle);
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------------
// Raw clipboard helpers (independent of the production implementation under test)
// ---------------------------------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
struct RawFormat {
    id: u32,
    name: String,
    bytes: Vec<u8>,
}

fn is_handle_format(id: u32) -> bool {
    matches!(id, 2 | 3 | 9 | 14 | 0x80..=0x8E | 0x300..=0x3FF)
}

fn register(name: &str) -> u32 {
    let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe { RegisterClipboardFormatW(PCWSTR(wide.as_ptr())) }
}

fn format_name(id: u32) -> String {
    if id < 0xC000 {
        return format!("#{id}");
    }
    let mut buffer = [0u16; 256];
    let len = unsafe { GetClipboardFormatNameW(id, &mut buffer) };
    String::from_utf16_lossy(&buffer[..len.max(0) as usize])
}

fn utf16_bytes(text: &str) -> Vec<u8> {
    text.encode_utf16()
        .chain(std::iter::once(0))
        .flat_map(u16::to_le_bytes)
        .collect()
}

fn text_of(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .take_while(|unit| *unit != 0)
        .collect();
    String::from_utf16_lossy(&units)
}

struct Fixture {
    // Field order matters: the process-local lock is released before the cross-process one is dropped last.
    _lock: MutexGuard<'static, ()>,
    hwnd: HWND,
    saved: Vec<RawFormat>,
    _process_lock: CrossProcessLock,
}

impl Fixture {
    fn new() -> Self {
        let lock = CLIPBOARD_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let process_lock = CrossProcessLock::acquire();
        let hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                w!("jasonshell-sec-lane-c-clipboard-owner"),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                None,
                None,
            )
        }
        .expect("create hidden message-only window");
        let mut fixture = Self {
            _lock: lock,
            hwnd,
            saved: Vec::new(),
            _process_lock: process_lock,
        };
        fixture.saved = fixture.read_all();
        fixture
    }

    fn open(&self) {
        for _ in 0..100 {
            if unsafe { OpenClipboard(Some(self.hwnd)) }.is_ok() {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("could not open the clipboard");
    }

    /// Reads every HGLOBAL-backed format (GDI handle formats are skipped).
    fn read_all(&self) -> Vec<RawFormat> {
        self.open();
        let mut out = Vec::new();
        let mut id = 0;
        loop {
            id = unsafe { EnumClipboardFormats(id) };
            if id == 0 {
                break;
            }
            if is_handle_format(id) {
                continue;
            }
            let Ok(handle) = (unsafe { GetClipboardData(id) }) else {
                continue;
            };
            let global = HGLOBAL(handle.0);
            let size = unsafe { GlobalSize(global) };
            let pointer = unsafe { GlobalLock(global) }.cast::<u8>();
            if pointer.is_null() {
                continue;
            }
            let bytes = unsafe { std::slice::from_raw_parts(pointer, size) }.to_vec();
            let _ = unsafe { GlobalUnlock(global) };
            out.push(RawFormat {
                id,
                name: format_name(id),
                bytes,
            });
        }
        let _ = unsafe { CloseClipboard() };
        out
    }

    fn set_all(&self, formats: &[(u32, Vec<u8>)]) {
        self.open();
        unsafe { EmptyClipboard() }.expect("empty clipboard");
        for (id, bytes) in formats {
            unsafe {
                let memory = GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1)).expect("alloc");
                let pointer = GlobalLock(memory).cast::<u8>();
                assert!(!pointer.is_null());
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), pointer, bytes.len());
                let _ = GlobalUnlock(memory);
                SetClipboardData(*id, Some(HANDLE(memory.0))).expect("set clipboard data");
            }
        }
        let _ = unsafe { CloseClipboard() };
    }

    /// Sets `formats`, then advertises `delayed` formats with delayed rendering. The owner window is a
    /// STATIC control that never answers WM_RENDERFORMAT, so reading those formats fails.
    fn set_with_unrenderable(&self, formats: &[(u32, Vec<u8>)], delayed: &[u32]) {
        self.set_all(formats);
        self.open();
        for id in delayed {
            // Null handle = delayed rendering. Needs a clipboard owner, which `open` provided.
            // A delayed-render call legitimately returns a NULL handle, which the binding reports as an
            // error carrying a success HRESULT; the format is still advertised.
            let _ = unsafe { SetClipboardData(*id, None) };
        }
        let _ = unsafe { CloseClipboard() };
    }

    fn set_text(&self, text: &str) {
        self.set_all(&[(CF_UNICODETEXT, utf16_bytes(text))]);
    }

    fn clear(&self) {
        self.open();
        unsafe { EmptyClipboard() }.expect("empty clipboard");
        let _ = unsafe { CloseClipboard() };
    }

    fn format_count(&self) -> i32 {
        self.open();
        let count = unsafe { CountClipboardFormats() };
        let _ = unsafe { CloseClipboard() };
        count
    }
}

impl Drop for Fixture {
    /// Best effort and never panics (a panic here during unwinding aborts the test process with
    /// 0xc0000409): if the clipboard cannot be reopened the developer's clipboard is simply left as is.
    fn drop(&mut self) {
        let mut opened = false;
        for _ in 0..50 {
            if unsafe { OpenClipboard(Some(self.hwnd)) }.is_ok() {
                opened = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        if opened {
            let _ = unsafe { EmptyClipboard() };
            for format in &self.saved {
                unsafe {
                    let Ok(memory) = GlobalAlloc(GMEM_MOVEABLE, format.bytes.len().max(1)) else {
                        continue;
                    };
                    let pointer = GlobalLock(memory).cast::<u8>();
                    if pointer.is_null() {
                        continue;
                    }
                    std::ptr::copy_nonoverlapping(
                        format.bytes.as_ptr(),
                        pointer,
                        format.bytes.len(),
                    );
                    let _ = GlobalUnlock(memory);
                    let _ = SetClipboardData(format.id, Some(HANDLE(memory.0)));
                }
            }
            let _ = unsafe { CloseClipboard() };
        }
        let _ = unsafe { DestroyWindow(self.hwnd) };
    }
}

fn find<'a>(formats: &'a [RawFormat], name: &str) -> Option<&'a RawFormat> {
    formats.iter().find(|format| format.name == name)
}

fn dword_zero(format: &RawFormat) -> bool {
    format.bytes.len() >= 4 && format.bytes[..4] == [0, 0, 0, 0]
}

fn sentinel(label: &str) -> String {
    format!(
        "jasonshell-lane-c-{label}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default()
    )
}

fn unicode_of(formats: &[RawFormat]) -> Option<String> {
    formats
        .iter()
        .find(|format| format.id == CF_UNICODETEXT)
        .map(|format| text_of(&format.bytes))
}

// ---------------------------------------------------------------------------------------------------
// Behaviour 1: paste-back snapshot / exclusion write / conditional restore (real clipboard round trips)
// ---------------------------------------------------------------------------------------------------

#[test]
fn paste_back_writes_transcript_with_history_and_cloud_exclusion_formats() {
    let fixture = Fixture::new();
    fixture.set_text(&sentinel("prior"));
    let transcript = sentinel("transcript");
    let mut seen = None;

    let outcome = paste_with_restore(&transcript, Duration::from_millis(10), || {
        seen = Some(fixture.read_all());
        Ok(())
    })
    .expect("paste-back write");

    assert_eq!(outcome, PasteRestore::Restored);
    let during = seen.expect("deliver ran");
    assert_eq!(unicode_of(&during).as_deref(), Some(transcript.as_str()));
    assert!(
        find(&during, EXCLUDE_MONITOR).is_some(),
        "{EXCLUDE_MONITOR} must be present while the transcript is on the clipboard"
    );
    let include = find(&during, CAN_INCLUDE_HISTORY).expect("CanIncludeInClipboardHistory present");
    assert!(
        dword_zero(include),
        "CanIncludeInClipboardHistory must be DWORD 0"
    );
    let upload = find(&during, CAN_UPLOAD_CLOUD).expect("CanUploadToCloudClipboard present");
    assert!(
        dword_zero(upload),
        "CanUploadToCloudClipboard must be DWORD 0"
    );
}

#[test]
fn paste_back_restores_every_prior_hglobal_format_and_drops_exclusion_formats() {
    let fixture = Fixture::new();
    let prior_text = sentinel("prior-text");
    let blob: Vec<u8> = (0u8..=250).collect();
    fixture.set_all(&[
        (CF_UNICODETEXT, utf16_bytes(&prior_text)),
        (register(BLOB_FORMAT), blob.clone()),
    ]);

    let outcome = paste_with_restore(
        &sentinel("transcript"),
        Duration::from_millis(10),
        || Ok(()),
    )
    .expect("paste-back");

    assert_eq!(outcome, PasteRestore::Restored);
    let after = fixture.read_all();
    assert_eq!(unicode_of(&after).as_deref(), Some(prior_text.as_str()));
    assert_eq!(
        find(&after, BLOB_FORMAT)
            .expect("custom format restored")
            .bytes,
        blob
    );
    assert!(find(&after, EXCLUDE_MONITOR).is_none());
    assert!(find(&after, CAN_INCLUDE_HISTORY).is_none());
    assert!(find(&after, CAN_UPLOAD_CLOUD).is_none());
}

#[test]
fn paste_back_with_empty_prior_clipboard_restores_to_empty() {
    let fixture = Fixture::new();
    fixture.clear();
    assert_eq!(fixture.format_count(), 0, "precondition: clipboard empty");

    let outcome = paste_with_restore(
        &sentinel("transcript"),
        Duration::from_millis(10),
        || Ok(()),
    )
    .expect("paste-back");

    assert_eq!(outcome, PasteRestore::Restored);
    assert_eq!(
        fixture.format_count(),
        0,
        "empty prior clipboard must be restored to empty"
    );
}

#[test]
fn paste_back_does_not_clobber_content_copied_by_user_during_the_delay() {
    let fixture = Fixture::new();
    fixture.set_text(&sentinel("prior"));
    let user_copy = sentinel("user-copy");

    let outcome = paste_with_restore(&sentinel("transcript"), Duration::from_millis(10), || {
        // The user (or another app) copies something while the paste is being delivered.
        fixture.set_text(&user_copy);
        Ok(())
    })
    .expect("paste-back");

    assert_eq!(outcome, PasteRestore::SkippedClipboardChanged);
    assert_eq!(
        unicode_of(&fixture.read_all()).as_deref(),
        Some(user_copy.as_str())
    );
}

#[test]
fn paste_back_restores_only_after_the_bounded_delay() {
    let fixture = Fixture::new();
    fixture.set_text(&sentinel("prior"));
    let transcript = sentinel("transcript");
    let delay = Duration::from_millis(250);
    let mut delivered_at = None;

    let outcome = paste_with_restore(&transcript, delay, || {
        delivered_at = Some(Instant::now());
        Ok(())
    })
    .expect("paste-back");
    let returned_at = Instant::now();

    assert_eq!(outcome, PasteRestore::Restored);
    assert!(
        returned_at.duration_since(delivered_at.expect("delivered")) >= delay,
        "restore must wait the restore delay after delivery so the target can read the clipboard"
    );
    assert!(unicode_of(&fixture.read_all()).as_deref() != Some(transcript.as_str()));
}

#[test]
fn failed_delivery_returns_the_failure_and_leaves_transcript_on_clipboard() {
    let fixture = Fixture::new();
    fixture.set_text(&sentinel("prior"));
    let transcript = sentinel("transcript");

    let result = paste_with_restore(&transcript, Duration::from_millis(10), || {
        Err(ClipboardFailure::PasteInputRejected)
    });

    assert_eq!(result, Err(ClipboardFailure::PasteInputRejected));
    assert_eq!(
        unicode_of(&fixture.read_all()).as_deref(),
        Some(transcript.as_str()),
        "a paste that never happened must leave the transcript for a manual paste"
    );
}

#[test]
fn oversized_prior_clipboard_is_not_snapshotted_so_nothing_is_half_restored() {
    let fixture = Fixture::new();
    fixture.set_all(&[
        (CF_UNICODETEXT, utf16_bytes("prior")),
        (
            register(BLOB_FORMAT),
            vec![7u8; MAX_SNAPSHOT_BYTES + 1024 * 1024],
        ),
    ]);
    let transcript = sentinel("transcript");
    let mut delivered = false;

    let outcome = paste_with_restore(&transcript, Duration::from_millis(10), || {
        delivered = true;
        Ok(())
    })
    .expect("paste-back still delivers");

    assert!(delivered, "an oversized snapshot must not block the paste");
    assert_eq!(outcome, PasteRestore::SkippedSnapshotTooLarge);
    assert_eq!(
        unicode_of(&fixture.read_all()).as_deref(),
        Some(transcript.as_str())
    );
}

// Own-write ledger: both the transcript write and the restore must be skipped by clipboard history.
// The ledger itself is private, so this probes it through `clipboard_history::offer` with history enabled;
// a control observation with an unrelated sequence proves `offer` would have captured the text.

struct HistoryProbe {
    was_enabled: bool,
}

impl HistoryProbe {
    fn begin() -> Self {
        let mut history = crate::clipboard_history::shared();
        let was_enabled = history.is_enabled();
        history.set_enabled(true);
        Self { was_enabled }
    }

    /// True when the history kept the observation.
    fn kept(sequence: u32, text: &str) -> bool {
        let observation = crate::clipboard_history::ClipboardObservation {
            sequence,
            text: Some(text.to_owned()),
            formats: Vec::new(),
            owner_is_self: false,
        };
        let kept = crate::clipboard_history::offer(&observation);
        if kept {
            let mut history = crate::clipboard_history::shared();
            let ids: Vec<String> = history
                .search(text, 4)
                .into_iter()
                .map(|found| found.id)
                .collect();
            for id in ids {
                history.remove(&id);
            }
        }
        kept
    }
}

impl Drop for HistoryProbe {
    fn drop(&mut self) {
        if !self.was_enabled {
            crate::clipboard_history::shared().set_enabled(false);
        }
    }
}

#[test]
fn transcript_write_and_restore_are_both_recorded_in_the_own_write_ledger() {
    let fixture = Fixture::new();
    fixture.set_text(&sentinel("prior"));
    let _probe = HistoryProbe::begin();
    let probe_text = sentinel("ledger-probe");
    let mut write_sequence = 0u32;

    let outcome = paste_with_restore(&sentinel("transcript"), Duration::from_millis(10), || {
        write_sequence = unsafe { GetClipboardSequenceNumber() };
        Ok(())
    })
    .expect("paste-back");
    let restore_sequence = unsafe { GetClipboardSequenceNumber() };

    assert_eq!(outcome, PasteRestore::Restored);
    assert_ne!(
        write_sequence, restore_sequence,
        "restore must advance the sequence"
    );
    assert!(
        HistoryProbe::kept(
            write_sequence.wrapping_add(7919),
            &format!("{probe_text}-control")
        ),
        "control: history must capture an unrelated observation, else this probe proves nothing"
    );
    assert!(
        !HistoryProbe::kept(write_sequence, &format!("{probe_text}-write")),
        "the transcript write sequence must be in the own-write ledger"
    );
    assert!(
        !HistoryProbe::kept(restore_sequence, &format!("{probe_text}-restore")),
        "the restore sequence must be in the own-write ledger"
    );
}

// ---------------------------------------------------------------------------------------------------
// Review follow-ups
// ---------------------------------------------------------------------------------------------------

/// A competing writer: opens the clipboard, holds it ~100 ms, writes `text`, closes. Runs on its own thread
/// with its own owner window, started the moment delivery returns (i.e. inside the restore window).
fn spawn_competing_writer(text: String) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                w!("jasonshell-sec-lane-c-competing-writer"),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                None,
                None,
            )
        }
        .expect("create competing writer window");
        let mut opened = false;
        for _ in 0..200 {
            if unsafe { OpenClipboard(Some(hwnd)) }.is_ok() {
                opened = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(opened, "competing writer could not open the clipboard");
        std::thread::sleep(Duration::from_millis(100));
        unsafe { EmptyClipboard() }.expect("competing empty");
        let bytes = utf16_bytes(&text);
        unsafe {
            let memory = GlobalAlloc(GMEM_MOVEABLE, bytes.len()).expect("alloc");
            let pointer = GlobalLock(memory).cast::<u8>();
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), pointer, bytes.len());
            let _ = GlobalUnlock(memory);
            SetClipboardData(CF_UNICODETEXT, Some(HANDLE(memory.0))).expect("competing set");
        }
        let _ = unsafe { CloseClipboard() };
        let _ = unsafe { DestroyWindow(hwnd) };
    })
}

#[test]
fn copy_landing_while_restore_waits_for_the_clipboard_survives_and_is_not_an_own_write() {
    let fixture = Fixture::new();
    fixture.set_text(&sentinel("prior"));
    let _probe = HistoryProbe::begin();
    let competing = sentinel("competing-copy");
    let mut writer = None;

    let outcome = paste_with_restore(&sentinel("transcript"), Duration::from_millis(10), || {
        writer = Some(spawn_competing_writer(competing.clone()));
        Ok(())
    })
    .expect("paste-back");
    writer
        .expect("writer started")
        .join()
        .expect("writer finished");

    assert_eq!(
        outcome,
        PasteRestore::SkippedClipboardChanged,
        "the sequence must be checked while the clipboard is open, so a copy that lands while restore          waits for the clipboard is detected"
    );
    assert_eq!(
        unicode_of(&fixture.read_all()).as_deref(),
        Some(competing.as_str()),
        "restore must not overwrite the competing copy with the prior snapshot"
    );
    let sequence_now = unsafe { GetClipboardSequenceNumber() };
    assert!(
        HistoryProbe::kept(sequence_now, &format!("{competing}-history")),
        "the competing copy's sequence must NOT be in the own-write ledger (history must be able to capture it)"
    );
}

#[test]
fn private_range_formats_are_excluded_from_the_snapshot() {
    for id in [0x200u32, 0x201, 0x2FF] {
        assert!(
            !snapshot_includes_format(id),
            "CF_PRIVATEFIRST..CF_PRIVATELAST format {id:#x} may carry non-HGLOBAL handles"
        );
    }
    assert!(
        snapshot_includes_format(0xC000),
        "registered formats stay included"
    );
}

#[test]
fn unreadable_advertised_format_means_no_restore_instead_of_a_partial_one() {
    let fixture = Fixture::new();
    let prior_text = sentinel("prior");
    let unrenderable = register("JasonShellSecLaneCUnrenderable");
    fixture.set_with_unrenderable(
        &[(CF_UNICODETEXT, utf16_bytes(&prior_text))],
        &[unrenderable],
    );
    let transcript = sentinel("transcript");
    let mut delivered = false;

    let outcome = paste_with_restore(&transcript, Duration::from_millis(10), || {
        delivered = true;
        Ok(())
    })
    .expect("paste-back still delivers");

    assert!(
        delivered,
        "an unreadable prior clipboard must not block the paste"
    );
    assert_eq!(
        outcome,
        PasteRestore::RestoreFailed,
        "a format that is advertised but cannot be read makes the snapshot unavailable"
    );
    assert_eq!(
        unicode_of(&fixture.read_all()).as_deref(),
        Some(transcript.as_str()),
        "no partial restore: the prior text alone must not replace the transcript"
    );
}

// ---------------------------------------------------------------------------------------------------
// Behaviour 2: copy-only mode is unchanged (regression, should already pass)
// ---------------------------------------------------------------------------------------------------

#[test]
fn copy_only_write_keeps_transcript_without_exclusion_formats() {
    let fixture = Fixture::new();
    fixture.set_text(&sentinel("prior"));
    let transcript = sentinel("copy-only");

    write_unicode_text(&transcript).expect("copy-only write");

    let after = fixture.read_all();
    assert_eq!(unicode_of(&after).as_deref(), Some(transcript.as_str()));
    assert!(find(&after, EXCLUDE_MONITOR).is_none());
    assert!(find(&after, CAN_INCLUDE_HISTORY).is_none());
    assert!(find(&after, CAN_UPLOAD_CLOUD).is_none());
}

// ---------------------------------------------------------------------------------------------------
// Pure seams: snapshot policy, cap, restore decision
// ---------------------------------------------------------------------------------------------------

#[test]
fn snapshot_skips_gdi_handle_and_owner_display_formats_but_keeps_dib_and_text() {
    for skipped in [
        2u32, /*BITMAP*/
        3,    /*METAFILEPICT*/
        9,    /*PALETTE*/
        14,   /*ENHMETAFILE*/
        0x80, 0x81, 0x8E, 0x300, 0x3FF,
    ] {
        assert!(
            !snapshot_includes_format(skipped),
            "format {skipped:#x} must be skipped"
        );
    }
    for kept in [
        1u32, /*TEXT*/
        7,    /*OEMTEXT*/
        8,    /*DIB*/
        13,   /*UNICODETEXT*/
        15,   /*HDROP*/
        16,   /*LOCALE*/
        17,   /*DIBV5*/
        0xC000, 0xC123,
    ] {
        assert!(
            snapshot_includes_format(kept),
            "format {kept:#x} must be kept"
        );
    }
}

#[test]
fn snapshot_cap_is_32_mib_inclusive_and_overflow_safe() {
    assert_eq!(MAX_SNAPSHOT_BYTES, 32 * 1024 * 1024);
    assert!(fits_snapshot_cap(0, MAX_SNAPSHOT_BYTES));
    assert!(fits_snapshot_cap(MAX_SNAPSHOT_BYTES - 10, 10));
    assert!(!fits_snapshot_cap(MAX_SNAPSHOT_BYTES - 10, 11));
    assert!(!fits_snapshot_cap(MAX_SNAPSHOT_BYTES, 1));
    assert!(!fits_snapshot_cap(usize::MAX, usize::MAX));
}

#[test]
fn restore_is_allowed_only_while_sequence_equals_the_one_after_our_write() {
    assert!(restore_allowed(41, 41));
    assert!(!restore_allowed(41, 42));
    assert!(!restore_allowed(41, 40));
    // The sequence counter wraps; equality is the only safe test.
    assert!(restore_allowed(u32::MAX, u32::MAX));
    assert!(!restore_allowed(u32::MAX, 0));
}

// ---------------------------------------------------------------------------------------------------
// Behaviour 3: held hotkey modifiers before Ctrl+V
// ---------------------------------------------------------------------------------------------------

fn held(ctrl: bool, alt: bool, shift: bool, win: bool) -> HeldModifiers {
    HeldModifiers {
        ctrl,
        lalt: alt,
        lshift: shift,
        lwin: win,
        ..HeldModifiers::default()
    }
}

#[test]
fn modifier_wait_budget_is_at_most_750_ms() {
    assert!(MODIFIER_RELEASE_MAX_WAIT <= Duration::from_millis(750));
    assert!(MODIFIER_RELEASE_MAX_WAIT >= Duration::from_millis(100));
}

#[test]
fn nothing_held_proceeds_immediately() {
    assert_eq!(
        modifier_release_plan(HeldModifiers::default(), Duration::ZERO),
        ModifierPlan::Proceed
    );
}

#[test]
fn ctrl_alone_proceeds_because_ctrl_v_already_needs_ctrl() {
    assert_eq!(
        modifier_release_plan(held(true, false, false, false), Duration::ZERO),
        ModifierPlan::Proceed
    );
}

#[test]
fn held_alt_shift_or_win_keeps_waiting_inside_the_budget() {
    for modifiers in [
        held(false, true, false, false),
        held(false, false, true, false),
        held(false, false, false, true),
        held(true, true, true, true),
    ] {
        assert_eq!(
            modifier_release_plan(modifiers, Duration::ZERO),
            ModifierPlan::KeepWaiting
        );
        assert_eq!(
            modifier_release_plan(
                modifiers,
                MODIFIER_RELEASE_MAX_WAIT - Duration::from_millis(1)
            ),
            ModifierPlan::KeepWaiting
        );
    }
}

#[test]
fn modifiers_still_held_after_the_budget_get_explicit_key_ups_for_alt_shift_win_only() {
    assert_eq!(
        modifier_release_plan(held(true, true, true, true), MODIFIER_RELEASE_MAX_WAIT),
        ModifierPlan::ForceKeyUps(held(false, true, true, true))
    );
    assert_eq!(
        modifier_release_plan(
            held(false, true, false, false),
            MODIFIER_RELEASE_MAX_WAIT * 4
        ),
        ModifierPlan::ForceKeyUps(held(false, true, false, false))
    );
}

#[test]
fn released_modifiers_proceed_even_after_a_long_wait() {
    assert_eq!(
        modifier_release_plan(HeldModifiers::default(), MODIFIER_RELEASE_MAX_WAIT * 4),
        ModifierPlan::Proceed
    );
}

// ---------------------------------------------------------------------------------------------------
// Behaviour 4: elevated target (UIPI) -> no paste, distinct outcome
// ---------------------------------------------------------------------------------------------------

const RID_LOW: u32 = 0x1000;
const RID_MEDIUM: u32 = 0x2000;
const RID_HIGH: u32 = 0x3000;
const RID_SYSTEM: u32 = 0x4000;

#[test]
fn higher_integrity_target_blocks_paste_equal_or_lower_does_not() {
    assert!(integrity_blocks_paste(RID_MEDIUM, Some(RID_HIGH)));
    assert!(integrity_blocks_paste(RID_MEDIUM, Some(RID_SYSTEM)));
    assert!(integrity_blocks_paste(RID_LOW, Some(RID_MEDIUM)));
    assert!(!integrity_blocks_paste(RID_MEDIUM, Some(RID_MEDIUM)));
    assert!(!integrity_blocks_paste(RID_HIGH, Some(RID_MEDIUM)));
    assert!(!integrity_blocks_paste(RID_HIGH, Some(RID_HIGH)));
}

#[test]
fn unreadable_target_integrity_fails_safe_to_manual_paste() {
    // OpenProcessToken on a higher-integrity process is denied, so "cannot read" must mean "elevated".
    assert!(integrity_blocks_paste(RID_MEDIUM, None));
    assert!(integrity_blocks_paste(RID_HIGH, None));
}

#[test]
fn real_token_read_of_this_process_yields_a_standard_integrity_rid_that_does_not_block_itself() {
    let own = process_integrity_rid(std::process::id()).expect("read own token integrity level");
    assert!(
        matches!(own, RID_LOW | RID_MEDIUM | RID_HIGH | RID_SYSTEM)
            || (RID_LOW..=RID_SYSTEM).contains(&own),
        "unexpected integrity RID {own:#x}"
    );
    assert!(!integrity_blocks_paste(own, Some(own)));
    assert_eq!(
        process_integrity_rid(std::process::id()),
        Some(own),
        "stable across reads"
    );
}

#[test]
fn real_system_process_is_reported_as_blocking_for_a_non_system_caller() {
    let own = process_integrity_rid(std::process::id()).expect("own integrity");
    if own >= RID_SYSTEM {
        return; // Running as SYSTEM: nothing is higher.
    }
    // PID 4 (System) cannot be opened by a normal process (None) or reports a higher RID.
    assert!(integrity_blocks_paste(own, process_integrity_rid(4)));
}

#[test]
fn elevated_outcome_is_distinct_and_has_an_opaque_code() {
    assert_ne!(
        SpeechPasteFailure::TargetElevated,
        SpeechPasteFailure::TargetUnavailable
    );
    assert_ne!(
        SpeechPasteFailure::TargetElevated,
        SpeechPasteFailure::InputRejected
    );
    assert_eq!(
        ClipboardFailure::PasteTargetElevated.code(),
        "paste-target-elevated"
    );
}
