//! Windows side of the media feed's visuals: the now-playing thumbnail (decoded with WinRT imaging, bounded in
//! time) and the source app's icon. Failure tolerant: every path ends in `None`, never an error for the feed.
//! Track art and text are never logged or persisted.

use super::art_policy::is_bare_exe_name;
use super::model::ArtPalette;
use super::palette::{extract_palette, fit_within, sample_down};
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};
use windows::{
    core::{Interface, RuntimeType},
    Graphics::Imaging::{
        BitmapAlphaMode, BitmapDecoder, BitmapInterpolationMode, BitmapPixelFormat,
        BitmapTransform, ColorManagementMode, ExifOrientationMode,
    },
    Media::Control::GlobalSystemMediaTransportControlsSessionMediaProperties as Properties,
    Storage::Streams::IRandomAccessStream,
    Win32::{
        Foundation::CloseHandle,
        System::{
            Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
                TH32CS_SNAPPROCESS,
            },
            Threading::{
                OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
                PROCESS_QUERY_LIMITED_INFORMATION,
            },
        },
    },
};
use windows_core::PWSTR;
use windows_future::{AsyncOperationCompletedHandler, IAsyncInfo, IAsyncOperation};

/// Longest edge of the art PNG sent to the renderer.
const ART_EDGE: u32 = 256;
/// Longest edge of the pixel grid the palette is computed from.
const PALETTE_EDGE: u32 = 48;
/// Source images larger than this many pixels are skipped (decode memory bound).
const MAX_SOURCE_PIXELS: u64 = 16 * 1024 * 1024;
/// How long the app icon extraction may take before the app shows without an icon.
const ICON_WAIT: Duration = Duration::from_secs(1);
/// Size of the app icon requested from the shell.
const APP_ICON_EDGE: i32 = 48;

/// Decoded now-playing art: a PNG of at most 256 px and the palette of its pixels.
pub(super) struct Art {
    pub(super) png: Vec<u8>,
    pub(super) palette: Option<ArtPalette>,
}

/// Waits for `operation` until `deadline` (a Completed handler signals a private channel; nothing polls). A late
/// operation is cancelled and yields `None`.
fn wait<T: RuntimeType + 'static>(operation: &IAsyncOperation<T>, deadline: Instant) -> Option<T> {
    let (done, finished) = mpsc::channel();
    operation
        .SetCompleted(&AsyncOperationCompletedHandler::new(move |_, _| {
            let _ = done.send(());
            Ok(())
        }))
        .ok()?;
    let left = deadline.saturating_duration_since(Instant::now());
    if finished.recv_timeout(left).is_err() {
        if let Ok(info) = operation.cast::<IAsyncInfo>() {
            let _ = info.Cancel();
        }
        return None;
    }
    operation.GetResults().ok()
}

/// Reads and decodes the session thumbnail within `budget` in total. `None` when there is none, or on any
/// failure or timeout.
pub(super) fn read_art(properties: &Properties, budget: Duration) -> Option<Art> {
    let deadline = Instant::now() + budget;
    let reference = properties.Thumbnail().ok()?;
    let stream = wait(&reference.OpenReadAsync().ok()?, deadline)?;
    let stream: IRandomAccessStream = stream.cast().ok()?;
    let decoder = wait(&BitmapDecoder::CreateAsync(&stream).ok()?, deadline)?;
    let (width, height) = (decoder.PixelWidth().ok()?, decoder.PixelHeight().ok()?);
    if width == 0 || height == 0 || u64::from(width) * u64::from(height) > MAX_SOURCE_PIXELS {
        return None;
    }
    let (out_w, out_h) = fit_within(width, height, ART_EDGE);
    let transform = BitmapTransform::new().ok()?;
    transform.SetScaledWidth(out_w).ok()?;
    transform.SetScaledHeight(out_h).ok()?;
    transform
        .SetInterpolationMode(BitmapInterpolationMode::Fant)
        .ok()?;
    let provider = wait(
        &decoder
            .GetPixelDataTransformedAsync(
                BitmapPixelFormat::Rgba8,
                BitmapAlphaMode::Straight,
                &transform,
                ExifOrientationMode::IgnoreExifOrientation,
                ColorManagementMode::DoNotColorManage,
            )
            .ok()?,
        deadline,
    )?;
    let pixels = provider.DetachPixelData().ok()?;
    if pixels.len() as u64 != u64::from(out_w) * u64::from(out_h) * 4 {
        return None;
    }
    let png = crate::icon_store::hicon::encode_rgba_png(out_w, out_h, &pixels).ok()?;
    if png.len() > crate::icon_store::MAX_BLOB_BYTES {
        return None;
    }
    let palette = sample_down(&pixels, out_w, out_h, PALETTE_EDGE)
        .and_then(|(small, w, h)| extract_palette(&small, w, h));
    Some(Art { png, palette })
}

/// Shell icon PNG for a media source app id, `None` when it has none. A bare exe name (`chrome.exe`) is resolved
/// through a running process of that name; any other id is a registered AUMID (`shell:AppsFolder`). Runs the
/// shell calls on a short-lived apartment thread (the media worker is an MTA thread).
pub(super) fn app_icon_png(app_id: &str) -> Option<Vec<u8>> {
    if !crate::icon_store::hicon::is_safe_aumid(app_id) {
        return None;
    }
    // An owned thread, waited on with a timeout: a hung shell call must not hold the media worker. A late thread
    // finishes detached and its result is dropped. The caller's icon-store negative cache (60 s) then also covers
    // a timeout, which bounds how many such threads a misbehaving shell can pile up.
    let (done, finished) = mpsc::channel();
    let id = app_id.to_owned();
    std::thread::Builder::new()
        .name("jasonshell-media-icon".into())
        .spawn(move || {
            let _ = done.send(extract_app_icon(&id));
        })
        .ok()?;
    finished
        .recv_timeout(ICON_WAIT)
        .ok()
        .flatten()
        .filter(|png| png.len() <= crate::icon_store::MAX_BLOB_BYTES)
}

fn extract_app_icon(app_id: &str) -> Option<Vec<u8>> {
    use crate::icon_store::hicon;
    if is_bare_exe_name(app_id) {
        let path = running_image_path(app_id)?;
        return hicon::shell_item_icon_png(&path.to_string_lossy(), APP_ICON_EDGE)
            .or_else(|_| hicon::file_icon_png(&path))
            .ok();
    }
    hicon::shell_item_icon_png(&format!("shell:AppsFolder\\{app_id}"), APP_ICON_EDGE).ok()
}

/// Full image path of the first running process whose exe name equals `exe_name` (case-insensitive).
fn running_image_path(exe_name: &str) -> Option<PathBuf> {
    // SAFETY: plain ToolHelp snapshot walk; the snapshot handle is closed below.
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }.ok()?;
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut found = None;
    // SAFETY: `entry` is a valid, sized PROCESSENTRY32W for the snapshot calls.
    let mut has_entry = unsafe { Process32FirstW(snapshot, &mut entry).is_ok() };
    while has_entry && found.is_none() {
        let len = entry
            .szExeFile
            .iter()
            .position(|unit| *unit == 0)
            .unwrap_or(entry.szExeFile.len());
        let name = String::from_utf16_lossy(&entry.szExeFile[..len]);
        if name.eq_ignore_ascii_case(exe_name) {
            found = image_path(entry.th32ProcessID);
        }
        // SAFETY: as above.
        has_entry = unsafe { Process32NextW(snapshot, &mut entry).is_ok() };
    }
    // SAFETY: closes the handle opened above.
    unsafe {
        let _ = CloseHandle(snapshot);
    }
    found
}

fn image_path(pid: u32) -> Option<PathBuf> {
    // SAFETY: query-only handle, closed before returning.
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
        let _ = CloseHandle(process);
    }
    queried.ok()?;
    Some(PathBuf::from(String::from_utf16_lossy(
        &buffer[..size as usize],
    )))
}
