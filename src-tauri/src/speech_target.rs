//! Foreground-window snapshots for safe dictation paste delivery.

use std::time::Duration;
#[cfg(target_os = "windows")]
use std::time::Instant;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct SpeechPasteTarget {
    #[cfg(target_os = "windows")]
    hwnd: isize,
    #[cfg(target_os = "windows")]
    process_id: u32,
    #[cfg(target_os = "windows")]
    thread_id: u32,
    #[cfg(target_os = "windows")]
    focus_hwnd: isize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SpeechPasteFailure {
    TargetUnavailable,
    TargetChanged,
    FocusDenied,
    InputRejected,
    TargetElevated,
}

/// Longest the paste waits for the dictation hotkey's Alt/Shift/Win keys to be released.
pub(crate) const MODIFIER_RELEASE_MAX_WAIT: Duration = Duration::from_millis(500);

/// Which modifier keys are physically down, per side (Alt, Shift and Win are released only where held).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct HeldModifiers {
    pub ctrl: bool,
    pub lalt: bool,
    pub ralt: bool,
    pub lshift: bool,
    pub rshift: bool,
    pub lwin: bool,
    pub rwin: bool,
}

impl HeldModifiers {
    /// Held Alt/Shift/Win sides, never Ctrl.
    fn without_ctrl(self) -> Self {
        Self {
            ctrl: false,
            ..self
        }
    }
}

/// One keyboard event of the forced modifier release.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct KeyStroke {
    pub vk: u16,
    pub key_up: bool,
    pub extended: bool,
}

/// VK 0xE8 is unassigned. A no-op press between a held Win or Alt and its release stops Windows from
/// treating the lone modifier release as a Start-menu or menu-bar activation.
const VK_MASK_NOOP: u16 = 0xE8;

/// Key-ups for exactly the held Alt/Shift/Win sides (Ctrl is never touched); right Alt and right Win are
/// extended keys; a masking keystroke precedes the first Alt or Win release.
pub(crate) fn modifier_release_inputs(held: HeldModifiers) -> Vec<KeyStroke> {
    let up = |vk: u16, extended: bool| KeyStroke {
        vk,
        key_up: true,
        extended,
    };
    let sides = [
        (held.lalt, up(0xA4, false)),
        (held.ralt, up(0xA5, true)),
        (held.lshift, up(0xA0, false)),
        (held.rshift, up(0xA1, false)),
        (held.lwin, up(0x5B, false)),
        (held.rwin, up(0x5C, true)),
    ];
    let mut strokes = Vec::new();
    if held.lalt || held.ralt || held.lwin || held.rwin {
        for key_up in [false, true] {
            strokes.push(KeyStroke {
                vk: VK_MASK_NOOP,
                key_up,
                extended: false,
            });
        }
    }
    strokes.extend(
        sides
            .into_iter()
            .filter_map(|(down, stroke)| down.then_some(stroke)),
    );
    strokes
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ModifierPlan {
    Proceed,
    KeepWaiting,
    ForceKeyUps(HeldModifiers),
}

/// Ctrl alone is harmless (Ctrl+V needs it); Alt, Shift or Win would turn the paste into another chord.
pub(crate) fn modifier_release_plan(held: HeldModifiers, waited: Duration) -> ModifierPlan {
    let blocking = held.without_ctrl();
    if blocking == HeldModifiers::default() {
        ModifierPlan::Proceed
    } else if waited >= MODIFIER_RELEASE_MAX_WAIT {
        ModifierPlan::ForceKeyUps(blocking)
    } else {
        ModifierPlan::KeepWaiting
    }
}

/// A target with a higher integrity level ignores our injected input (UIPI); an unreadable token counts as higher.
pub(crate) fn integrity_blocks_paste(own_rid: u32, target_rid: Option<u32>) -> bool {
    target_rid.is_none_or(|target| target > own_rid)
}

/// Mandatory-label RID (0x1000 low .. 0x4000 system) of the process token, if it can be read.
#[cfg(target_os = "windows")]
pub(crate) fn process_integrity_rid(pid: u32) -> Option<u32> {
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Security::{
        GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, TokenIntegrityLevel,
        TOKEN_MANDATORY_LABEL, TOKEN_QUERY,
    };
    use windows::Win32::System::Threading::{
        OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    struct Handle(HANDLE);
    impl Drop for Handle {
        fn drop(&mut self) {
            let _ = unsafe { CloseHandle(self.0) };
        }
    }

    let process =
        Handle(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?);
    let mut token = HANDLE::default();
    unsafe { OpenProcessToken(process.0, TOKEN_QUERY, &mut token) }.ok()?;
    let token = Handle(token);
    let mut needed = 0u32;
    let _ = unsafe { GetTokenInformation(token.0, TokenIntegrityLevel, None, 0, &mut needed) };
    if needed == 0 || needed > 4096 {
        return None;
    }
    // u64 elements keep the buffer aligned for TOKEN_MANDATORY_LABEL.
    let mut buffer = vec![0u64; (needed as usize).div_ceil(8)];
    unsafe {
        GetTokenInformation(
            token.0,
            TokenIntegrityLevel,
            Some(buffer.as_mut_ptr().cast()),
            needed,
            &mut needed,
        )
    }
    .ok()?;
    let label = unsafe { &*buffer.as_ptr().cast::<TOKEN_MANDATORY_LABEL>() };
    let sid = label.Label.Sid;
    if sid.0.is_null() {
        return None;
    }
    let count = unsafe { *GetSidSubAuthorityCount(sid) };
    if count == 0 {
        return None;
    }
    Some(unsafe { *GetSidSubAuthority(sid, u32::from(count) - 1) })
}

#[cfg(not(target_os = "windows"))]
pub(crate) fn process_integrity_rid(_pid: u32) -> Option<u32> {
    None
}

/// True when the captured target runs at a higher integrity level than this process (or cannot be read), so a
/// synthetic Ctrl+V would be dropped; the transcript is then left on the clipboard for a manual paste.
pub(crate) fn target_blocks_paste(target: SpeechPasteTarget) -> bool {
    #[cfg(target_os = "windows")]
    {
        match process_integrity_rid(std::process::id()) {
            Some(own) => integrity_blocks_paste(own, process_integrity_rid(target.process_id)),
            None => true,
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = target;
        true
    }
}

#[cfg(target_os = "windows")]
fn held_modifiers() -> HeldModifiers {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, VK_CONTROL, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_RMENU, VK_RSHIFT, VK_RWIN,
    };
    let down = |vk: u16| (unsafe { GetAsyncKeyState(i32::from(vk)) } as u16) & 0x8000 != 0;
    HeldModifiers {
        ctrl: down(VK_CONTROL.0),
        lalt: down(VK_LMENU.0),
        ralt: down(VK_RMENU.0),
        lshift: down(VK_LSHIFT.0),
        rshift: down(VK_RSHIFT.0),
        lwin: down(VK_LWIN.0),
        rwin: down(VK_RWIN.0),
    }
}

#[cfg(target_os = "windows")]
fn send_modifier_key_ups(held: HeldModifiers) {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        MapVirtualKeyW, SendInput, INPUT, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYEVENTF_EXTENDEDKEY,
        KEYEVENTF_KEYUP, MAPVK_VK_TO_VSC, VIRTUAL_KEY,
    };
    let inputs: Vec<INPUT> = modifier_release_inputs(held)
        .into_iter()
        .map(|stroke| {
            let mut flags = KEYBD_EVENT_FLAGS(0);
            if stroke.key_up {
                flags |= KEYEVENTF_KEYUP;
            }
            if stroke.extended {
                flags |= KEYEVENTF_EXTENDEDKEY;
            }
            let mut input: INPUT = unsafe { std::mem::zeroed() };
            input.r#type = INPUT_KEYBOARD;
            input.Anonymous.ki.wVk = VIRTUAL_KEY(stroke.vk);
            input.Anonymous.ki.wScan =
                unsafe { MapVirtualKeyW(u32::from(stroke.vk), MAPVK_VK_TO_VSC) } as u16;
            input.Anonymous.ki.dwFlags = flags;
            input
        })
        .collect();
    if inputs.is_empty() {
        return;
    }
    let sent = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
    if sent as usize != inputs.len() {
        tracing::warn!(
            "speech_paste modifier_key_ups_short sent={} expected={}",
            sent,
            inputs.len()
        );
    }
}

/// Waits (bounded) for the hotkey's Alt/Shift/Win to be released, then force-releases any still held so the
/// following Ctrl+V is not read as a different chord. Never call from the hotkey or hook thread.
pub(crate) fn release_held_modifiers() {
    #[cfg(target_os = "windows")]
    {
        let started = Instant::now();
        loop {
            match modifier_release_plan(held_modifiers(), started.elapsed()) {
                ModifierPlan::Proceed => return,
                ModifierPlan::KeepWaiting => std::thread::sleep(Duration::from_millis(10)),
                ModifierPlan::ForceKeyUps(held) => {
                    send_modifier_key_ups(held);
                    return;
                }
            }
        }
    }
}

#[cfg(target_os = "windows")]
fn target_identity(hwnd: windows::Win32::Foundation::HWND) -> Option<SpeechPasteTarget> {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetGUIThreadInfo, GetWindowThreadProcessId, IsWindow, GUITHREADINFO,
    };

    if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return None;
    }
    let mut process_id = 0;
    let thread_id = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut process_id)) };
    if thread_id == 0 || process_id == 0 {
        return None;
    }
    let mut thread_info = GUITHREADINFO {
        cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    if unsafe { GetGUIThreadInfo(thread_id, &mut thread_info) }.is_err()
        || thread_info.hwndFocus.0.is_null()
    {
        return None;
    }
    Some(SpeechPasteTarget {
        hwnd: hwnd.0 as isize,
        process_id,
        thread_id,
        focus_hwnd: thread_info.hwndFocus.0 as isize,
    })
}

/// Snapshot the current foreground window before a bar button takes focus.
pub(crate) fn capture_speech_paste_target() -> Result<SpeechPasteTarget, SpeechPasteFailure> {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
        return target_identity(unsafe { GetForegroundWindow() })
            .ok_or(SpeechPasteFailure::TargetUnavailable);
    }
    #[cfg(not(target_os = "windows"))]
    Err(SpeechPasteFailure::TargetUnavailable)
}

/// Restore only the captured window and focused control, revalidate both, then emit Ctrl+V.
///
/// A changed or unavailable target fails closed rather than pasting into the
/// current foreground application.
#[cfg(test)]
pub(crate) fn paste_to_captured_target(
    target: SpeechPasteTarget,
) -> Result<(), SpeechPasteFailure> {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
        let hwnd = windows::Win32::Foundation::HWND(target.hwnd as *mut _);
        if target_identity(hwnd) != Some(target)
            || target_identity(unsafe { GetForegroundWindow() }) != Some(target)
        {
            return Err(SpeechPasteFailure::TargetChanged);
        }
    }
    prepare_captured_target(target)?;
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::UI::Input::KeyboardAndMouse::{
            SendInput, INPUT, INPUT_KEYBOARD, KEYEVENTF_KEYUP, VIRTUAL_KEY, VK_CONTROL,
        };
        let mut inputs: [INPUT; 4] = unsafe { std::mem::zeroed() };
        for input in &mut inputs {
            input.r#type = INPUT_KEYBOARD;
        }
        inputs[0].Anonymous.ki.wVk = VK_CONTROL;
        inputs[1].Anonymous.ki.wVk = VIRTUAL_KEY(0x56);
        inputs[2].Anonymous.ki.wVk = VIRTUAL_KEY(0x56);
        inputs[2].Anonymous.ki.dwFlags = KEYEVENTF_KEYUP;
        inputs[3].Anonymous.ki.wVk = VK_CONTROL;
        inputs[3].Anonymous.ki.dwFlags = KEYEVENTF_KEYUP;
        if unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) } != inputs.len() as u32
        {
            return Err(SpeechPasteFailure::InputRejected);
        }
        Ok(())
    }
    #[cfg(not(target_os = "windows"))]
    Err(SpeechPasteFailure::TargetUnavailable)
}

/// Potentially blocking focus restoration happens outside the injection gate.
pub(crate) fn prepare_captured_target(target: SpeechPasteTarget) -> Result<(), SpeechPasteFailure> {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, SetForegroundWindow};
        let hwnd = windows::Win32::Foundation::HWND(target.hwnd as *mut _);
        if target_identity(hwnd) != Some(target) {
            return Err(SpeechPasteFailure::TargetChanged);
        }
        if !unsafe { SetForegroundWindow(hwnd).as_bool() } {
            return Err(SpeechPasteFailure::FocusDenied);
        }
        if target_identity(unsafe { GetForegroundWindow() }) != Some(target) {
            return Err(SpeechPasteFailure::TargetChanged);
        }
        return Ok(());
    }
    #[cfg(not(target_os = "windows"))]
    Err(SpeechPasteFailure::TargetUnavailable)
}

/// Last immediate identity check and SendInput; caller holds shutdown delivery gate.
pub(crate) fn inject_to_prepared_target(
    target: SpeechPasteTarget,
) -> Result<(), SpeechPasteFailure> {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::UI::Input::KeyboardAndMouse::{
            SendInput, INPUT, INPUT_KEYBOARD, KEYEVENTF_KEYUP, VIRTUAL_KEY, VK_CONTROL,
        };
        use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

        let hwnd = windows::Win32::Foundation::HWND(target.hwnd as *mut _);
        if target_identity(hwnd) != Some(target) {
            return Err(SpeechPasteFailure::TargetChanged);
        }
        if target_identity(unsafe { GetForegroundWindow() }) != Some(target) {
            return Err(SpeechPasteFailure::TargetChanged);
        }
        let mut inputs: [INPUT; 4] = unsafe { std::mem::zeroed() };
        for input in &mut inputs {
            input.r#type = INPUT_KEYBOARD;
        }
        inputs[0].Anonymous.ki.wVk = VK_CONTROL;
        inputs[1].Anonymous.ki.wVk = VIRTUAL_KEY(0x56);
        inputs[2].Anonymous.ki.wVk = VIRTUAL_KEY(0x56);
        inputs[2].Anonymous.ki.dwFlags = KEYEVENTF_KEYUP;
        inputs[3].Anonymous.ki.wVk = VK_CONTROL;
        inputs[3].Anonymous.ki.dwFlags = KEYEVENTF_KEYUP;
        if unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) } != inputs.len() as u32
        {
            return Err(SpeechPasteFailure::InputRejected);
        }
        return Ok(());
    }
    #[cfg(not(target_os = "windows"))]
    Err(SpeechPasteFailure::TargetUnavailable)
}
