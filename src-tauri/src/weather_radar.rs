//! Island weather radar backend: a byte proxy for the MapLibre radar map.
//!
//! The renderer asks for `jsmap://` resources only. Each url is parsed into a closed [`MapResource`] and the upstream url is
//! rebuilt from constants, so the renderer can never steer a request to another host or path. Two fixed HTTPS providers are
//! contacted: OpenFreeMap (vector tiles, glyphs) and RainViewer (radar frames, radar tiles).
//!
//! Radar tiles: the free RainViewer tile API ignores the colour-scheme url segment and always answers in "Universal Blue".
//! The proxy therefore recolours each fetched PNG (nearest Universal Blue entry -> dBZ -> classic green/yellow/red/magenta
//! rain ramp, pale-blue/white snow ramp) before caching it; undecodable tiles are served unchanged.
//!
//! Privacy: only tile coordinates leave the machine. Nothing about a request is logged or persisted; the caches live in memory.

use crate::ipc::IpcError;
use crate::weather::{client, map_request_error, WeatherError};
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use std::io::Read as _;
use futures_util::future::{BoxFuture, FutureExt as _, Shared};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, WebviewWindow};

const INDEX_URL: &str = "https://api.rainviewer.com/public/weather-maps.json";
const OFM_BASE: &str = "https://tiles.openfreemap.org/";
const RV_BASE: &str = "https://tilecache.rainviewer.com/";
const JSMAP_SCHEME: &str = "jsmap://";
/// Every request identifies the app.
const RADAR_USER_AGENT: &str = concat!("JasonShell/", env!("CARGO_PKG_VERSION"), " (island weather radar)");

const MAX_URL_LEN: usize = 200;
const MAX_FRAMES: usize = 6;
const MAX_FRAME_PATH_ID: usize = 32;
const MAX_INDEX_BYTES: usize = 512 * 1024;
const MAX_TILE_BYTES: usize = 96 * 1024;
const MAX_PLANET_BYTES: usize = 64 * 1024;
const MAX_VECTOR_TILE_BYTES: usize = 1024 * 1024;
const MAX_VECTOR_TILE_INFLATED: usize = 4 * 1024 * 1024;
const MAX_GLYPH_BYTES: usize = 512 * 1024;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
const INDEX_CACHE_TTL: Duration = Duration::from_secs(90);

const PLANET_TTL: Duration = Duration::from_secs(60 * 60);
const VECTOR_TILE_TTL: Duration = Duration::from_secs(24 * 60 * 60);
const GLYPH_TTL: Duration = Duration::from_secs(7 * 24 * 60 * 60);
const RADAR_TTL: Duration = Duration::from_secs(10 * 60);
/// A vector tile the provider answered 404 for is cached as an empty tile for a short while only.
const EMPTY_TILE_TTL: Duration = Duration::from_secs(10 * 60);
/// Longest a request waits for a host permit before it fails with a timeout.
const PERMIT_WAIT_TIMEOUT: Duration = Duration::from_secs(15);

const OFM_CACHE_BYTES: usize = 16 * 1024 * 1024;
const OFM_CACHE_ENTRIES: usize = 600;
const RV_CACHE_BYTES: usize = 6 * 1024 * 1024;
const RV_CACHE_ENTRIES: usize = 300;

const OFM_CONCURRENCY: usize = 4;
const RV_CONCURRENCY: usize = 6;
static OFM_GATE: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(OFM_CONCURRENCY);
static RV_GATE: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(RV_CONCURRENCY);

const PLANET_MAX_ZOOM: u8 = 14;
const RADAR_MAX_ZOOM: u8 = 7;
const FONT_ALLOWLIST: [&str; 2] = ["Noto Sans Regular", "Noto Sans Bold"];

// ---- wire types -------------------------------------------------------------------------------

/// One radar frame the renderer can request as `jsmap://rv/<id>/{z}/{x}/{y}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct RadarFrameRef {
    /// Unix seconds of the radar frame.
    pub time: u32,
    pub id: String,
}

// ---- resource grammar -------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum MapResource {
    Planet,
    Tile { version: String, z: u8, x: u32, y: u32 },
    /// `stack` is the percent-decoded font name.
    Glyphs { stack: String, start: u32, end: u32 },
    Radar { id: String, z: u8, x: u32, y: u32 },
}

/// Plain ASCII digits, no sign, no leading zero (except `0` itself).
fn parse_number(text: &str) -> Option<u32> {
    let bytes = text.as_bytes();
    if bytes.is_empty() || bytes.len() > 10 || !bytes.iter().all(u8::is_ascii_digit) || (bytes.len() > 1 && bytes[0] == b'0') {
        return None;
    }
    text.parse().ok()
}

/// `z/x/y` inside the world of zoom `z`, with `z <= max_zoom`.
fn parse_tile_coords(z: &str, x: &str, y: &str, max_zoom: u8) -> Option<(u8, u32, u32)> {
    let z = u8::try_from(parse_number(z)?).ok().filter(|z| *z <= max_zoom)?;
    let (x, y) = (parse_number(x)?, parse_number(y)?);
    let side = 1u32 << z;
    (x < side && y < side).then_some((z, x, y))
}

/// `YYYYMMDD_HHMMSS_pt`.
fn valid_version(version: &str) -> bool {
    let bytes = version.as_bytes();
    bytes.len() == 18
        && bytes[..8].iter().all(u8::is_ascii_digit)
        && bytes[8] == b'_'
        && bytes[9..15].iter().all(u8::is_ascii_digit)
        && &bytes[15..] == b"_pt"
}

/// Percent-decodes one path segment; only well-formed `%XX` escapes are accepted.
fn percent_decode(segment: &str) -> Option<String> {
    let bytes = segment.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let pair = segment.get(index + 1..index + 3)?;
            if !pair.bytes().all(|b| b.is_ascii_hexdigit()) {
                return None;
            }
            out.push(u8::from_str_radix(pair, 16).ok()?);
            index += 3;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn parse_glyph_range(segment: &str) -> Option<(u32, u32)> {
    let (start, end) = segment.strip_suffix(".pbf")?.split_once('-')?;
    let (start, end) = (parse_number(start)?, parse_number(end)?);
    (start % 256 == 0 && start <= 65280 && end == start + 255).then_some((start, end))
}

/// Parses a `jsmap://` url into a resource. Every rejection is [`WeatherError::InvalidInput`].
pub(crate) fn parse_map_resource(url: &str) -> Result<MapResource, WeatherError> {
    parse_resource(url).ok_or(WeatherError::InvalidInput)
}

fn parse_resource(url: &str) -> Option<MapResource> {
    if url.len() > MAX_URL_LEN {
        return None;
    }
    let rest = url.strip_prefix(JSMAP_SCHEME)?;
    // Printable ASCII only; `%` is checked per segment below.
    if !rest.bytes().all(|b| b.is_ascii_graphic()) || rest.contains(['?', '#', '\\', '@']) {
        return None;
    }
    let segments: Vec<&str> = rest.split('/').collect();
    if segments.iter().any(|s| s.is_empty() || *s == "." || *s == "..") {
        return None;
    }
    let percent_free = |s: &str| !s.contains('%');
    match segments.as_slice() {
        ["ofm", "planet"] => Some(MapResource::Planet),
        ["ofm", "planet", version, z, x, y_pbf] if [version, z, x, y_pbf].into_iter().all(|s| percent_free(s)) => {
            let y = y_pbf.strip_suffix(".pbf")?;
            if !valid_version(version) {
                return None;
            }
            let (z, x, y) = parse_tile_coords(z, x, y, PLANET_MAX_ZOOM)?;
            Some(MapResource::Tile {
                version: (*version).to_owned(),
                z,
                x,
                y,
            })
        }
        ["ofm", "fonts", stack, range] if percent_free(range) => {
            let stack = percent_decode(stack)?;
            if !FONT_ALLOWLIST.contains(&stack.as_str()) {
                return None;
            }
            let (start, end) = parse_glyph_range(range)?;
            Some(MapResource::Glyphs { stack, start, end })
        }
        ["rv", id, z, x, y] if [id, z, x, y].into_iter().all(|s| percent_free(s)) => {
            if id.len() > MAX_FRAME_PATH_ID || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
                return None;
            }
            let (z, x, y) = parse_tile_coords(z, x, y, RADAR_MAX_ZOOM)?;
            Some(MapResource::Radar {
                id: (*id).to_owned(),
                z,
                x,
                y,
            })
        }
        _ => None,
    }
}

impl MapResource {
    /// The upstream url, rebuilt from constants and the already validated parts.
    pub(crate) fn upstream_url(&self) -> String {
        match self {
            Self::Planet => format!("{OFM_BASE}planet"),
            Self::Tile { version, z, x, y } => format!("{OFM_BASE}planet/{version}/{z}/{x}/{y}.pbf"),
            Self::Glyphs { stack, start, end } => {
                format!("{OFM_BASE}fonts/{}/{start}-{end}.pbf", stack.replace(' ', "%20"))
            }
            Self::Radar { id, z, x, y } => format!("{RV_BASE}v2/radar/{id}/256/{z}/{x}/{y}/2/1_1.png"),
        }
    }

    fn ttl(&self) -> Duration {
        match self {
            Self::Planet => PLANET_TTL,
            Self::Tile { .. } => VECTOR_TILE_TTL,
            Self::Glyphs { .. } => GLYPH_TTL,
            Self::Radar { .. } => RADAR_TTL,
        }
    }

    fn fetch_cap(&self) -> usize {
        match self {
            Self::Planet => MAX_PLANET_BYTES,
            Self::Tile { .. } => MAX_VECTOR_TILE_BYTES,
            Self::Glyphs { .. } => MAX_GLYPH_BYTES,
            Self::Radar { .. } => MAX_TILE_BYTES,
        }
    }
}

/// Replaces the upstream TileJSON by a Rust-built one that points the renderer back at `jsmap://`. Only the first tile
/// template is read and it must be exactly the OpenFreeMap planet template; nothing else of the upstream document is kept.
pub(crate) fn rewrite_tilejson(body: &[u8]) -> Result<Vec<u8>, WeatherError> {
    let root: Value = serde_json::from_slice(body).map_err(|_| WeatherError::BadResponse)?;
    let template = root
        .get("tiles")
        .and_then(Value::as_array)
        .and_then(|tiles| tiles.first())
        .and_then(Value::as_str)
        .ok_or(WeatherError::BadResponse)?;
    let version = template
        .strip_prefix(OFM_BASE)
        .and_then(|rest| rest.strip_prefix("planet/"))
        .and_then(|rest| rest.strip_suffix("/{z}/{x}/{y}.pbf"))
        .filter(|version| valid_version(version))
        .ok_or(WeatherError::BadResponse)?;
    let document = serde_json::json!({
        "tilejson": "3.0.0",
        "tiles": [format!("{JSMAP_SCHEME}ofm/planet/{version}/{{z}}/{{x}}/{{y}}.pbf")],
        "minzoom": 0,
        "maxzoom": PLANET_MAX_ZOOM,
    });
    serde_json::to_vec(&document).map_err(|_| WeatherError::BadResponse)
}

/// Gunzips a vector tile when it starts with the gzip magic; anything else passes through. The output is capped (inclusive).
pub(crate) fn inflate_tile(bytes: Vec<u8>, cap: usize) -> Result<Vec<u8>, WeatherError> {
    if !bytes.starts_with(&[0x1f, 0x8b]) {
        return Ok(bytes);
    }
    let mut out = Vec::new();
    flate2::read::GzDecoder::new(bytes.as_slice())
        .take(cap as u64 + 1)
        .read_to_end(&mut out)
        .map_err(|_| WeatherError::BadResponse)?;
    if out.len() > cap {
        return Err(WeatherError::BadResponse);
    }
    Ok(out)
}

// ---- frames -----------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Frame {
    pub time: i64,
    pub path: String,
}

/// `/v2/radar/<hex id>`: the only path shape the tile host is asked for.
pub(crate) fn valid_frame_path(path: &str) -> bool {
    path.strip_prefix("/v2/radar/").is_some_and(|id| {
        !id.is_empty() && id.len() <= MAX_FRAME_PATH_ID && id.bytes().all(|byte| byte.is_ascii_hexdigit())
    })
}

pub(crate) fn is_png(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A])
}

/// RainViewer "Universal Blue" (scheme 2) rain colours, RGBA, dBZ 0..=64 (index == dBZ). The free tile API ignores the
/// scheme segment of the url, so tiles always arrive in this palette and are remapped here.
const UB_RAIN: [u32; 65] = [
    0x827b6949, 0x857d6a4e, 0x88806c54, 0x8b826d59, 0x8e856f5e, 0x92887164, 0x9e93756e, 0xaa9e7978,
    0xb6a97e82, 0xc2b4828c, 0xcec08796, 0xd2c48ba0, 0xd6c88faa, 0xdacc93b4, 0xded097be, 0x88ddeeff,
    0x6cd1ebff, 0x51c5e8ff, 0x36bae5ff, 0x1baee2ff, 0x00a3e0ff, 0x009ad5ff, 0x0091caff, 0x0088bfff,
    0x007fb4ff, 0x0077aaff, 0x0070a3ff, 0x00699cff, 0x006295ff, 0x005b8eff, 0x005588ff, 0x005180ff,
    0x004e78ff, 0x004a70ff, 0x004768ff, 0xffee00ff, 0xffe000ff, 0xffd200ff, 0xffc500ff, 0xffb700ff,
    0xffaa00ff, 0xff9f00ff, 0xff9500ff, 0xff8b00ff, 0xff8100ff, 0xff4400ff, 0xf23600ff, 0xe62800ff,
    0xd91b00ff, 0xcd0d00ff, 0xc10000ff, 0xa80000ff, 0x8f0000ff, 0x760000ff, 0x5d0000ff, 0xffaaffff,
    0xff9fffff, 0xff95ffff, 0xff8bffff, 0xff81ffff, 0xff77ffff, 0xff6cffff, 0xff62ffff, 0xff58ffff,
    0xff4effff,
];

/// Universal Blue snow colours, RGBA, dBZ -9..=74 (index == dBZ + 9).
const UB_SNOW: [u32; 84] = [
    0xceffff0c, 0xcdffff19, 0xccffff26, 0xcbffff33, 0xcbffff3f, 0xcaffff4c, 0xc9ffff59, 0xc8ffff66,
    0xc7ffff72, 0xc7ffff7f, 0xc6ffff8c, 0xc5ffff99, 0xc4ffffa5, 0xc3ffffb2, 0xc3ffffbf, 0xc2ffffcc,
    0xc1ffffd8, 0xc0ffffe5, 0xbffffff2, 0xbfffffff, 0xb8f8ffff, 0xb2f2ffff, 0xabebffff, 0xa5e5ffff,
    0x9fdfffff, 0x98d8ffff, 0x92d2ffff, 0x8bcbffff, 0x85c5ffff, 0x7fbfffff, 0x78b8ffff, 0x72b2ffff,
    0x6babffff, 0x65a5ffff, 0x5f9fffff, 0x5b9bffff, 0x5898ffff, 0x5595ffff, 0x5292ffff, 0x4f8fffff,
    0x4b8bffff, 0x4888ffff, 0x4585ffff, 0x4282ffff, 0x3f7fffff, 0x3b7bffff, 0x3878ffff, 0x3575ffff,
    0x3272ffff, 0x2f6fffff, 0x2b6bffff, 0x2868ffff, 0x2565ffff, 0x2262ffff, 0x1f5fffff, 0x1b5bffff,
    0x1858ffff, 0x1555ffff, 0x1252ffff, 0x0f4fffff, 0x0c4bffff, 0x0948ffff, 0x0645ffff, 0x0242ffff,
    0x003fffff, 0x003bffff, 0x0038ffff, 0x0035ffff, 0x0032ffff, 0x002fffff, 0x002bffff, 0x0028ffff,
    0x0025ffff, 0x0022ffff, 0x001fffff, 0x001bffff, 0x0018ffff, 0x0015ffff, 0x0012ffff, 0x000fffff,
    0x000cffff, 0x0009ffff, 0x0006ffff, 0x0002ffff,
];

/// Classic radar ramp: (dBZ, r, g, b, a). Linear between stops; steps at 34/35 dBZ are one dBZ wide.
const CLASSIC_RAIN: [(f32, [f32; 4]); 12] = [
    (0.0, [140.0, 220.0, 140.0, 64.0]),
    (14.0, [110.0, 210.0, 110.0, 160.0]),
    (15.0, [125.0, 228.0, 125.0, 205.0]),
    (25.0, [40.0, 180.0, 60.0, 235.0]),
    (34.0, [0.0, 120.0, 30.0, 255.0]),
    (35.0, [255.0, 238.0, 0.0, 255.0]),
    (40.0, [255.0, 190.0, 0.0, 255.0]),
    (45.0, [255.0, 130.0, 0.0, 255.0]),
    (50.0, [230.0, 0.0, 0.0, 255.0]),
    (55.0, [165.0, 0.0, 0.0, 255.0]),
    (60.0, [120.0, 0.0, 0.0, 255.0]),
    (65.0, [200.0, 0.0, 200.0, 255.0]),
];

fn classic_rain(dbz: f32) -> [f32; 4] {
    let dbz = dbz.clamp(0.0, 65.0);
    for pair in CLASSIC_RAIN.windows(2) {
        let (lo, hi) = (pair[0], pair[1]);
        if dbz <= hi.0 {
            let t = (dbz - lo.0) / (hi.0 - lo.0);
            return std::array::from_fn(|i| lo.1[i] + (hi.1[i] - lo.1[i]) * t);
        }
    }
    CLASSIC_RAIN[CLASSIC_RAIN.len() - 1].1
}

/// Snow: translucent pale blue rising to opaque white.
fn classic_snow(dbz: f32) -> [f32; 4] {
    let t = ((dbz + 9.0) / 59.0).clamp(0.0, 1.0);
    [150.0 + 105.0 * t, 200.0 + 55.0 * t, 255.0, 80.0 + 175.0 * t]
}

fn rgb_distance(a: u32, b: u32) -> u32 {
    let d = |shift: u32| ((a >> shift) & 0xff).abs_diff((b >> shift) & 0xff);
    let (r, g, bl) = (d(24), d(16), d(8));
    r * r + g * g + bl * bl
}

/// Nearest Universal Blue entry (rain wins ties) to a source pixel, then the classic colour for its dBZ.
fn recolour_pixel(src: [u8; 4]) -> [u8; 4] {
    if src[3] == 0 {
        return src;
    }
    let key = u32::from_be_bytes(src);
    let mut best = (u32::MAX, false, 0usize);
    for (i, &entry) in UB_RAIN.iter().enumerate() {
        let d = rgb_distance(key, entry);
        if d < best.0 {
            best = (d, false, i);
        }
    }
    for (i, &entry) in UB_SNOW.iter().enumerate() {
        let d = rgb_distance(key, entry);
        if d < best.0 {
            best = (d, true, i);
        }
    }
    let (_, snow, index) = best;
    let (entry_alpha, ramp) = if snow {
        ((UB_SNOW[index] & 0xff) as f32, classic_snow(index as f32 - 9.0))
    } else {
        ((UB_RAIN[index] & 0xff) as f32, classic_rain(index as f32))
    };
    // Smoothed tiles fade at the edges: keep that fade relative to the matched entry's own opacity.
    let fade = (f32::from(src[3]) / entry_alpha).min(1.0);
    [ramp[0] as u8, ramp[1] as u8, ramp[2] as u8, (ramp[3] * fade).round() as u8]
}

/// Largest radar tile (in pixels) the recolour will decode; anything bigger is passed through untouched.
const MAX_RECOLOUR_PIXELS: usize = 512 * 512;

fn try_recolour(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    let (width, height) = (reader.info().width, reader.info().height);
    let pixels = (width as usize).checked_mul(height as usize)?;
    if pixels == 0 || pixels > MAX_RECOLOUR_PIXELS {
        return None;
    }
    let mut buf = vec![0; reader.output_buffer_size()];
    let frame = reader.next_frame(&mut buf).ok()?;
    if frame.bit_depth != png::BitDepth::Eight {
        return None;
    }
    let data = &buf[..frame.buffer_size()];
    let mut rgba = Vec::with_capacity(pixels * 4);
    let mut memo: HashMap<u32, [u8; 4]> = HashMap::new();
    let mut push = |src: [u8; 4]| {
        let out = *memo.entry(u32::from_be_bytes(src)).or_insert_with(|| recolour_pixel(src));
        rgba.extend_from_slice(&out);
    };
    match frame.color_type {
        png::ColorType::Rgba => data.chunks_exact(4).for_each(|c| push([c[0], c[1], c[2], c[3]])),
        png::ColorType::Rgb => data.chunks_exact(3).for_each(|c| push([c[0], c[1], c[2], 255])),
        png::ColorType::GrayscaleAlpha => data.chunks_exact(2).for_each(|c| push([c[0], c[0], c[0], c[1]])),
        png::ColorType::Grayscale => data.iter().for_each(|&g| push([g, g, g, 255])),
        png::ColorType::Indexed => return None,
    }
    if rgba.len() != pixels * 4 {
        return None;
    }
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header().ok()?.write_image_data(&rgba).ok()?;
    Some(out)
}

/// Remaps a Universal Blue radar tile to the classic green-yellow-red palette. Undecodable input is returned unchanged.
pub(crate) fn recolour_radar_png(bytes: &[u8]) -> Vec<u8> {
    try_recolour(bytes).unwrap_or_else(|| {
        // No url or tile coordinates here: they are never logged.
        tracing::debug!("radar tile left in its original colours (undecodable, unsupported or oversized)");
        bytes.to_vec()
    })
}

/// [`recolour_radar_png`] off the async worker; a failed blocking task serves the original bytes.
async fn recolour_radar_png_blocking(bytes: Vec<u8>) -> Vec<u8> {
    let fallback = bytes.clone();
    match tauri::async_runtime::spawn_blocking(move || recolour_radar_png(&bytes)).await {
        Ok(out) => out,
        Err(_) => {
            tracing::debug!("radar recolour task failed; original tile served");
            fallback
        }
    }
}

/// The newest `max` frames with a valid path, oldest first.
pub(crate) fn latest_frames(past: &[Frame], max: usize) -> Vec<Frame> {
    let mut valid: Vec<Frame> = past.iter().filter(|frame| valid_frame_path(&frame.path)).cloned().collect();
    valid.sort_by_key(|frame| frame.time);
    let skip = valid.len().saturating_sub(max);
    valid.split_off(skip)
}

fn parse_index(body: &[u8]) -> Result<Vec<Frame>, WeatherError> {
    let root: Value = serde_json::from_slice(body).map_err(|_| WeatherError::BadResponse)?;
    let past = root
        .pointer("/radar/past")
        .and_then(Value::as_array)
        .ok_or(WeatherError::BadResponse)?;
    Ok(past
        .iter()
        .filter_map(|entry| {
            Some(Frame {
                time: entry.get("time")?.as_i64()?,
                path: entry.get("path")?.as_str()?.to_owned(),
            })
        })
        .collect())
}

// ---- network ----------------------------------------------------------------------------------

/// Streams a body, refusing anything over `cap` bytes. `None` is an upstream 404.
async fn fetch_optional(url: &str, cap: usize) -> Result<Option<Vec<u8>>, WeatherError> {
    let mut response = client()?
        .get(url)
        .header(reqwest::header::USER_AGENT, RADAR_USER_AGENT)
        .timeout(REQUEST_TIMEOUT)
        .send()
        .await
        .map_err(map_request_error)?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    if !response.status().is_success() || response.content_length().is_some_and(|length| length > cap as u64) {
        return Err(WeatherError::BadResponse);
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(map_request_error)? {
        body.extend_from_slice(&chunk);
        if body.len() > cap {
            return Err(WeatherError::BadResponse);
        }
    }
    Ok(Some(body))
}

async fn fetch_capped(url: &str, cap: usize) -> Result<Vec<u8>, WeatherError> {
    fetch_optional(url, cap).await?.ok_or(WeatherError::BadResponse)
}

/// In-memory cache with a byte budget and an entry budget; the oldest entries go first.
struct BudgetCache {
    entries: HashMap<String, CacheEntry>,
    bytes: usize,
    max_bytes: usize,
    max_entries: usize,
}

struct CacheEntry {
    stored: Instant,
    ttl: Duration,
    data: Vec<u8>,
}

impl BudgetCache {
    fn new(max_bytes: usize, max_entries: usize) -> Self {
        Self {
            entries: HashMap::new(),
            bytes: 0,
            max_bytes,
            max_entries,
        }
    }

    fn lookup(&mut self, key: &str) -> Option<Vec<u8>> {
        let fresh = self.entries.get(key).map(|entry| entry.stored.elapsed() < entry.ttl)?;
        if fresh {
            self.entries.get(key).map(|entry| entry.data.clone())
        } else {
            self.remove(key);
            None
        }
    }

    fn remove(&mut self, key: &str) {
        if let Some(entry) = self.entries.remove(key) {
            self.bytes -= entry.data.len();
        }
    }

    fn store(&mut self, key: &str, data: &[u8], ttl: Duration) {
        if data.len() > self.max_bytes {
            return;
        }
        self.remove(key);
        if self.entries.len() >= self.max_entries || self.bytes + data.len() > self.max_bytes {
            let expired: Vec<String> = self
                .entries
                .iter()
                .filter(|(_, entry)| entry.stored.elapsed() >= entry.ttl)
                .map(|(key, _)| key.clone())
                .collect();
            for key in expired {
                self.remove(&key);
            }
        }
        while !self.entries.is_empty() && (self.entries.len() >= self.max_entries || self.bytes + data.len() > self.max_bytes) {
            let Some(oldest) = self.entries.iter().min_by_key(|(_, entry)| entry.stored).map(|(key, _)| key.clone()) else {
                break;
            };
            self.remove(&oldest);
        }
        self.bytes += data.len();
        self.entries.insert(
            key.to_owned(),
            CacheEntry {
                stored: Instant::now(),
                ttl,
                data: data.to_vec(),
            },
        );
    }
}

fn ofm_cache() -> &'static Mutex<BudgetCache> {
    static CACHE: OnceLock<Mutex<BudgetCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(BudgetCache::new(OFM_CACHE_BYTES, OFM_CACHE_ENTRIES)))
}

fn rv_cache() -> &'static Mutex<BudgetCache> {
    static CACHE: OnceLock<Mutex<BudgetCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(BudgetCache::new(RV_CACHE_BYTES, RV_CACHE_ENTRIES)))
}

/// The resource bytes, from the host's cache or its upstream. The locks are never held across an await.
async fn load_resource(resource: &MapResource) -> Result<Vec<u8>, WeatherError> {
    let url = resource.upstream_url();
    let cache = match resource {
        MapResource::Radar { .. } => rv_cache(),
        _ => ofm_cache(),
    };
    if let Some(hit) = cache.lock().ok().and_then(|mut guard| guard.lookup(&url)) {
        return Ok(hit);
    }
    // Single-flight: identical in-flight upstream urls share one fetch. The std lock is released before any await.
    let flight = {
        let Ok(mut flights) = in_flight().lock() else {
            return fetch_resource(resource.clone(), url).await.map(|bytes| (*bytes).clone());
        };
        match flights.get(&url) {
            Some(existing) => existing.clone(),
            None => {
                // The fetch runs detached so it finishes (releasing its permit, filling the cache and clearing its own
                // registry entry) even when every awaiter is dropped. The registry lock is held across this sync spawn only.
                let (task_resource, task_url) = (resource.clone(), url.clone());
                let task = tauri::async_runtime::spawn(async move {
                    let result = fetch_resource(task_resource, task_url.clone()).await;
                    if let Ok(mut registry) = in_flight().lock() {
                        registry.remove(&task_url);
                    }
                    result
                });
                let created: Flight = async move { task.await.unwrap_or(Err(WeatherError::Offline)) }
                    .boxed()
                    .shared();
                flights.insert(url.clone(), created.clone());
                created
            }
        }
    };
    flight.await.map(|bytes| (*bytes).clone())
}

type FlightResult = Result<Arc<Vec<u8>>, WeatherError>;
type Flight = Shared<BoxFuture<'static, FlightResult>>;

/// Registry of upstream fetches in progress, keyed by upstream url.
fn in_flight() -> &'static Mutex<HashMap<String, Flight>> {
    static IN_FLIGHT: OnceLock<Mutex<HashMap<String, Flight>>> = OnceLock::new();
    IN_FLIGHT.get_or_init(|| Mutex::new(HashMap::new()))
}

/// One upstream fetch behind the host gate; stores the result in the host cache.
async fn fetch_resource(resource: MapResource, url: String) -> FlightResult {
    let (cache, gate) = match resource {
        MapResource::Radar { .. } => (rv_cache(), &RV_GATE),
        _ => (ofm_cache(), &OFM_GATE),
    };
    let permit = tokio::time::timeout(PERMIT_WAIT_TIMEOUT, gate.acquire())
        .await
        .map_err(|_| WeatherError::Timeout)?
        .map_err(|_| WeatherError::Offline)?;
    let bytes = match fetch_optional(&url, resource.fetch_cap()).await {
        Ok(Some(body)) => body,
        // A tile the provider does not have is an empty tile, not an error; it is cached briefly so panning does not refetch it.
        Ok(None) if matches!(resource, MapResource::Tile { .. }) => {
            if let Ok(mut guard) = cache.lock() {
                guard.store(&url, &[], EMPTY_TILE_TTL);
            }
            return Ok(Arc::new(Vec::new()));
        }
        Ok(None) => return Err(WeatherError::BadResponse),
        Err(error) => return Err(error),
    };
    let bytes = match resource {
        MapResource::Planet => rewrite_tilejson(&bytes)?,
        MapResource::Tile { .. } => inflate_tile(bytes, MAX_VECTOR_TILE_INFLATED)?,
        MapResource::Glyphs { .. } => bytes,
        MapResource::Radar { .. } if is_png(&bytes) => {
            // The upstream slot is free once the bytes are in; recolouring must not hold it.
            drop(permit);
            recolour_radar_png_blocking(bytes).await
        }
        MapResource::Radar { .. } => return Err(WeatherError::BadResponse),
    };
    if let Ok(mut guard) = cache.lock() {
        guard.store(&url, &bytes, resource.ttl());
    }
    Ok(Arc::new(bytes))
}

/// Frame list from the RainViewer index, cached briefly so repeated opens do not refetch it.
/// Only successful, non-empty parses are cached; the lock is never held across an await.
async fn cached_frames() -> Result<Vec<Frame>, WeatherError> {
    static INDEX_CACHE: Mutex<Option<(Instant, Vec<Frame>)>> = Mutex::new(None);
    if let Ok(guard) = INDEX_CACHE.lock() {
        if let Some((at, frames)) = guard.as_ref() {
            if at.elapsed() < INDEX_CACHE_TTL {
                return Ok(frames.clone());
            }
        }
    }
    let index = fetch_capped(INDEX_URL, MAX_INDEX_BYTES).await?;
    let frames = latest_frames(&parse_index(&index)?, MAX_FRAMES);
    if !frames.is_empty() {
        if let Ok(mut guard) = INDEX_CACHE.lock() {
            *guard = Some((Instant::now(), frames.clone()));
        }
    }
    Ok(frames)
}

// ---- commands ---------------------------------------------------------------------------------

/// The newest radar frames (oldest first) as `{ time, id }`. Island panel only; no arguments, no coordinates.
#[tauri::command]
#[specta::specta]
pub async fn weather_radar_frames(window: WebviewWindow, app: AppHandle) -> Result<Vec<RadarFrameRef>, IpcError> {
    crate::ipc::policy::authorize(&window, "weather_radar_frames")?;
    crate::graceful_exit::while_running(&app, || ()).map_err(|_| WeatherError::ShuttingDown.to_ipc())?;
    let frames = cached_frames().await?;
    Ok(frames
        .iter()
        .filter_map(|frame| {
            Some(RadarFrameRef {
                time: u32::try_from(frame.time).ok()?,
                id: frame.path.strip_prefix("/v2/radar/")?.to_owned(),
            })
        })
        .collect())
}

/// Bytes of one `jsmap://` map resource for the island panel's renderer.
#[tauri::command]
pub async fn weather_map_resource(window: WebviewWindow, app: AppHandle, url: String) -> Result<tauri::ipc::Response, IpcError> {
    crate::ipc::policy::authorize(&window, "weather_map_resource")?;
    crate::graceful_exit::while_running(&app, || ()).map_err(|_| WeatherError::ShuttingDown.to_ipc())?;
    let resource = parse_map_resource(&url)?;
    let bytes = load_resource(&resource).await?;
    Ok(tauri::ipc::Response::new(bytes))
}

#[cfg(test)]
#[path = "weather_radar_tests.rs"]
mod tests;
