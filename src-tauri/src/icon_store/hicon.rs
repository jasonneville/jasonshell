//! The single HICON/HBITMAP -> PNG path (launchers, tray, taskbar windows, shell file icons).
//!
//! Previously copied three times with identical logic: read the colour bitmap with
//! `GetDIBits` as top-down 32-bit BGRA, swap to RGBA, encode an 8-bit RGBA PNG.

use png::{BitDepth, ColorType, Encoder};
use std::ffi::OsStr;
use std::mem::size_of;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use windows::core::PCWSTR;
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, DeleteDC, DeleteObject, GetDIBits, GetObjectW, BITMAP, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP, HDC,
};
use windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES;
use windows::Win32::UI::Shell::{SHGetFileInfoW, SHFILEINFOW, SHGFI_ICON, SHGFI_SMALLICON};
use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, HICON, ICONINFO};

/// PNG bytes for an icon handle. The handle is borrowed, not destroyed.
pub(crate) fn hicon_to_png(icon_handle: HICON) -> Result<Vec<u8>, String> {
    let (width, height, pixels) = hicon_to_rgba(icon_handle)?;
    encode_rgba_png(width, height, &pixels)
}

/// PNG bytes for a bitmap handle (for example from `IShellItemImageFactory::GetImage`).
/// The handle is borrowed, not deleted.
pub(crate) fn hbitmap_to_png(bitmap: HBITMAP) -> Result<Vec<u8>, String> {
    let (width, height, pixels) = hbitmap_to_rgba(bitmap)?;
    encode_rgba_png(width, height, &pixels)
}

/// PNG bytes for the small shell icon of `path` (`SHGetFileInfoW`, `SHGFI_ICON | SHGFI_SMALLICON`).
pub(crate) fn file_icon_png(path: &Path) -> Result<Vec<u8>, String> {
    let _apartment = Apartment::enter();
    let path_wide = to_wide(path);
    let mut info = SHFILEINFOW::default();
    // Concurrent `SHGetFileInfoW(SHGFI_ICON)` calls from fresh threads can fail intermittently. It is deliberately
    // not serialized (a slow network-share icon must not stall other callers); callers rely on the icon store's
    // negative cache to retry later.
    let result = unsafe {
        SHGetFileInfoW(
            PCWSTR(path_wide.as_ptr()),
            FILE_FLAGS_AND_ATTRIBUTES(0),
            Some(&mut info),
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_SMALLICON,
        )
    };
    if result == 0 || info.hIcon.0.is_null() {
        return Err(format!("Failed to extract icon for {}", path.display()));
    }
    let png = hicon_to_png(info.hIcon);
    unsafe {
        let _ = DestroyIcon(info.hIcon);
    }
    png
}

/// Longest AUMID accepted for a `shell:AppsFolder\<AUMID>` parsing name.
const MAX_AUMID_CHARS: usize = 256;

/// The base rule every `shell:AppsFolder\<AUMID>` caller shares: non-empty, bounded, and free of control characters
/// and of `"`, `<`, `>`, `|`. Real unpackaged AUMIDs may contain spaces (`{GUID}\Mozilla Firefox\firefox.exe`), so
/// callers that take the id from a shortcut argument line (launchers) add their own stricter checks on top.
pub(crate) fn is_safe_aumid(aumid: &str) -> bool {
    !aumid.is_empty()
        && aumid.chars().count() <= MAX_AUMID_CHARS
        && !aumid.contains(|c: char| c.is_control() || matches!(c, '"' | '<' | '>' | '|'))
}

/// Per-thread COM apartment for shell icon extraction (`SHGetFileInfoW`, `IShellItemImageFactory`), which needs one
/// on the calling thread. Balanced `CoUninitialize` only when `CoInitializeEx` succeeded; an apartment of another
/// model (`RPC_E_CHANGED_MODE`) is tolerated and left alone.
struct Apartment(bool);

impl Apartment {
    fn enter() -> Self {
        use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
        // SAFETY: plain per-thread COM initialisation.
        Self(unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok() })
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: balances the successful CoInitializeEx on this same thread.
            unsafe { windows::Win32::System::Com::CoUninitialize() };
        }
    }
}

/// PNG bytes of the shell icon for a shell parsing name (a file path, or `shell:AppsFolder\<AUMID>` for a packaged
/// or Start-menu registered app) at roughly `edge` px, through `IShellItemImageFactory` (icon only, a bigger size is
/// fine). `edge` is clamped to 16..=256. Joins an apartment on the calling thread when it has none.
pub(crate) fn shell_item_icon_png(parsing_name: &str, edge: i32) -> Result<Vec<u8>, String> {
    use windows::core::Interface;
    use windows::Win32::Foundation::SIZE;
    use windows::Win32::UI::Shell::{
        IShellItem, IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_BIGGERSIZEOK,
        SIIGBF_ICONONLY,
    };

    let _apartment = Apartment::enter();

    let name = to_wide(parsing_name);
    let item: IShellItem = unsafe { SHCreateItemFromParsingName(PCWSTR(name.as_ptr()), None) }
        .map_err(|error| format!("Failed to create shell item: {error}"))?;
    let factory: IShellItemImageFactory = item
        .cast()
        .map_err(|error| format!("Failed to bind shell item image factory: {error}"))?;
    let edge = edge.clamp(16, 256);
    let bitmap = unsafe {
        factory.GetImage(
            SIZE { cx: edge, cy: edge },
            SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK,
        )
    }
    .map_err(|error| format!("Failed to get shell item image: {error}"))?;
    if bitmap.0.is_null() {
        return Err("Shell item has no image".to_string());
    }
    let png = hbitmap_to_png(bitmap);
    // SAFETY: the bitmap was returned to us by GetImage and is not used afterwards.
    unsafe { delete_bitmap(bitmap) };
    png
}

fn hicon_to_rgba(icon_handle: HICON) -> Result<(u32, u32, Vec<u8>), String> {
    let mut icon = ICONINFO::default();
    unsafe {
        GetIconInfo(icon_handle, &mut icon)
            .map_err(|error| format!("Failed to read icon metadata: {error}"))?;
    }
    let converted = if icon.hbmColor.0.is_null() {
        Err("Icon does not expose a color bitmap".to_string())
    } else {
        hbitmap_to_rgba(icon.hbmColor)
    };
    unsafe {
        delete_bitmap(icon.hbmColor);
        delete_bitmap(icon.hbmMask);
    }
    converted
}

fn hbitmap_to_rgba(bitmap_handle: HBITMAP) -> Result<(u32, u32, Vec<u8>), String> {
    let mut bitmap = BITMAP::default();
    let object_size = unsafe {
        GetObjectW(
            bitmap_handle.into(),
            size_of::<BITMAP>() as i32,
            Some((&mut bitmap as *mut BITMAP).cast()),
        )
    };
    if object_size == 0 {
        return Err("Failed to inspect icon bitmap".to_string());
    }
    let width = bitmap.bmWidth;
    let height = bitmap.bmHeight;
    if width <= 0 || height <= 0 {
        return Err("Icon bitmap dimensions are invalid".to_string());
    }
    let mut pixels = vec![0_u8; (width as usize) * (height as usize) * 4];
    let mut bitmap_info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let dc = unsafe { CreateCompatibleDC(Some(HDC::default())) };
    if dc.0.is_null() {
        return Err("Failed to create icon bitmap device context".to_string());
    }
    let scanlines = unsafe {
        GetDIBits(
            dc,
            bitmap_handle,
            0,
            height as u32,
            Some(pixels.as_mut_ptr().cast()),
            &mut bitmap_info,
            DIB_RGB_COLORS,
        )
    };
    unsafe {
        let _ = DeleteDC(dc);
    }
    if scanlines == 0 {
        return Err("Failed to read icon pixels".to_string());
    }
    bgra_to_rgba_in_place(&mut pixels);
    Ok((width as u32, height as u32, pixels))
}

/// GDI returns BGRA; PNG wants RGBA. Alpha is passed through unchanged.
pub(crate) fn bgra_to_rgba_in_place(pixels: &mut [u8]) {
    for pixel in pixels.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
}

pub(crate) fn encode_rgba_png(width: u32, height: u32, pixels: &[u8]) -> Result<Vec<u8>, String> {
    let mut png_bytes = Vec::new();
    let mut encoder = Encoder::new(&mut png_bytes, width, height);
    encoder.set_color(ColorType::Rgba);
    encoder.set_depth(BitDepth::Eight);
    let mut writer = encoder
        .write_header()
        .map_err(|error| format!("Failed to start PNG encoding: {error}"))?;
    writer
        .write_image_data(pixels)
        .map_err(|error| format!("Failed to encode icon: {error}"))?;
    drop(writer);
    Ok(png_bytes)
}

unsafe fn delete_bitmap(bitmap: HBITMAP) {
    if !bitmap.0.is_null() {
        let _ = DeleteObject(bitmap.into());
    }
}

fn to_wide(value: impl AsRef<OsStr>) -> Vec<u16> {
    value
        .as_ref()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bgra_is_swapped_to_rgba_and_alpha_is_untouched() {
        let mut pixels = [1u8, 2, 3, 200, 10, 20, 30, 0];
        bgra_to_rgba_in_place(&mut pixels);
        assert_eq!(pixels, [3, 2, 1, 200, 30, 20, 10, 0]);
    }

    #[test]
    fn encoded_png_round_trips_dimensions_and_pixels() {
        let pixels: Vec<u8> = (0..16u8).collect();
        let png = encode_rgba_png(2, 2, &pixels).expect("encode");
        let decoder = png::Decoder::new(std::io::Cursor::new(png));
        let mut reader = decoder.read_info().expect("header");
        let mut out = vec![0; reader.output_buffer_size()];
        let info = reader.next_frame(&mut out).expect("frame");
        assert_eq!((info.width, info.height), (2, 2));
        assert_eq!(&out[..16], &pixels[..]);
    }

    #[test]
    fn a_real_shell_file_icon_produces_a_png() {
        let _shell = crate::icon_store::real_shell_icon_test_guard();
        // explorer.exe always exists and always has an icon; this exercises the real GDI path.
        // Shell icon extraction needs an apartment, as it has on the app's worker threads.
        // SAFETY: plain COM initialisation on this test thread.
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(
                None,
                windows::Win32::System::Com::COINIT_APARTMENTTHREADED,
            );
        }
        let png = file_icon_png(Path::new(r"C:\Windows\explorer.exe")).expect("icon");
        assert_eq!(&png[..8], &[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]);
    }

    const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];

    #[test]
    fn shell_item_icon_png_of_a_real_exe_is_a_bounded_png() {
        let _shell = crate::icon_store::real_shell_icon_test_guard();
        let exe = std::env::current_exe().expect("current exe");
        for path in [
            exe.to_string_lossy().into_owned(),
            r"C:\Windows\explorer.exe".to_string(),
        ] {
            let png = shell_item_icon_png(&path, 64).unwrap_or_else(|e| panic!("{path}: {e}"));
            assert_eq!(&png[..8], &PNG_SIGNATURE, "{path}");
            assert!(png.len() <= crate::icon_store::MAX_BLOB_BYTES, "{path}");
        }
    }

    #[test]
    fn shell_item_icon_png_of_a_missing_item_is_an_error() {
        let _shell = crate::icon_store::real_shell_icon_test_guard();
        assert!(shell_item_icon_png(r"C:\definitely\not\here\nope-12345.exe", 64).is_err());
        assert!(
            shell_item_icon_png(r"shell:AppsFolder\No.Such.App_zzzzzzzzzzzzz!App", 64).is_err()
        );
    }

    #[test]
    fn is_safe_aumid_rejects_empty_oversized_control_and_shell_metacharacters() {
        assert!(!is_safe_aumid(""));
        assert!(!is_safe_aumid(&"a".repeat(257)));
        assert!(is_safe_aumid(&"a".repeat(256)));
        for bad in ["a\u{0}b", "a\nb", "a\tb", "a\"b", "a|b", "a<b", "a>b"] {
            assert!(!is_safe_aumid(bad), "{bad:?}");
        }
    }

    #[test]
    fn is_safe_aumid_accepts_packaged_and_spaced_win32_ids() {
        assert!(is_safe_aumid(
            "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"
        ));
        assert!(is_safe_aumid(
            r"{6D809377-6AF0-444B-8957-A3773F02200E}\Mozilla Firefox\firefox.exe"
        ));
    }
}
