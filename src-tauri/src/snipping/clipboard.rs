//! STA/OLE image publication. Rejection precedes commitment; flush establishes durability.
use super::geometry::{checked_rgba_len, CroppedImage, MAX_STAGING_BYTES};
use std::{
    mem::ManuallyDrop,
    sync::atomic::{AtomicUsize, Ordering},
    time::{Duration, Instant},
};
use windows::{
    core::{implement, w, Error, HRESULT},
    Win32::{
        Foundation::*,
        System::{Com::*, DataExchange::RegisterClipboardFormatW, Memory::*, Ole::*},
        UI::{Shell::SHCreateStdEnumFmtEtc, WindowsAndMessaging::*},
    },
};
use windows_core::{Ref, BOOL};

// Deliberate #[path] include (shared with speech_clipboard): this file is also compiled standalone by test crates.
#[allow(clippy::duplicate_mod, dead_code)]
#[path = "../clipboard_exclusion.rs"]
mod clipboard_exclusion;

static OBJECTS: AtomicUsize = AtomicUsize::new(0);
static GLOBALS: AtomicUsize = AtomicUsize::new(0);
static BYTES: AtomicUsize = AtomicUsize::new(0);
static STAGED: AtomicUsize = AtomicUsize::new(0);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    InvalidImage,
    Budget,
    Allocation,
    Apartment,
    Busy,
    SetRejected,
    SetUnknown,
    NotDurable,
}
impl Failure {
    pub fn code(self) -> &'static str {
        match self {
            Self::InvalidImage => "clipboard-invalid-image",
            Self::Budget => "clipboard-budget",
            Self::Allocation => "clipboard-allocation",
            Self::Apartment => "clipboard-sta-unavailable",
            Self::Busy => "clipboard-busy",
            Self::SetRejected => "clipboard-set-rejected",
            Self::SetUnknown => "clipboard-publication-unknown",
            Self::NotDurable => "clipboard-committed-not-durable",
        }
    }
}
/// Explicit dependency failpoints, reachable only through the opt-in standalone driver.
#[derive(Clone, Copy, Default)]
pub struct Failpoints {
    pub allocation: bool,
    pub set: bool,
    pub flush: bool,
    pub stall_before_set: bool,
    pub stall_after_commit: bool,
    pub stall_shutdown: bool,
}
#[derive(Clone, Copy)]
pub enum PublicationStage {
    Publishing,
    Committed,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OwnedCounts {
    pub live_objects: usize,
    pub live_global_allocations: usize,
    pub live_staged_bytes: usize,
}
pub fn owned_counts() -> OwnedCounts {
    OwnedCounts {
        live_objects: OBJECTS.load(Ordering::SeqCst),
        live_global_allocations: GLOBALS.load(Ordering::SeqCst),
        live_staged_bytes: STAGED.load(Ordering::SeqCst),
    }
}

struct Staged(usize);
impl Staged {
    fn new(bytes: usize) -> Self {
        STAGED.fetch_add(bytes, Ordering::SeqCst);
        Self(bytes)
    }
}
impl Drop for Staged {
    fn drop(&mut self) {
        STAGED.fetch_sub(self.0, Ordering::SeqCst);
    }
}

struct Charge(usize);
impl Charge {
    fn new(bytes: usize) -> Result<Self, Failure> {
        BYTES
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |old| {
                old.checked_add(bytes)
                    .filter(|total| *total <= MAX_STAGING_BYTES)
            })
            .map_err(|_| Failure::Budget)?;
        Ok(Self(bytes))
    }
}
impl Drop for Charge {
    fn drop(&mut self) {
        BYTES.fetch_sub(self.0, Ordering::SeqCst);
    }
}

struct Global {
    handle: HGLOBAL,
    logical_len: usize,
    _charge: Charge,
    _staged: Staged,
}
impl Global {
    fn copy(bytes: &[u8], fail: bool) -> Result<Self, Failure> {
        if fail {
            return Err(Failure::Allocation);
        }
        let mut charge = Charge::new(bytes.len())?;
        let handle = unsafe { GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, bytes.len()) }
            .map_err(|_| Failure::Allocation)?;
        GLOBALS.fetch_add(1, Ordering::SeqCst);
        let actual = unsafe { GlobalSize(handle) };
        if actual < bytes.len() {
            unsafe {
                let _ = GlobalFree(handle);
            }
            GLOBALS.fetch_sub(1, Ordering::SeqCst);
            return Err(Failure::Allocation);
        }
        if actual > bytes.len() {
            match Charge::new(actual - bytes.len()) {
                Ok(extra) => {
                    charge.0 += extra.0;
                    std::mem::forget(extra);
                }
                Err(error) => {
                    unsafe {
                        let _ = GlobalFree(handle);
                    }
                    GLOBALS.fetch_sub(1, Ordering::SeqCst);
                    return Err(error);
                }
            }
        }
        let value = Self {
            handle,
            logical_len: bytes.len(),
            _charge: charge,
            _staged: Staged::new(actual),
        };
        let pointer = unsafe { GlobalLock(handle) };
        if pointer.is_null() {
            return Err(Failure::Allocation);
        }
        unsafe {
            // Initialize rounding/padding too; consumers may inspect GlobalSize bytes.
            std::ptr::write_bytes(pointer.cast::<u8>(), 0, actual);
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), pointer.cast::<u8>(), bytes.len());
            let _ = GlobalUnlock(handle);
        }
        Ok(value)
    }
    fn transfer(self) -> HGLOBAL {
        let value = ManuallyDrop::new(self);
        let handle = value.handle;
        // COM owns the memory after transfer. Accounting tracks local ownership only.
        GLOBALS.fetch_sub(1, Ordering::SeqCst);
        unsafe {
            drop(std::ptr::read(&value._charge));
        }
        unsafe {
            drop(std::ptr::read(&value._staged));
        }
        handle
    }
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GlobalFree(memory: HGLOBAL) -> HGLOBAL;
}
#[link(name = "ole32")]
unsafe extern "system" {
    #[link_name = "OleIsCurrentClipboard"]
    fn is_current_clipboard(data: *mut std::ffi::c_void) -> HRESULT;
}
impl Drop for Global {
    fn drop(&mut self) {
        unsafe {
            let _ = GlobalFree(self.handle);
        }
        GLOBALS.fetch_sub(1, Ordering::SeqCst);
    }
}

const fn crc_table() -> [u32; 256] {
    let mut table = [0; 256];
    let mut index = 0;
    while index < table.len() {
        let mut value = index as u32;
        let mut bit = 0;
        while bit < 8 {
            value = (value >> 1) ^ (0xedb88320 & 0u32.wrapping_sub(value & 1));
            bit += 1;
        }
        table[index] = value;
        index += 1;
    }
    table
}
static CRC_TABLE: [u32; 256] = crc_table();

fn crc(bytes: &[u8]) -> u32 {
    let mut value = u32::MAX;
    for byte in bytes {
        value = (value >> 8) ^ CRC_TABLE[((value ^ u32::from(*byte)) & 255) as usize];
    }
    !value
}

fn update_adler(bytes: &[u8], a: &mut u32, b: &mut u32) {
    // Start each chunk with a,b < 65521. For n <= 5552 and bytes <= 255,
    // b <= 65520 + n*65520 + 255*n*(n+1)/2 <= 4294690200 < u32::MAX.
    for chunk in bytes.chunks(5552) {
        for byte in chunk {
            *a += u32::from(*byte);
            *b += *a;
        }
        *a %= 65_521;
        *b %= 65_521;
    }
}

fn png_lengths(image: &CroppedImage) -> Result<(usize, usize, usize), Failure> {
    let raw = image
        .pixels
        .len()
        .checked_add(image.height as usize)
        .ok_or(Failure::Budget)?;
    let blocks = raw.checked_add(65_534).ok_or(Failure::Budget)? / 65_535;
    let zlib = raw
        .checked_add(blocks.checked_mul(5).ok_or(Failure::Budget)?)
        .and_then(|n| n.checked_add(6))
        .ok_or(Failure::Budget)?;
    let total = zlib.checked_add(57).ok_or(Failure::Budget)?;
    if zlib > u32::MAX as usize {
        return Err(Failure::Budget);
    }
    Ok((raw, zlib, total))
}

/// PNG RGBA8, filter 0, zlib stored blocks. Exactly one preallocated output Vec;
/// fixed scalar/13-byte scratch, no compression-library hidden heap allocation.
fn encode_png(image: &CroppedImage, output: &mut Vec<u8>) -> Result<(), Failure> {
    encode_rgba(image.width, image.height, &image.pixels, output)
}
fn encode_rgba(
    width: u32,
    height: u32,
    pixels: &[u8],
    output: &mut Vec<u8>,
) -> Result<(), Failure> {
    let raw_len = pixels
        .len()
        .checked_add(height as usize)
        .ok_or(Failure::Budget)?;
    let blocks = raw_len.checked_add(65_534).ok_or(Failure::Budget)? / 65_535;
    let zlib_len = raw_len
        .checked_add(blocks.checked_mul(5).ok_or(Failure::Budget)?)
        .and_then(|n| n.checked_add(6))
        .ok_or(Failure::Budget)?;
    let total = zlib_len.checked_add(57).ok_or(Failure::Budget)?;
    if output.capacity() < total {
        return Err(Failure::Budget);
    }
    output.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    output.extend_from_slice(&13u32.to_be_bytes());
    let start = output.len();
    output.extend_from_slice(b"IHDR");
    let mut header = [0u8; 13];
    header[..4].copy_from_slice(&width.to_be_bytes());
    header[4..8].copy_from_slice(&height.to_be_bytes());
    header[8] = 8;
    header[9] = 6;
    output.extend_from_slice(&header);
    output.extend_from_slice(&crc(&output[start..]).to_be_bytes());
    output.extend_from_slice(&(zlib_len as u32).to_be_bytes());
    let start = output.len();
    output.extend_from_slice(b"IDAT");
    output.extend_from_slice(&[0x78, 0x01]);
    let stride = width as usize * 4;
    let filtered_stride = stride + 1;
    let mut filtered_offset = 0usize;
    let mut remaining = raw_len;
    let (mut a, mut b) = (1u32, 0u32);
    while remaining != 0 {
        let count = remaining.min(65_535) as u16;
        remaining -= usize::from(count);
        output.push(if remaining == 0 { 1 } else { 0 });
        output.extend_from_slice(&count.to_le_bytes());
        output.extend_from_slice(&(!count).to_le_bytes());
        let payload_start = output.len();
        let block_end = filtered_offset + usize::from(count);
        while filtered_offset < block_end {
            let column = filtered_offset % filtered_stride;
            if column == 0 {
                output.push(0); // Keep the exact filter-0 stream, even at block edges.
                filtered_offset += 1;
            } else {
                let copied = (filtered_stride - column).min(block_end - filtered_offset);
                let source = (filtered_offset / filtered_stride) * stride + column - 1;
                output.extend_from_slice(
                    pixels
                        .get(source..source + copied)
                        .ok_or(Failure::InvalidImage)?,
                );
                filtered_offset += copied;
            }
        }
        update_adler(&output[payload_start..], &mut a, &mut b);
    }
    output.extend_from_slice(&((b << 16) | a).to_be_bytes());
    output.extend_from_slice(&crc(&output[start..]).to_be_bytes());
    output.extend_from_slice(&0u32.to_be_bytes());
    output.extend_from_slice(b"IEND");
    output.extend_from_slice(&crc(b"IEND").to_be_bytes());
    if output.len() != total {
        return Err(Failure::InvalidImage);
    }
    Ok(())
}

/// Shared exact-size PNG encoder, borrowing native pixels without another raw copy.
pub fn png_rgba(
    width: u32,
    height: u32,
    pixels: &[u8],
    retained: usize,
) -> Result<Vec<u8>, Failure> {
    let len =
        checked_rgba_len(width, height, MAX_STAGING_BYTES).map_err(|_| Failure::InvalidImage)?;
    if pixels.len() != len
        || retained < len
        || width > 16_384
        || height > 16_384
        || u64::from(width) * u64::from(height) > 33_600_000
    {
        return Err(Failure::InvalidImage);
    }
    let raw = len.checked_add(height as usize).ok_or(Failure::Budget)?;
    let blocks = raw.checked_add(65_534).ok_or(Failure::Budget)? / 65_535;
    let total = raw
        .checked_add(blocks.checked_mul(5).ok_or(Failure::Budget)?)
        .and_then(|n| n.checked_add(63))
        .ok_or(Failure::Budget)?;
    if retained
        .checked_add(total)
        .is_none_or(|n| n > MAX_STAGING_BYTES)
    {
        return Err(Failure::Budget);
    }
    let mut output = Vec::new();
    output
        .try_reserve_exact(total)
        .map_err(|_| Failure::Allocation)?;
    if retained
        .checked_add(output.capacity())
        .is_none_or(|n| n > MAX_STAGING_BYTES)
    {
        return Err(Failure::Budget);
    }
    encode_rgba(width, height, pixels, &mut output)?;
    Ok(output)
}

// Transport-only subset: fixed Huffman codes and adjacent equal RGBA pixels.
// No dictionary, heap workspace, cross-row matches, or change to stored PNG callers.
struct PixelRunBits<'a> {
    output: &'a mut Vec<u8>,
    limit: usize,
    accumulator: u32,
    pending: u8,
}
impl PixelRunBits<'_> {
    fn byte(&mut self, value: u8) -> Result<(), Failure> {
        if self.output.len() >= self.limit {
            return Err(Failure::Budget);
        }
        self.output.push(value);
        Ok(())
    }
    fn put(&mut self, value: u16, bits: u8) -> Result<(), Failure> {
        if bits > 9 || u32::from(value) >= (1u32 << bits) {
            return Err(Failure::InvalidImage);
        }
        // pending < 8 before each write; at most 9 new bits => at most 16 live bits.
        self.accumulator |= u32::from(value) << self.pending;
        self.pending += bits;
        while self.pending >= 8 {
            self.byte(self.accumulator as u8)?;
            self.accumulator >>= 8;
            self.pending -= 8;
        }
        Ok(())
    }
    fn symbol(&mut self, symbol: u16) -> Result<(), Failure> {
        let (code, bits): (u16, u8) = match symbol {
            0..=143 => (0x30 + symbol, 8),
            144..=255 => (0x190 + symbol - 144, 9),
            256..=279 => (symbol - 256, 7),
            280..=287 => (0xc0 + symbol - 280, 8),
            _ => return Err(Failure::InvalidImage),
        };
        // Huffman codes are transmitted MSB first, within an LSB-packed bitstream.
        self.put(code.reverse_bits() >> (16 - bits), bits)
    }
    fn repeat_pixel(&mut self, length: u16) -> Result<(), Failure> {
        const BASE: [u16; 28] = [
            3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99,
            115, 131, 163, 195, 227,
        ];
        const EXTRA: [u8; 28] = [
            0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5,
        ];
        if !(4..=256).contains(&length) || length % 4 != 0 {
            return Err(Failure::InvalidImage);
        }
        let mut index = 0;
        while index + 1 < BASE.len() && length >= BASE[index + 1] {
            index += 1;
        }
        self.symbol(257 + index as u16)?;
        self.put(length - BASE[index], EXTRA[index])?;
        self.put(24, 5) // Reversed fixed distance symbol 3: distance 4, no extra bits.
    }
    fn finish(mut self) -> Result<(), Failure> {
        if self.pending != 0 {
            self.byte(self.accumulator as u8)?;
        }
        Ok(())
    }
}

fn encode_pixel_runs(
    width: u32,
    height: u32,
    pixels: &[u8],
    output: &mut Vec<u8>,
    ceiling: usize,
) -> Result<(), Failure> {
    // Reserve Adler4 + IDAT CRC4 + complete IEND12 beyond the bounded bit writer.
    let limit = ceiling.checked_sub(20).ok_or(Failure::Budget)?;
    if limit < 43 || output.capacity() < ceiling {
        return Err(Failure::Budget);
    }
    output.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    output.extend_from_slice(&13u32.to_be_bytes());
    let ihdr = output.len();
    output.extend_from_slice(b"IHDR");
    output.extend_from_slice(&width.to_be_bytes());
    output.extend_from_slice(&height.to_be_bytes());
    output.extend_from_slice(&[8, 6, 0, 0, 0]);
    output.extend_from_slice(&crc(&output[ihdr..]).to_be_bytes());
    let idat_length = output.len();
    output.extend_from_slice(&[0; 4]);
    let idat = output.len();
    output.extend_from_slice(b"IDAT");
    output.extend_from_slice(&[0x78, 0x01]);
    let mut writer = PixelRunBits {
        output,
        limit,
        accumulator: 0,
        pending: 0,
    };
    writer.put(3, 3)?; // One final block, BTYPE=01 (fixed Huffman).
    let (mut a, mut b) = (1u32, 0u32);
    for row in pixels.chunks_exact(width as usize * 4) {
        writer.symbol(0)?; // Filter 0: never match across this row boundary.
        update_adler(&[0], &mut a, &mut b);
        update_adler(row, &mut a, &mut b);
        for byte in &row[..4] {
            writer.symbol(u16::from(*byte))?;
        }
        let mut position = 4;
        while position < row.len() {
            let previous = &row[position - 4..position];
            let mut repeated = 0;
            while repeated < 64
                && position + (repeated + 1) * 4 <= row.len()
                && &row[position + repeated * 4..position + (repeated + 1) * 4] == previous
            {
                repeated += 1;
            }
            if repeated != 0 {
                writer.repeat_pixel((repeated * 4) as u16)?;
                position += repeated * 4;
            } else {
                for byte in &row[position..position + 4] {
                    writer.symbol(u16::from(*byte))?;
                }
                position += 4;
            }
        }
    }
    writer.symbol(256)?;
    writer.finish()?; // Remaining high padding bits are zero.
    output.extend_from_slice(&((b << 16) | a).to_be_bytes());
    let length = output
        .len()
        .checked_sub(idat + 4)
        .and_then(|len| u32::try_from(len).ok())
        .ok_or(Failure::Budget)?;
    output[idat_length..idat_length + 4].copy_from_slice(&length.to_be_bytes());
    output.extend_from_slice(&crc(&output[idat..]).to_be_bytes());
    output.extend_from_slice(&0u32.to_be_bytes());
    output.extend_from_slice(b"IEND");
    output.extend_from_slice(&crc(b"IEND").to_be_bytes());
    if output.len() > ceiling {
        return Err(Failure::Budget);
    }
    Ok(())
}

/// Lossless image IPC only. Keeps the stored-PNG allocation ceiling and uses no
/// encoder workspace; incompressible input retains the original stored bytes.
pub fn png_rgba_transport(
    width: u32,
    height: u32,
    pixels: &[u8],
    retained: usize,
) -> Result<Vec<u8>, Failure> {
    let len =
        checked_rgba_len(width, height, MAX_STAGING_BYTES).map_err(|_| Failure::InvalidImage)?;
    if pixels.len() != len
        || retained < len
        || width > 16_384
        || height > 16_384
        || u64::from(width) * u64::from(height) > 33_600_000
    {
        return Err(Failure::InvalidImage);
    }
    let raw = len.checked_add(height as usize).ok_or(Failure::Budget)?;
    let blocks = raw.checked_add(65_534).ok_or(Failure::Budget)? / 65_535;
    let total = raw
        .checked_add(blocks.checked_mul(5).ok_or(Failure::Budget)?)
        .and_then(|n| n.checked_add(63))
        .ok_or(Failure::Budget)?;
    if retained
        .checked_add(total)
        .is_none_or(|n| n > MAX_STAGING_BYTES)
    {
        return Err(Failure::Budget);
    }
    let mut output = Vec::new();
    output
        .try_reserve_exact(total)
        .map_err(|_| Failure::Allocation)?;
    if retained
        .checked_add(output.capacity())
        .is_none_or(|n| n > MAX_STAGING_BYTES)
    {
        return Err(Failure::Budget);
    }
    let mut repeated = 0usize;
    for row in pixels.chunks_exact(width as usize * 4) {
        repeated = repeated
            .checked_add(
                row.windows(8)
                    .step_by(4)
                    .filter(|pair| pair[..4] == pair[4..])
                    .count(),
            )
            .ok_or(Failure::Budget)?;
    }
    // <=9 bits per literal/filter, minus >=24 saved bits per repeated pixel;
    // include the 3-bit header, 7-bit end code, byte padding and PNG/zlib framing.
    let bound = raw
        .checked_mul(9)
        .and_then(|bits| {
            repeated
                .checked_mul(24)
                .and_then(|saved| bits.checked_sub(saved))
        })
        .and_then(|bits| bits.checked_add(17))
        .map(|bits| bits / 8)
        .and_then(|bytes| bytes.checked_add(63));
    if repeated != 0
        && bound.is_some_and(|bound| bound < total)
        && encode_pixel_runs(width, height, pixels, &mut output, total).is_ok()
        && output.len() < total
    {
        return Ok(output);
    }
    output.clear();
    encode_rgba(width, height, pixels, &mut output)?;
    Ok(output)
}

struct Prepared {
    dib: Global,
    png: Global,
    png_format: u16,
    /// SEC-13 history/cloud/monitor exclusion formats. Best-effort: a format that failed to register is
    /// omitted and the copy still commits (it is a privacy hint, never a reason to reject the snip).
    exclusions: Vec<u16>,
    _charge: Charge,
}
fn prepare(image: &CroppedImage, retained: usize, fail: Failpoints) -> Result<Prepared, Failure> {
    let len = checked_rgba_len(image.width, image.height, MAX_STAGING_BYTES)
        .map_err(|_| Failure::InvalidImage)?;
    if image.pixels.len() != len
        || image.width > 16_384
        || image.height > 16_384
        || image.pixels.chunks_exact(4).any(|pixel| pixel[3] != 255)
    {
        return Err(Failure::InvalidImage);
    }
    if retained < len {
        return Err(Failure::Budget);
    }
    let dib_len = len.checked_add(40).ok_or(Failure::Budget)?;
    let (_, _, png_limit) = png_lengths(image)?;
    // Covers retained input and temporary Vec capacities. Globals and each GetData
    // construction acquire separate actual-size charges. COM-owned returned copies
    // leave this ownership/budget domain; consumers can retain arbitrary copies.
    let reserve = retained
        .checked_add(dib_len)
        .and_then(|v| v.checked_add(png_limit))
        .ok_or(Failure::Budget)?;
    let charge = Charge::new(reserve)?;
    if fail.allocation {
        let _ = Global::copy(&[], true)?;
    }
    let mut dib = Vec::new();
    dib.try_reserve_exact(dib_len)
        .map_err(|_| Failure::Allocation)?;
    let _dib_staged = Staged::new(dib.capacity());
    let _dib_rounding = Charge::new(dib.capacity() - dib_len)?;
    dib.resize(dib_len, 0);
    dib[0..4].copy_from_slice(&40u32.to_le_bytes());
    dib[4..8].copy_from_slice(&(image.width as i32).to_le_bytes());
    dib[8..12].copy_from_slice(&(image.height as i32).to_le_bytes());
    dib[12..14].copy_from_slice(&1u16.to_le_bytes());
    dib[14..16].copy_from_slice(&32u16.to_le_bytes());
    dib[20..24].copy_from_slice(&(len as u32).to_le_bytes());
    let stride = image.width as usize * 4;
    for (dst, src) in dib[40..]
        .chunks_exact_mut(stride)
        .zip(image.pixels.chunks_exact(stride).rev())
    {
        for (out, rgba) in dst.chunks_exact_mut(4).zip(src.chunks_exact(4)) {
            out.copy_from_slice(&[rgba[2], rgba[1], rgba[0], 255]);
        }
    }
    let mut output = Vec::new();
    output
        .try_reserve_exact(png_limit)
        .map_err(|_| Failure::Allocation)?;
    let _png_staged = Staged::new(output.capacity());
    let _png_rounding = Charge::new(output.capacity() - png_limit)?;
    encode_png(image, &mut output)?;
    let format = unsafe { RegisterClipboardFormatW(w!("PNG")) };
    if format == 0 || format > u16::MAX as u32 {
        return Err(Failure::SetRejected);
    }
    let dib_global = Global::copy(&dib, false)?;
    drop(dib);
    drop(_dib_staged);
    let png = Global::copy(&output, false)?;
    Ok(Prepared {
        dib: dib_global,
        png,
        png_format: format as u16,
        exclusions: usable_exclusion_formats(clipboard_exclusion::register_exclusion_formats()),
        _charge: charge,
    })
}

/// Best-effort: formats that failed to register (id 0) or do not fit FORMATETC's u16 are omitted, never fatal.
fn usable_exclusion_formats(ids: [u32; 3]) -> Vec<u16> {
    ids.into_iter()
        .filter(|id| *id != 0 && *id <= u16::MAX as u32)
        .map(|id| id as u16)
        .collect()
}

fn format(id: u16) -> FORMATETC {
    FORMATETC {
        cfFormat: id,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0 as u32,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    }
}

#[implement(IDataObject)]
struct ImageData {
    prepared: Prepared,
}
impl Drop for ImageData {
    fn drop(&mut self) {
        OBJECTS.fetch_sub(1, Ordering::SeqCst);
    }
}
impl ImageData {
    fn supported(&self, input: *const FORMATETC) -> windows::core::Result<u16> {
        let value = unsafe { input.as_ref() }.ok_or_else(|| Error::from_hresult(DV_E_FORMATETC))?;
        if (value.cfFormat != 8
            && value.cfFormat != self.prepared.png_format
            && !self.prepared.exclusions.contains(&value.cfFormat))
            || value.dwAspect != DVASPECT_CONTENT.0 as u32
            || value.lindex != -1
            || value.tymed & TYMED_HGLOBAL.0 as u32 == 0
        {
            return Err(Error::from_hresult(DV_E_FORMATETC));
        }
        Ok(value.cfFormat)
    }
}
impl IDataObject_Impl for ImageData_Impl {
    fn GetData(&self, input: *const FORMATETC) -> windows::core::Result<STGMEDIUM> {
        let id = self.supported(input)?;
        if self.prepared.exclusions.contains(&id) {
            let memory = Global::copy(&clipboard_exclusion::EXCLUSION_VALUE, false)
                .map_err(|_| Error::from_hresult(E_OUTOFMEMORY))?;
            return Ok(STGMEDIUM {
                tymed: TYMED_HGLOBAL.0 as u32,
                u: STGMEDIUM_0 {
                    hGlobal: memory.transfer(),
                },
                pUnkForRelease: ManuallyDrop::new(None),
            });
        }
        let source = if id == 8 {
            &self.prepared.dib
        } else {
            &self.prepared.png
        };
        let pointer = unsafe { GlobalLock(source.handle) };
        if pointer.is_null() {
            return Err(Error::from_hresult(E_OUTOFMEMORY));
        }
        let len = source.logical_len;
        let result = Global::copy(
            unsafe { std::slice::from_raw_parts(pointer.cast::<u8>(), len) },
            false,
        );
        unsafe {
            let _ = GlobalUnlock(source.handle);
        }
        let memory = result.map_err(|_| Error::from_hresult(E_OUTOFMEMORY))?;
        Ok(STGMEDIUM {
            tymed: TYMED_HGLOBAL.0 as u32,
            u: STGMEDIUM_0 {
                hGlobal: memory.transfer(),
            },
            pUnkForRelease: ManuallyDrop::new(None),
        })
    }
    fn GetDataHere(&self, _: *const FORMATETC, _: *mut STGMEDIUM) -> windows::core::Result<()> {
        Err(Error::from_hresult(E_NOTIMPL))
    }
    fn QueryGetData(&self, input: *const FORMATETC) -> HRESULT {
        self.supported(input)
            .map_or_else(|e| e.code(), |_| HRESULT(0))
    }
    fn GetCanonicalFormatEtc(&self, _: *const FORMATETC, output: *mut FORMATETC) -> HRESULT {
        if let Some(output) = unsafe { output.as_mut() } {
            output.ptd = std::ptr::null_mut();
        }
        DATA_S_SAMEFORMATETC
    }
    fn SetData(
        &self,
        _: *const FORMATETC,
        _: *const STGMEDIUM,
        _: BOOL,
    ) -> windows::core::Result<()> {
        Err(Error::from_hresult(E_NOTIMPL))
    }
    fn EnumFormatEtc(&self, direction: u32) -> windows::core::Result<IEnumFORMATETC> {
        if direction != DATADIR_GET.0 as u32 {
            return Err(Error::from_hresult(E_NOTIMPL));
        }
        let mut formats = vec![format(8), format(self.prepared.png_format)];
        formats.extend(self.prepared.exclusions.iter().map(|id| format(*id)));
        unsafe { SHCreateStdEnumFmtEtc(&formats) }
    }
    fn DAdvise(
        &self,
        _: *const FORMATETC,
        _: u32,
        _: Ref<'_, IAdviseSink>,
    ) -> windows::core::Result<u32> {
        Err(Error::from_hresult(OLE_E_ADVISENOTSUPPORTED))
    }
    fn DUnadvise(&self, _: u32) -> windows::core::Result<()> {
        Err(Error::from_hresult(OLE_E_ADVISENOTSUPPORTED))
    }
    fn EnumDAdvise(&self) -> windows::core::Result<IEnumSTATDATA> {
        Err(Error::from_hresult(OLE_E_ADVISENOTSUPPORTED))
    }
}

/// Creator-thread-owned STA. No spawned worker or timed-out abandoned publication.
/// Keep one owner alive for the coordinated STA lifetime, not per UI interaction.
pub(super) struct Publisher {
    owner: Option<IDataObject>,
    durable: bool,
    shutdown_outcome: Option<ShutdownOutcome>,
    _thread: std::marker::PhantomData<std::rc::Rc<()>>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShutdownOutcome {
    Durable,
    Superseded,
    DurabilityLost,
}
impl Publisher {
    pub fn new() -> Result<Self, Failure> {
        unsafe { OleInitialize(None) }.map_err(|_| Failure::Apartment)?;
        Ok(Self {
            owner: None,
            durable: true,
            shutdown_outcome: None,
            _thread: std::marker::PhantomData,
        })
    }
    pub fn publish(
        &mut self,
        image: &CroppedImage,
        retained: usize,
        fail: Failpoints,
    ) -> Result<bool, Failure> {
        self.publish_observed(image, retained, fail, |_| {})
    }
    /// Helper-process-only instrumentation: metadata acknowledgement before and
    /// after the native commit boundary; never conveys image bytes to stdout.
    pub fn publish_observed(
        &mut self,
        image: &CroppedImage,
        retained: usize,
        fail: Failpoints,
        mut observe: impl FnMut(PublicationStage),
    ) -> Result<bool, Failure> {
        if self.shutdown_outcome.is_some() {
            return Err(Failure::Apartment);
        }
        // Never replace a still-undurable committed owner. Coordinator authorizes before this synchronous boundary.
        if !self.durable {
            return Err(Failure::NotDurable);
        }
        let prepared = prepare(image, retained, fail)?;
        OBJECTS.fetch_add(1, Ordering::SeqCst);
        let object: IDataObject = ImageData { prepared }.into();
        let mut result = Err(Failure::SetRejected);
        let deadline = Instant::now() + Duration::from_secs(2);
        for attempt in 0..3 {
            if Instant::now() >= deadline {
                break;
            }
            observe(PublicationStage::Publishing);
            if fail.stall_before_set {
                loop {
                    std::thread::park();
                }
            }
            let set = if fail.set {
                Err(Error::from_hresult(E_FAIL))
            } else {
                unsafe { OleSetClipboard(&object) }
            };
            match set {
                Ok(()) => {
                    result = Ok(());
                    break;
                }
                Err(error) if error.code() == CLIPBRD_E_CANT_OPEN => {
                    result = Err(Failure::Busy);
                }
                Err(_) => {
                    result = Err(if fail.set {
                        Failure::SetRejected
                    } else {
                        Failure::SetUnknown
                    });
                    break;
                }
            }
            if attempt < 2 {
                pump();
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        result?;
        self.owner = Some(object);
        self.durable = false;
        observe(PublicationStage::Committed);
        if fail.stall_after_commit {
            loop {
                std::thread::park();
            }
        }
        if !fail.flush {
            let _ = self.flush();
        }
        Ok(self.durable) // false is committed warning, never rejection.
    }
    pub fn flush(&mut self) -> Result<(), Failure> {
        if let Some(outcome) = self.shutdown_outcome {
            return if outcome == ShutdownOutcome::Durable {
                Ok(())
            } else {
                Err(Failure::NotDurable)
            };
        }
        if self.durable {
            return Ok(());
        }
        let deadline = Instant::now() + Duration::from_secs(2);
        for attempt in 0..3 {
            if Instant::now() >= deadline {
                break;
            }
            if unsafe { OleFlushClipboard() }.is_ok() {
                self.durable = true;
                self.owner.take();
                pump();
                return Ok(());
            }
            if attempt < 2 {
                pump();
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        Err(Failure::NotDurable)
    }
    /// Explicit app shutdown policy: one final bounded retry batch, then release
    /// the apartment's owner with a truthful durability-loss outcome. Never clears
    /// or restores arbitrary clipboard content. Already materialized data may remain;
    /// delayed formats may become unavailable. Call before apartment teardown and
    /// present DurabilityLost as a postcommit warning, never a rejected Copy.
    /// Retry/deadline limits cannot interrupt an in-flight synchronous OS/OLE call.
    pub fn shutdown(&mut self) -> ShutdownOutcome {
        if let Some(outcome) = self.shutdown_outcome {
            return outcome;
        }
        if self.durable {
            self.shutdown_outcome = Some(ShutdownOutcome::Durable);
            return ShutdownOutcome::Durable;
        }
        let current = self
            .owner
            .as_ref()
            .map(|owner| unsafe { is_current_clipboard(windows_core::Interface::as_raw(owner)) }.0);
        if current == Some(1) {
            self.owner.take();
            self.shutdown_outcome = Some(ShutdownOutcome::Superseded);
            return ShutdownOutcome::Superseded;
        }
        if self.flush().is_ok() {
            self.shutdown_outcome = Some(ShutdownOutcome::Durable);
            return ShutdownOutcome::Durable;
        }
        self.owner.take();
        self.shutdown_outcome = Some(ShutdownOutcome::DurabilityLost);
        ShutdownOutcome::DurabilityLost
    }
}
impl Drop for Publisher {
    fn drop(&mut self) {
        if self.shutdown() == ShutdownOutcome::DurabilityLost {
            eprintln!("clipboard-shutdown: committed data durability lost; delayed formats may be unavailable");
        }
        self.owner.take();
        unsafe {
            OleUninitialize();
        }
    }
}
pub fn pump() {
    let mut message = MSG::default();
    while unsafe { PeekMessageW(&mut message, None, 0, 0, PM_REMOVE) }.as_bool() {
        unsafe {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

#[cfg(test)]
mod exclusion_tests {
    use super::*;

    fn image() -> CroppedImage {
        CroppedImage {
            width: 1,
            height: 1,
            pixels: vec![1, 2, 3, 255],
        }
    }

    fn data_object() -> IDataObject {
        let prepared = prepare(&image(), 4, Failpoints::default()).expect("prepare");
        OBJECTS.fetch_add(1, Ordering::SeqCst);
        ImageData { prepared }.into()
    }

    #[test]
    fn snip_data_object_advertises_exclusion_formats() {
        let object = data_object();
        for id in clipboard_exclusion::register_exclusion_formats() {
            let fmt = format(id as u16);
            assert_eq!(
                unsafe { object.QueryGetData(&fmt) },
                HRESULT(0),
                "format {id:#x}"
            );
        }
    }

    #[test]
    fn snip_data_object_serves_zero_dword_for_exclusions() {
        let object = data_object();
        for id in clipboard_exclusion::register_exclusion_formats() {
            let fmt = format(id as u16);
            let medium = unsafe { object.GetData(&fmt) }.expect("get data");
            let handle = unsafe { medium.u.hGlobal };
            assert_eq!(unsafe { GlobalSize(handle) } >= 4, true);
            let pointer = unsafe { GlobalLock(handle) }.cast::<u8>();
            let bytes = unsafe { std::slice::from_raw_parts(pointer, 4) }.to_vec();
            unsafe {
                let _ = GlobalUnlock(handle);
                let _ = GlobalFree(handle);
            }
            assert_eq!(bytes, vec![0, 0, 0, 0]);
        }
    }

    fn enumerated_ids(object: &IDataObject) -> Vec<u16> {
        let enumerator = unsafe { object.EnumFormatEtc(DATADIR_GET.0 as u32) }.expect("enum");
        let mut ids = Vec::new();
        loop {
            let mut slot = [FORMATETC::default()];
            let mut fetched = 0u32;
            let hr = unsafe { enumerator.Next(&mut slot, Some(&mut fetched)) };
            if hr.0 != 0 || fetched == 0 {
                break;
            }
            ids.push(slot[0].cfFormat);
        }
        ids
    }

    #[test]
    fn enum_format_etc_lists_exclusions_with_image_formats() {
        let object = data_object();
        let ids = enumerated_ids(&object);
        assert!(ids.contains(&8), "CF_DIB missing: {ids:?}");
        for id in clipboard_exclusion::register_exclusion_formats() {
            assert!(
                ids.contains(&(id as u16)),
                "exclusion {id:#x} missing: {ids:?}"
            );
        }
        assert_eq!(ids.len(), 5, "{ids:?}");
    }

    #[test]
    fn failed_registration_omits_format_and_object_still_serves_image() {
        assert_eq!(
            usable_exclusion_formats([0, 0xC001, 0x1_0000]),
            vec![0xC001]
        );
        assert!(usable_exclusion_formats([0, 0, 0]).is_empty());
        let mut prepared = prepare(&image(), 4, Failpoints::default()).expect("prepare");
        prepared.exclusions = usable_exclusion_formats([0, 0, 0]);
        OBJECTS.fetch_add(1, Ordering::SeqCst);
        let object: IDataObject = ImageData { prepared }.into();
        assert_eq!(enumerated_ids(&object).len(), 2);
        assert_eq!(unsafe { object.QueryGetData(&format(8)) }, HRESULT(0));
    }

    #[test]
    fn snip_data_object_still_rejects_unknown_formats() {
        let object = data_object();
        assert_ne!(unsafe { object.QueryGetData(&format(2)) }, HRESULT(0));
    }
}
