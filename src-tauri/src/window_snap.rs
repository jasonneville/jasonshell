//! Snap and arrange: pure tiling geometry, eligibility and identity checks, the previous-window slot,
//! and the native executor for one window at a time.
//!
//! Geometry works on the visible rectangle (DWM extended frame bounds) of the window's *current*
//! monitor work area, which already excludes our AppBars. The outer rectangle handed to
//! `SetWindowPos` adds the invisible frame back. The pure half has no Win32 and is unit tested; the
//! native half only gathers facts and applies a plan.

use crate::search::actions::WindowIdentity;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RectPx {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl RectPx {
    pub(crate) fn width(&self) -> i32 {
        saturate(i64::from(self.right) - i64::from(self.left))
    }

    pub(crate) fn height(&self) -> i32 {
        saturate(i64::from(self.bottom) - i64::from(self.top))
    }
}

/// Outer rectangle minus visible rectangle: the invisible resize frame on each side.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FrameInsets {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub(crate) enum SnapAction {
    Left,
    Right,
    Top,
    Bottom,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
    LeftThird,
    CenterThird,
    RightThird,
    LeftTwoThirds,
    RightTwoThirds,
    Maximize,
    Center,
    Restore,
}

impl SnapAction {
    /// Every layout, in the order Settings and `window <action>` list them.
    pub(crate) const ALL: [SnapAction; 16] = [
        SnapAction::Left,
        SnapAction::Right,
        SnapAction::Top,
        SnapAction::Bottom,
        SnapAction::TopLeft,
        SnapAction::TopRight,
        SnapAction::BottomLeft,
        SnapAction::BottomRight,
        SnapAction::LeftThird,
        SnapAction::CenterThird,
        SnapAction::RightThird,
        SnapAction::LeftTwoThirds,
        SnapAction::RightTwoThirds,
        SnapAction::Maximize,
        SnapAction::Center,
        SnapAction::Restore,
    ];

    /// The kebab-case name used by the CLI, custom hotkeys and the voice grammar.
    pub(crate) const fn kebab_name(self) -> &'static str {
        match self {
            SnapAction::Left => "left",
            SnapAction::Right => "right",
            SnapAction::Top => "top",
            SnapAction::Bottom => "bottom",
            SnapAction::TopLeft => "top-left",
            SnapAction::TopRight => "top-right",
            SnapAction::BottomLeft => "bottom-left",
            SnapAction::BottomRight => "bottom-right",
            SnapAction::LeftThird => "left-third",
            SnapAction::CenterThird => "center-third",
            SnapAction::RightThird => "right-third",
            SnapAction::LeftTwoThirds => "left-two-thirds",
            SnapAction::RightTwoThirds => "right-two-thirds",
            SnapAction::Maximize => "maximize",
            SnapAction::Center => "center",
            SnapAction::Restore => "restore",
        }
    }

    pub(crate) fn from_kebab(name: &str) -> Option<SnapAction> {
        Self::ALL
            .into_iter()
            .find(|action| action.kebab_name() == name)
    }

    /// Human label for the Settings target picker.
    pub(crate) const fn label(self) -> &'static str {
        match self {
            SnapAction::Left => "Left half",
            SnapAction::Right => "Right half",
            SnapAction::Top => "Top half",
            SnapAction::Bottom => "Bottom half",
            SnapAction::TopLeft => "Top left quarter",
            SnapAction::TopRight => "Top right quarter",
            SnapAction::BottomLeft => "Bottom left quarter",
            SnapAction::BottomRight => "Bottom right quarter",
            SnapAction::LeftThird => "Left third",
            SnapAction::CenterThird => "Center third",
            SnapAction::RightThird => "Right third",
            SnapAction::LeftTwoThirds => "Left two thirds",
            SnapAction::RightTwoThirds => "Right two thirds",
            SnapAction::Maximize => "Maximize",
            SnapAction::Center => "Center",
            SnapAction::Restore => "Restore",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SnapPlan {
    /// Outer rectangle for `SetWindowPos`, including the invisible frame.
    Move(RectPx),
    Maximize,
    Restore,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SnapError {
    BelowMinimumSize {
        required: (i32, i32),
        available: (i32, i32),
    },
    /// Also: a work area too small to produce a non-empty tile.
    EmptyWorkArea,
}

fn saturate(value: i64) -> i32 {
    value.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

#[derive(Clone, Copy)]
struct Wide {
    left: i64,
    top: i64,
    right: i64,
    bottom: i64,
}

impl Wide {
    fn of(rect: RectPx) -> Self {
        Self {
            left: i64::from(rect.left),
            top: i64::from(rect.top),
            right: i64::from(rect.right),
            bottom: i64::from(rect.bottom),
        }
    }

    fn width(&self) -> i64 {
        self.right - self.left
    }

    fn height(&self) -> i64 {
        self.bottom - self.top
    }

    fn is_empty(&self) -> bool {
        self.width() <= 0 || self.height() <= 0
    }
}

/// The visible tile for `action`. Splits use floor arithmetic from the work-area origin, so an odd
/// remainder lands on the right/bottom tile and neighbouring tiles share no pixel and leave no gap.
fn tile(action: SnapAction, work: Wide) -> Option<Wide> {
    let width = work.width();
    let height = work.height();
    let mid_x = work.left + width / 2;
    let mid_y = work.top + height / 2;
    let third_1 = work.left + width / 3;
    let third_2 = work.left + width * 2 / 3;
    let (left, right) = match action {
        SnapAction::Left | SnapAction::TopLeft | SnapAction::BottomLeft => (work.left, mid_x),
        SnapAction::Right | SnapAction::TopRight | SnapAction::BottomRight => (mid_x, work.right),
        SnapAction::Top | SnapAction::Bottom => (work.left, work.right),
        SnapAction::LeftThird => (work.left, third_1),
        SnapAction::CenterThird => (third_1, third_2),
        SnapAction::RightThird => (third_2, work.right),
        SnapAction::LeftTwoThirds => (work.left, third_2),
        SnapAction::RightTwoThirds => (third_1, work.right),
        SnapAction::Maximize | SnapAction::Center | SnapAction::Restore => return None,
    };
    let (top, bottom) = match action {
        SnapAction::Top | SnapAction::TopLeft | SnapAction::TopRight => (work.top, mid_y),
        SnapAction::Bottom | SnapAction::BottomLeft | SnapAction::BottomRight => {
            (mid_y, work.bottom)
        }
        _ => (work.top, work.bottom),
    };
    Some(Wide {
        left,
        top,
        right,
        bottom,
    })
}

/// `work_area` is `rcWork` of the window's current monitor; `window_outer` its current outer rect;
/// `min_track` the window's minimum OUTER size. A plan below the minimum is refused, never clamped.
pub(crate) fn snap_plan(
    action: SnapAction,
    work_area: RectPx,
    window_outer: RectPx,
    insets: FrameInsets,
    min_track: Option<(i32, i32)>,
) -> Result<SnapPlan, SnapError> {
    match action {
        SnapAction::Maximize => return Ok(SnapPlan::Maximize),
        SnapAction::Restore => return Ok(SnapPlan::Restore),
        _ => {}
    }
    let work = Wide::of(work_area);
    if work.is_empty() {
        return Err(SnapError::EmptyWorkArea);
    }
    let visible = match tile(action, work) {
        Some(visible) => visible,
        None => centered_visible(work, window_outer, insets),
    };
    if visible.is_empty() {
        return Err(SnapError::EmptyWorkArea);
    }
    let outer = RectPx {
        left: saturate(visible.left - i64::from(insets.left)),
        top: saturate(visible.top - i64::from(insets.top)),
        right: saturate(visible.right + i64::from(insets.right)),
        bottom: saturate(visible.bottom + i64::from(insets.bottom)),
    };
    if let Some((min_width, min_height)) = min_track {
        let available = (outer.width(), outer.height());
        if available.0 < min_width || available.1 < min_height {
            return Err(SnapError::BelowMinimumSize {
                required: (min_width, min_height),
                available,
            });
        }
    }
    Ok(SnapPlan::Move(outer))
}

/// Keeps the current visible size (shrunk to the work area when larger), centered with floor.
fn centered_visible(work: Wide, window_outer: RectPx, insets: FrameInsets) -> Wide {
    let outer = Wide::of(window_outer);
    let visible_width = (outer.width() - i64::from(insets.left) - i64::from(insets.right)).max(1);
    let visible_height = (outer.height() - i64::from(insets.top) - i64::from(insets.bottom)).max(1);
    let width = visible_width.min(work.width());
    let height = visible_height.min(work.height());
    let left = work.left + (work.width() - width) / 2;
    let top = work.top + (work.height() - height) / 2;
    Wide {
        left,
        top,
        right: left + width,
        bottom: top + height,
    }
}

/// What the shell can learn about a window without moving it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct WindowFacts {
    pub is_own_process: bool,
    pub is_elevated_above_us: bool,
    pub is_hung: bool,
    pub is_visible: bool,
    pub is_cloaked: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SnapRefusal {
    OwnWindow,
    Elevated,
    Hung,
    NotVisible,
}

impl SnapRefusal {
    pub(crate) fn message(self) -> &'static str {
        match self {
            Self::OwnWindow => "JasonShell does not move its own windows",
            Self::Elevated => "That window runs as administrator, so JasonShell cannot move it",
            Self::Hung => "That window is not responding",
            Self::NotVisible => "That window is hidden and cannot be arranged",
        }
    }
}

/// Precedence: own window, elevated, hung, then not visible (cloaked counts as not visible).
pub(crate) fn check_snap_eligibility(facts: &WindowFacts) -> Result<(), SnapRefusal> {
    if facts.is_own_process {
        Err(SnapRefusal::OwnWindow)
    } else if facts.is_elevated_above_us {
        Err(SnapRefusal::Elevated)
    } else if facts.is_hung {
        Err(SnapRefusal::Hung)
    } else if !facts.is_visible || facts.is_cloaked {
        Err(SnapRefusal::NotVisible)
    } else {
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum IdentityError {
    Gone,
    Changed,
}

/// `None` means the window no longer exists. Any difference in handle, process or process start
/// time is a different window (handles are recycled).
pub(crate) fn revalidate_identity(
    expected: &WindowIdentity,
    current: Option<&WindowIdentity>,
) -> Result<(), IdentityError> {
    match current {
        None => Err(IdentityError::Gone),
        Some(current) if current == expected => Ok(()),
        Some(_) => Err(IdentityError::Changed),
    }
}

/// Whether a live window is the one a search row describes. The row's window handle came from the
/// renderer, so it is only believed when the window's title matches the row's (ignoring case and outer
/// whitespace; a title cut at the read limit matches by prefix) and, when the row names its program,
/// the window's executable is that program (ignoring case and a `\\?\` prefix).
pub(crate) fn window_matches_row(
    row_title: &str,
    row_program: Option<&str>,
    live_title: &str,
    live_title_truncated: bool,
    live_program: &str,
) -> bool {
    let row = row_title.trim().to_lowercase();
    let live = live_title.trim().to_lowercase();
    let title_matches = if live_title_truncated {
        row.starts_with(&live)
    } else {
        row == live
    };
    let program_matches = row_program
        .map(str::trim)
        .filter(|program| !program.is_empty())
        .is_none_or(|program| same_program(program, live_program));
    title_matches && program_matches
}

/// The same executable: equal normalized paths, or (a renderer may hold a short 8.3 or differently
/// spelled path of the same program) equal file names, ignoring case. The title must match as well.
fn same_program(row: &str, live: &str) -> bool {
    let (row, live) = (normalized_program(row), normalized_program(live));
    row == live || row.rsplit('\\').next() == live.rsplit('\\').next()
}

fn normalized_program(path: &str) -> String {
    path.trim()
        .strip_prefix(r"\\?\")
        .unwrap_or(path.trim())
        .replace('/', "\\")
        .to_lowercase()
}

/// How long an external foreground window stays a valid "previous window" after another window (the
/// shell's own bar, for anchored search) took the foreground.
pub(crate) const RECENT_FOREGROUND_MS: u64 = 5_000;

/// Which window counts as the one before the search panel: the live foreground window when it is not the
/// shell's own, else the last external foreground window if it was in front within
/// [`RECENT_FOREGROUND_MS`]. Pure; identity revalidation happens when the window is used.
pub(crate) fn pick_previous_window(
    live_hwnd: isize,
    live_is_external: bool,
    remembered: Option<(isize, u64)>,
) -> Option<isize> {
    if live_is_external && live_hwnd != 0 {
        return Some(live_hwnd);
    }
    remembered
        .filter(|(hwnd, age_ms)| *hwnd != 0 && *age_ms <= RECENT_FOREGROUND_MS)
        .map(|(hwnd, _)| hwnd)
}

#[cfg(test)]
mod previous_window_rule_tests {
    use super::*;

    #[test]
    fn live_external_window_wins_over_the_remembered_one() {
        assert_eq!(pick_previous_window(5, true, Some((9, 10))), Some(5));
    }

    #[test]
    fn own_foreground_falls_back_to_a_recent_external_window() {
        assert_eq!(pick_previous_window(5, false, Some((9, 4_999))), Some(9));
        assert_eq!(
            pick_previous_window(5, false, Some((9, RECENT_FOREGROUND_MS))),
            Some(9)
        );
    }

    #[test]
    fn a_stale_or_missing_remembered_window_yields_nothing() {
        assert_eq!(
            pick_previous_window(5, false, Some((9, RECENT_FOREGROUND_MS + 1))),
            None
        );
        assert_eq!(pick_previous_window(5, false, None), None);
        assert_eq!(pick_previous_window(0, true, None), None);
        assert_eq!(pick_previous_window(5, false, Some((0, 1))), None);
    }
}

/// The window that was in the foreground before the search panel took focus.
#[derive(Debug, Default)]
pub(crate) struct PreviousWindowSlot {
    current: Option<WindowIdentity>,
}

impl PreviousWindowSlot {
    #[cfg(test)]
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Windows of the shell itself are never stored, and a refused capture drops an older target:
    /// a stale window must not survive a newer own-window foreground.
    pub(crate) fn capture(&mut self, identity: WindowIdentity, own_process_id: u32) -> bool {
        if identity.process_id == own_process_id {
            self.current = None;
            return false;
        }
        self.current = Some(identity);
        true
    }

    pub(crate) fn get(&self) -> Option<WindowIdentity> {
        self.current
    }

    pub(crate) fn clear(&mut self) {
        self.current = None;
    }
}

#[cfg(target_os = "windows")]
pub(crate) use native::{
    capture_previous_window, clear_previous_window, execute_snap, execute_window_op,
    note_foreground_window, previous_paste_target, previous_window, snap_foreground_window,
    verified_window_identity, SnapExecError, WindowOp,
};

#[cfg(target_os = "windows")]
mod native {
    use super::{
        check_snap_eligibility, revalidate_identity, snap_plan, FrameInsets, IdentityError,
        PreviousWindowSlot, RectPx, SnapAction, SnapError, SnapPlan, SnapRefusal, WindowFacts,
    };
    use crate::search::actions::WindowIdentity;
    use std::mem::size_of;
    use std::sync::atomic::{AtomicIsize, AtomicU64, Ordering};
    use std::sync::Mutex;
    use std::thread;
    use std::time::Duration;
    use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, RECT, WPARAM};
    use windows::Win32::Graphics::Dwm::{
        DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS,
    };
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    use windows::Win32::Security::{
        GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
    };
    use windows::Win32::System::SystemInformation::GetTickCount64;
    use windows::Win32::System::Threading::{
        GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId,
        IsHungAppWindow, IsIconic, IsWindow, IsWindowVisible, IsZoomed, SendMessageTimeoutW,
        SetWindowPos, ShowWindowAsync, MINMAXINFO, SMTO_ABORTIFHUNG, SWP_ASYNCWINDOWPOS,
        SWP_NOACTIVATE, SWP_NOZORDER, SW_MAXIMIZE, SW_RESTORE, WM_GETMINMAXINFO,
    };

    const MIN_TRACK_TIMEOUT_MS: u32 = 150;
    /// UTF-16 units of title read when a row's window is verified.
    const TITLE_READ_UNITS: usize = 1024;
    const RESTORE_WAIT_STEP: Duration = Duration::from_millis(25);
    const RESTORE_WAIT_STEPS: u32 = 10;

    /// What went wrong while arranging one window, before any message text is chosen.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub(crate) enum SnapExecError {
        Identity(IdentityError),
        Refused(SnapRefusal),
        Plan(SnapError),
        Native(String),
    }

    struct PreviousWindow {
        slot: PreviousWindowSlot,
        paste_target: Option<crate::speech_target::SpeechPasteTarget>,
    }

    static PREVIOUS: Mutex<PreviousWindow> = Mutex::new(PreviousWindow {
        slot: PreviousWindowSlot { current: None },
        paste_target: None,
    });

    fn previous() -> std::sync::MutexGuard<'static, PreviousWindow> {
        PREVIOUS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn hwnd_of(raw: isize) -> HWND {
        HWND(raw as *mut _)
    }

    /// Process id and start time of the window's owner, with the window handle: the identity that
    /// survives handle recycling.
    fn window_identity(hwnd: isize) -> Option<WindowIdentity> {
        let handle = hwnd_of(hwnd);
        // SAFETY: a plain query; a stale handle reports false.
        if hwnd == 0 || !unsafe { IsWindow(Some(handle)).as_bool() } {
            return None;
        }
        let identity = crate::task_windows::task_window_identity(&hwnd.to_string()).ok()?;
        Some(WindowIdentity {
            hwnd,
            process_id: identity.process_id,
            creation_time: identity.creation_time,
        })
    }

    /// The window's title and whether it filled the buffer. `GetWindowTextW` reads the title of a window
    /// owned by another process directly and sends it no message, so a hung window cannot stall it.
    fn live_window_title(hwnd: HWND) -> Option<(String, bool)> {
        let mut buffer = [0_u16; TITLE_READ_UNITS];
        // SAFETY: the buffer is a fixed array of the stated length.
        let copied = unsafe { GetWindowTextW(hwnd, &mut buffer) };
        let copied = usize::try_from(copied).ok()?;
        Some((
            String::from_utf16_lossy(&buffer[..copied]),
            copied >= TITLE_READ_UNITS - 1,
        ))
    }

    /// The identity of `hwnd` only when the live window is what a search row describes: the handle came
    /// from the renderer, so its title and program are checked against the row's. A window that no
    /// longer matches (closed, recycled handle, renamed) yields nothing and the row keeps no window actions.
    /// One process query serves both the identity and the program.
    pub(crate) fn verified_window_identity(
        hwnd: isize,
        row_title: &str,
        row_program: Option<&str>,
    ) -> Option<WindowIdentity> {
        // SAFETY: a plain query; a stale handle reports false.
        if hwnd == 0 || !unsafe { IsWindow(Some(hwnd_of(hwnd))).as_bool() } {
            return None;
        }
        let process = crate::task_windows::task_window_identity(&hwnd.to_string()).ok()?;
        let (title, truncated) = live_window_title(hwnd_of(hwnd))?;
        super::window_matches_row(
            row_title,
            row_program,
            &title,
            truncated,
            &process.canonical_image_path.to_string_lossy(),
        )
        .then_some(WindowIdentity {
            hwnd,
            process_id: process.process_id,
            creation_time: process.creation_time,
        })
    }

    static EXTERNAL_FOREGROUND_HWND: AtomicIsize = AtomicIsize::new(0);
    static EXTERNAL_FOREGROUND_TICK: AtomicU64 = AtomicU64::new(0);

    fn tick_ms() -> u64 {
        // SAFETY: reads the system tick counter.
        unsafe { GetTickCount64() }
    }

    fn window_process_id(hwnd: isize) -> u32 {
        let mut process_id = 0_u32;
        // SAFETY: a plain query; a stale handle leaves the id 0.
        unsafe { GetWindowThreadProcessId(hwnd_of(hwnd), Some(&mut process_id)) };
        process_id
    }

    /// Called from the foreground WinEvent hook: lock-free, no I/O. Windows of the shell itself are not
    /// remembered. Identity is revalidated whenever the window is used.
    pub(crate) fn note_foreground_window(hwnd: isize) {
        if hwnd != 0 && window_process_id(hwnd) != std::process::id() {
            EXTERNAL_FOREGROUND_TICK.store(tick_ms(), Ordering::Release);
            EXTERNAL_FOREGROUND_HWND.store(hwnd, Ordering::Release);
        }
    }

    /// Called before the search panel takes focus. Our own windows (the bars) clear the slot.
    pub(crate) fn capture_previous_window() {
        // SAFETY: plain query of the foreground window.
        let foreground = unsafe { GetForegroundWindow() }.0 as isize;
        let live_is_external =
            foreground != 0 && window_process_id(foreground) != std::process::id();
        let remembered = {
            let hwnd = EXTERNAL_FOREGROUND_HWND.load(Ordering::Acquire);
            let age = tick_ms().saturating_sub(EXTERNAL_FOREGROUND_TICK.load(Ordering::Acquire));
            (hwnd != 0).then_some((hwnd, age))
        };
        let chosen = super::pick_previous_window(foreground, live_is_external, remembered);
        let identity = chosen.and_then(window_identity);
        // The focused control is only known for the live window; a remembered one is paste-less
        // (the action refuses honestly) but can still be arranged.
        let paste_target = (chosen == Some(foreground))
            .then(|| crate::speech_target::capture_speech_paste_target().ok())
            .flatten();
        let mut previous = previous();
        match identity {
            Some(identity) => {
                let kept = previous.slot.capture(identity, std::process::id());
                previous.paste_target = paste_target.filter(|_| kept);
            }
            None => {
                previous.slot.clear();
                previous.paste_target = None;
            }
        }
    }

    pub(crate) fn clear_previous_window() {
        let mut previous = previous();
        previous.slot.clear();
        previous.paste_target = None;
    }

    /// The remembered window if it still exists with the same identity.
    pub(crate) fn previous_window() -> Option<WindowIdentity> {
        let remembered = previous().slot.get()?;
        revalidate_identity(&remembered, window_identity(remembered.hwnd).as_ref())
            .ok()
            .map(|()| remembered)
    }

    /// The speech-style paste target captured with the previous window (identity and focused control).
    pub(crate) fn previous_paste_target() -> Option<crate::speech_target::SpeechPasteTarget> {
        previous().paste_target
    }

    fn own_or_elevated(pid: u32) -> (bool, bool) {
        let own = pid == std::process::id();
        if own {
            return (true, false);
        }
        (false, is_elevated_above_us(pid))
    }

    fn token_is_elevated(process: HANDLE) -> Option<bool> {
        let mut token = HANDLE::default();
        // SAFETY: `token` is a valid out-pointer; the handle is closed below.
        unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) }.ok()?;
        let mut elevation = TOKEN_ELEVATION::default();
        let mut returned = 0_u32;
        // SAFETY: the buffer is a TOKEN_ELEVATION of the stated size.
        let queried = unsafe {
            GetTokenInformation(
                token,
                TokenElevation,
                Some((&mut elevation as *mut TOKEN_ELEVATION).cast()),
                size_of::<TOKEN_ELEVATION>() as u32,
                &mut returned,
            )
        }
        .is_ok();
        // SAFETY: closes the token opened above.
        let _ = unsafe { CloseHandle(token) };
        queried.then_some(elevation.TokenIsElevated != 0)
    }

    /// True when the target runs elevated and we do not. A token that cannot be opened is treated as
    /// elevated: an unreadable process is one we cannot reliably move either.
    fn is_elevated_above_us(pid: u32) -> bool {
        // SAFETY: pseudo-handle of this process.
        if token_is_elevated(unsafe { GetCurrentProcess() }).unwrap_or(false) {
            return false;
        }
        // SAFETY: query-limited handle, closed below.
        let Ok(process) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) })
        else {
            return true;
        };
        let elevated = token_is_elevated(process).unwrap_or(true);
        // SAFETY: closes the handle opened above.
        let _ = unsafe { CloseHandle(process) };
        elevated
    }

    fn cloaked(hwnd: HWND) -> bool {
        let mut cloaked = 0_u32;
        // SAFETY: the out-buffer is a u32 of the stated size.
        unsafe {
            DwmGetWindowAttribute(
                hwnd,
                DWMWA_CLOAKED,
                (&mut cloaked as *mut u32).cast(),
                size_of::<u32>() as u32,
            )
        }
        .is_ok()
            && cloaked != 0
    }

    fn facts(hwnd: HWND, pid: u32) -> WindowFacts {
        let (is_own_process, is_elevated_above_us) = own_or_elevated(pid);
        WindowFacts {
            is_own_process,
            is_elevated_above_us,
            // SAFETY: plain queries on a handle that has just been identity-checked.
            is_hung: unsafe { IsHungAppWindow(hwnd).as_bool() },
            is_visible: unsafe { IsWindowVisible(hwnd).as_bool() },
            is_cloaked: cloaked(hwnd),
        }
    }

    fn rect_of(raw: RECT) -> RectPx {
        RectPx {
            left: raw.left,
            top: raw.top,
            right: raw.right,
            bottom: raw.bottom,
        }
    }

    fn outer_rect(hwnd: HWND) -> Result<RECT, SnapExecError> {
        let mut rect = RECT::default();
        // SAFETY: `rect` is a valid out-pointer.
        unsafe { GetWindowRect(hwnd, &mut rect) }
            .map_err(|_| SnapExecError::Native("The window rectangle could not be read".into()))?;
        Ok(rect)
    }

    fn frame_insets(hwnd: HWND, outer: RECT) -> FrameInsets {
        let mut visible = RECT::default();
        // SAFETY: the out-buffer is a RECT of the stated size.
        let ok = unsafe {
            DwmGetWindowAttribute(
                hwnd,
                DWMWA_EXTENDED_FRAME_BOUNDS,
                (&mut visible as *mut RECT).cast(),
                size_of::<RECT>() as u32,
            )
        }
        .is_ok()
            && visible.right > visible.left
            && visible.bottom > visible.top;
        if !ok {
            return FrameInsets {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
        }
        FrameInsets {
            left: (visible.left - outer.left).max(0),
            top: (visible.top - outer.top).max(0),
            right: (outer.right - visible.right).max(0),
            bottom: (outer.bottom - visible.bottom).max(0),
        }
    }

    /// The window's own minimum outer size, asked with a bounded, hang-aware send. `None` when the
    /// window does not answer.
    fn min_track_size(hwnd: HWND) -> Option<(i32, i32)> {
        let mut info = MINMAXINFO::default();
        let mut result = 0_usize;
        // SAFETY: WM_GETMINMAXINFO is marshaled for foreign windows; `info` outlives the call and the
        // send is bounded and abandoned for a hung window.
        let sent = unsafe {
            SendMessageTimeoutW(
                hwnd,
                WM_GETMINMAXINFO,
                WPARAM(0),
                LPARAM((&mut info as *mut MINMAXINFO) as isize),
                SMTO_ABORTIFHUNG,
                MIN_TRACK_TIMEOUT_MS,
                Some(&mut result),
            )
        };
        (sent.0 != 0 && info.ptMinTrackSize.x > 0 && info.ptMinTrackSize.y > 0)
            .then_some((info.ptMinTrackSize.x, info.ptMinTrackSize.y))
    }

    fn work_area(hwnd: HWND) -> Result<RectPx, SnapExecError> {
        // SAFETY: plain queries; `info` is a valid out-pointer with `cbSize` set.
        let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
            return Err(SnapExecError::Native(
                "The monitor work area could not be read".into(),
            ));
        }
        Ok(rect_of(info.rcWork))
    }

    fn revalidate(hwnd: isize, expected: &WindowIdentity) -> Result<(), SnapExecError> {
        revalidate_identity(expected, window_identity(hwnd).as_ref())
            .map_err(SnapExecError::Identity)
    }

    /// Restores a minimized or maximized window without blocking on it and waits a bounded time for
    /// the state to change. Returns whether anything was restored.
    pub(crate) fn restore_window(hwnd: isize) -> bool {
        let handle = hwnd_of(hwnd);
        // SAFETY: plain queries and an asynchronous show; none can wait on the window.
        let needs = unsafe { IsIconic(handle).as_bool() || IsZoomed(handle).as_bool() };
        if !needs {
            return false;
        }
        let _ = unsafe { ShowWindowAsync(handle, SW_RESTORE) };
        for _ in 0..RESTORE_WAIT_STEPS {
            if !unsafe { IsIconic(handle).as_bool() || IsZoomed(handle).as_bool() } {
                break;
            }
            thread::sleep(RESTORE_WAIT_STEP);
        }
        true
    }

    /// The window operations that are not geometry.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(crate) enum WindowOp {
        Focus,
        Minimize,
        /// One `WM_CLOSE` and nothing else: the app may prompt, and the process is never terminated.
        RequestClose,
    }

    /// Focus, minimize or close one window of the user's session, after revalidating its identity.
    /// Focus works on any window (a hung one gets only non-blocking calls); the others also refuse
    /// our own, elevated, hung and hidden windows with the reason.
    pub(crate) fn execute_window_op(
        expected: &WindowIdentity,
        op: WindowOp,
    ) -> Result<(), SnapExecError> {
        use crate::task_windows::{
            perform_task_window_action, request_close_task_window_with_identity,
            task_window_identity, TaskWindowAction,
        };
        revalidate(expected.hwnd, expected)?;
        let hwnd = expected.hwnd.to_string();
        if op != WindowOp::Focus {
            check_snap_eligibility(&facts(hwnd_of(expected.hwnd), expected.process_id))
                .map_err(SnapExecError::Refused)?;
        }
        let native = |error: String| SnapExecError::Native(error);
        match op {
            WindowOp::Focus => perform_task_window_action(hwnd, TaskWindowAction::Focus),
            WindowOp::Minimize => perform_task_window_action(hwnd, TaskWindowAction::Minimize),
            WindowOp::RequestClose => {
                let identity = task_window_identity(&hwnd).map_err(native)?;
                request_close_task_window_with_identity(hwnd, identity)
            }
        }
        .map_err(native)
    }

    /// Arranges the window that is in the foreground right now (the CLI, user-set hotkey and voice
    /// entry). The identity is read at execution time and every eligibility rule of `execute_snap`
    /// applies, so the shell's own windows, elevated, hung and hidden windows are refused with a reason.
    /// From the CLI the foreground window is normally the terminal that ran the command.
    pub(crate) fn snap_foreground_window(action: SnapAction) -> Result<(), SnapExecError> {
        // SAFETY: a plain query; no foreground window yields a null handle.
        let foreground = unsafe { GetForegroundWindow() };
        let identity = window_identity(foreground.0 as isize)
            .ok_or(SnapExecError::Identity(IdentityError::Gone))?;
        execute_snap(&identity, action)
    }

    /// Arranges one window of the user's session. Runs on a blocking worker: it may wait briefly for a
    /// restore and sends one bounded message. Identity is revalidated first and again before the move.
    pub(crate) fn execute_snap(
        expected: &WindowIdentity,
        action: SnapAction,
    ) -> Result<(), SnapExecError> {
        let target_hwnd = expected.hwnd;
        revalidate(target_hwnd, expected)?;
        let handle = hwnd_of(target_hwnd);
        check_snap_eligibility(&facts(handle, expected.process_id))
            .map_err(SnapExecError::Refused)?;
        match action {
            SnapAction::Restore => {
                restore_window(target_hwnd);
                return Ok(());
            }
            SnapAction::Maximize => {
                // SAFETY: asynchronous show; never waits on the window.
                let _ = unsafe { ShowWindowAsync(handle, SW_MAXIMIZE) };
                return Ok(());
            }
            _ => {}
        }
        restore_window(target_hwnd);
        // The restore may have changed the rectangle and the identity must still hold.
        revalidate(target_hwnd, expected)?;
        let outer = outer_rect(handle)?;
        let insets = frame_insets(handle, outer);
        let work = work_area(handle)?;
        let min_track = min_track_size(handle);
        let plan = snap_plan(action, work, rect_of(outer), insets, min_track)
            .map_err(SnapExecError::Plan)?;
        let SnapPlan::Move(rect) = plan else {
            return Ok(());
        };
        revalidate(target_hwnd, expected)?;
        // SAFETY: ASYNCWINDOWPOS queues the move on the window's own thread, so a window that stops
        // pumping cannot block this worker.
        unsafe {
            SetWindowPos(
                handle,
                None,
                rect.left,
                rect.top,
                rect.width(),
                rect.height(),
                SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
            )
        }
        .map_err(|_| SnapExecError::Native("The window could not be moved".into()))
    }
}
