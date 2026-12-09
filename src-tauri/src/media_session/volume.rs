//! The media app's own Windows per-app mixer volume (Core Audio sessions on the default render endpoint), matched to
//! the GSMTC source app id by [`super::model::audio_session_matches`]. Every call runs on the media worker, which
//! is an MTA thread. Nothing here logs; there is no polling (the worker re-reads on each snapshot rebuild).

use super::model::{
    audio_session_matches, pick_volume, scalar_to_percent, MediaVolume, VolumeReading,
};
use super::ControlError;
use std::path::Path;
use windows::{
    core::{Interface, PWSTR},
    Win32::{
        Media::Audio::{
            eConsole, eRender, AudioSessionStateActive, IAudioSessionControl2,
            IAudioSessionManager2, IMMDeviceEnumerator, ISimpleAudioVolume, MMDeviceEnumerator,
        },
        System::{
            Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL},
            Threading::{
                OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
                PROCESS_QUERY_LIMITED_INFORMATION,
            },
        },
    },
};

/// One audio session that belongs to the media app.
struct Matched {
    volume: ISimpleAudioVolume,
    active: bool,
}

/// Frees a COM-allocated string and returns its text.
fn take_string(value: windows::core::Result<PWSTR>) -> Option<String> {
    let value = value.ok()?;
    if value.is_null() {
        return None;
    }
    // SAFETY: a non-null, NUL-terminated string allocated by Core Audio, freed exactly once below.
    let text = unsafe { value.to_string() }.ok();
    // SAFETY: the pointer came from `CoTaskMemAlloc` inside Core Audio.
    unsafe { CoTaskMemFree(Some(value.0.cast())) };
    text
}

fn exe_stem(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    // SAFETY: query-only handle, dropped with the process handle wrapper below.
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let mut buffer = vec![0_u16; 1024];
    let mut size = buffer.len() as u32;
    // SAFETY: `buffer` holds `size` UTF-16 units.
    let queried = unsafe {
        QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut size,
        )
    };
    // SAFETY: closes the handle opened above.
    unsafe {
        let _ = windows::Win32::Foundation::CloseHandle(process);
    }
    queried.ok()?;
    let path = String::from_utf16_lossy(&buffer[..size as usize]);
    Path::new(&path)
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
}

fn matched_sessions(aumid: &str) -> Option<Vec<Matched>> {
    // SAFETY: plain COM activation on the worker's MTA thread.
    let enumerator: IMMDeviceEnumerator =
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }.ok()?;
    // SAFETY: as above.
    let device = unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eConsole) }.ok()?;
    // SAFETY: as above.
    let manager: IAudioSessionManager2 = unsafe { device.Activate(CLSCTX_ALL, None) }.ok()?;
    // SAFETY: as above.
    let sessions = unsafe { manager.GetSessionEnumerator() }.ok()?;
    // SAFETY: as above.
    let count = unsafe { sessions.GetCount() }.ok()?;
    let mut matched = Vec::new();
    for index in 0..count {
        // SAFETY: `index` is below the count just read.
        let Ok(control) = (unsafe { sessions.GetSession(index) }) else {
            continue;
        };
        let Ok(control2) = control.cast::<IAudioSessionControl2>() else {
            continue;
        };
        // SAFETY: plain getters on a live session.
        let (instance, stable, pid) = unsafe {
            (
                take_string(control2.GetSessionInstanceIdentifier()),
                take_string(control2.GetSessionIdentifier()),
                control2.GetProcessId().unwrap_or(0),
            )
        };
        let identifiers: Vec<&str> = [instance.as_deref(), stable.as_deref()]
            .into_iter()
            .flatten()
            .collect();
        let stem = if aumid.contains('!') {
            None
        } else {
            exe_stem(pid)
        };
        if !audio_session_matches(aumid, stem.as_deref(), &identifiers) {
            continue;
        }
        let Ok(volume) = control.cast::<ISimpleAudioVolume>() else {
            continue;
        };
        // SAFETY: plain getter.
        let active =
            unsafe { control.GetState() }.is_ok_and(|state| state == AudioSessionStateActive);
        matched.push(Matched { volume, active });
    }
    Some(matched)
}

/// The app's mixer volume: the first active matched session, else the first; `None` without a match.
pub(super) fn read(aumid: &str) -> Option<MediaVolume> {
    let readings: Vec<VolumeReading> = matched_sessions(aumid)?
        .iter()
        .filter_map(|session| {
            // SAFETY: plain getters on a live session volume.
            let (scalar, muted) = unsafe {
                (
                    session.volume.GetMasterVolume().ok()?,
                    session.volume.GetMute().ok()?.as_bool(),
                )
            };
            Some(VolumeReading {
                volume: MediaVolume {
                    percent: scalar_to_percent(scalar),
                    muted,
                },
                active: session.active,
            })
        })
        .collect();
    pick_volume(&readings)
}

/// Sets the volume on every matched session and unmutes them.
pub(super) fn set_volume(aumid: &str, scalar: f32) -> Result<(), ControlError> {
    apply(aumid, |volume| {
        // SAFETY: setters on a live session volume; no event context.
        unsafe {
            volume.SetMasterVolume(scalar, std::ptr::null())?;
            volume.SetMute(false, std::ptr::null())
        }
    })
}

/// Mutes or unmutes every matched session.
pub(super) fn set_mute(aumid: &str, muted: bool) -> Result<(), ControlError> {
    apply(aumid, |volume| {
        // SAFETY: setter on a live session volume; no event context.
        unsafe { volume.SetMute(muted, std::ptr::null()) }
    })
}

fn apply(
    aumid: &str,
    set: impl Fn(&ISimpleAudioVolume) -> windows::core::Result<()>,
) -> Result<(), ControlError> {
    let sessions = matched_sessions(aumid).ok_or(ControlError::Failed)?;
    if sessions.is_empty() {
        return Err(ControlError::Unavailable);
    }
    let mut applied = false;
    for session in &sessions {
        applied |= set(&session.volume).is_ok();
    }
    if applied {
        Ok(())
    } else {
        Err(ControlError::Failed)
    }
}
