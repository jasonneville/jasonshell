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
    let path_wide = to_wide(path);
    let mut info = SHFILEINFOW::default();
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
}
