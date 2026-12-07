//! Pure two-colour palette of album art for the island panel's duotone backdrop. `std` only (plus the DTO in
//! [`super::model`]), so it is testable without WinRT.
//!
//! Pixels are quantised to 4 bits per channel. The dominant colour is the most populous bucket, restricted to
//! chromatic buckets when those cover a meaningful share of the art (so a grey frame never beats a real hue). The
//! secondary is the most populous bucket clearly distinct from the dominant, preferring the darker of the
//! near-equally populous ones, else the dominant darkened. Deterministic: ties break on the bucket index.

use super::model::ArtPalette;

/// Pixels with alpha below this are ignored.
const MIN_ALPHA: u8 = 128;
/// A bucket is chromatic when its average colour's max-min channel spread reaches this.
const CHROMA_SPREAD: u32 = 48;
/// Chromatic buckets must cover at least this share of counted pixels (percent) to restrict the dominant pick.
const CHROMATIC_SHARE_PERCENT: u64 = 15;
/// Smallest squared RGB distance for a colour to count as clearly distinct from the dominant (threshold 80).
const DISTINCT_DISTANCE_SQ: u32 = 80 * 80;
/// A secondary candidate must cover at least this share of counted pixels (percent, at least one pixel).
const SECONDARY_MIN_PERCENT: u64 = 1;
/// Factor applied to the dominant when the art has no distinct second colour.
const FALLBACK_DARKEN: f64 = 0.35;

#[derive(Clone, Copy, Default)]
struct Bucket {
    count: u64,
    r: u64,
    g: u64,
    b: u64,
}

impl Bucket {
    fn average(&self) -> [u32; 3] {
        let n = self.count.max(1);
        let avg = |sum: u64| ((sum + n / 2) / n) as u32;
        [avg(self.r), avg(self.g), avg(self.b)]
    }
}

fn spread(c: [u32; 3]) -> u32 {
    c.iter().max().copied().unwrap_or(0) - c.iter().min().copied().unwrap_or(0)
}

/// Rec. 601 luma scaled by 1000 (integer, deterministic).
fn luma(c: [u32; 3]) -> u32 {
    299 * c[0] + 587 * c[1] + 114 * c[2]
}

fn distance_sq(a: [u32; 3], b: [u32; 3]) -> u32 {
    a.iter()
        .zip(b)
        .map(|(x, y)| {
            let d = x.abs_diff(y);
            d * d
        })
        .sum()
}

fn hex(c: [u32; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
}

/// `width` x `height` scaled down (never up) so the longest edge is at most `edge`, aspect kept, each side at
/// least 1. Zero sizes stay `(0, 0)`.
pub fn fit_within(width: u32, height: u32, edge: u32) -> (u32, u32) {
    let longest = width.max(height);
    if width == 0 || height == 0 || edge == 0 || longest <= edge {
        return if edge == 0 { (0, 0) } else { (width, height) };
    }
    let scale = |side: u32| {
        ((u64::from(side) * u64::from(edge) + u64::from(longest) / 2) / u64::from(longest)).max(1)
            as u32
    };
    (scale(width), scale(height))
}

/// Nearest-sample reduction of RGBA pixels to at most `edge` on the longest side, for the palette pass. `None`
/// when the buffer length does not match the size.
pub fn sample_down(rgba: &[u8], width: u32, height: u32, edge: u32) -> Option<(Vec<u8>, u32, u32)> {
    let expected = u64::from(width)
        .checked_mul(u64::from(height))
        .and_then(|pixels| pixels.checked_mul(4));
    if expected != Some(rgba.len() as u64) {
        return None;
    }
    let (out_w, out_h) = fit_within(width, height, edge);
    if out_w == 0 || out_h == 0 {
        return None;
    }
    let mut out = Vec::with_capacity(out_w as usize * out_h as usize * 4);
    for y in 0..out_h {
        let src_y = (u64::from(y) * u64::from(height) / u64::from(out_h)) as usize;
        for x in 0..out_w {
            let src_x = (u64::from(x) * u64::from(width) / u64::from(out_w)) as usize;
            let at = (src_y * width as usize + src_x) * 4;
            out.extend_from_slice(&rgba[at..at + 4]);
        }
    }
    Some((out, out_w, out_h))
}

/// Dominant and secondary colours of straight-alpha RGBA pixels, or `None` for empty or invalid input (zero size,
/// a length other than `width * height * 4`) and for art whose every pixel is below alpha 128.
pub fn extract_palette(rgba: &[u8], width: u32, height: u32) -> Option<ArtPalette> {
    let expected = u64::from(width)
        .checked_mul(u64::from(height))
        .and_then(|pixels| pixels.checked_mul(4));
    if width == 0 || height == 0 || expected != Some(rgba.len() as u64) {
        return None;
    }
    let mut buckets = vec![Bucket::default(); 4096];
    let mut total = 0_u64;
    for px in rgba.chunks_exact(4) {
        if px[3] < MIN_ALPHA {
            continue;
        }
        let index = (usize::from(px[0] >> 4) << 8)
            | (usize::from(px[1] >> 4) << 4)
            | usize::from(px[2] >> 4);
        let bucket = &mut buckets[index];
        bucket.count += 1;
        bucket.r += u64::from(px[0]);
        bucket.g += u64::from(px[1]);
        bucket.b += u64::from(px[2]);
        total += 1;
    }
    if total == 0 {
        return None;
    }
    let used: Vec<(usize, Bucket, [u32; 3])> = buckets
        .iter()
        .enumerate()
        .filter(|(_, b)| b.count > 0)
        .map(|(i, b)| (i, *b, b.average()))
        .collect();

    let chromatic_count: u64 = used
        .iter()
        .filter(|(_, _, avg)| spread(*avg) >= CHROMA_SPREAD)
        .map(|(_, b, _)| b.count)
        .sum();
    let restrict = chromatic_count * 100 >= total * CHROMATIC_SHARE_PERCENT;
    // Most populous; the lower bucket index wins a tie (iteration is in index order and `>` is strict).
    let mut dominant: Option<&(usize, Bucket, [u32; 3])> = None;
    for entry in used
        .iter()
        .filter(|(_, _, avg)| !restrict || spread(*avg) >= CHROMA_SPREAD)
    {
        if dominant.is_none_or(|best| entry.1.count > best.1.count) {
            dominant = Some(entry);
        }
    }
    let dominant = dominant?.2;

    let min_count = (total * SECONDARY_MIN_PERCENT / 100).max(1);
    let distinct: Vec<&(usize, Bucket, [u32; 3])> = used
        .iter()
        .filter(|(_, b, avg)| {
            b.count >= min_count && distance_sq(*avg, dominant) >= DISTINCT_DISTANCE_SQ
        })
        .collect();
    let top = distinct.iter().map(|(_, b, _)| b.count).max();
    let secondary = match top {
        Some(top) => {
            let mut darkest: Option<&(usize, Bucket, [u32; 3])> = None;
            for entry in distinct.iter().filter(|(_, b, _)| b.count * 2 >= top) {
                if darkest.is_none_or(|best| luma(entry.2) < luma(best.2)) {
                    darkest = Some(entry);
                }
            }
            darkest.map(|entry| entry.2)
        }
        None => None,
    }
    .unwrap_or_else(|| dominant.map(|v| (f64::from(v) * FALLBACK_DARKEN).round() as u32));

    Some(ArtPalette {
        dominant: hex(dominant),
        secondary: hex(secondary),
    })
}
