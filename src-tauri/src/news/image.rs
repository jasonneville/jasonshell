//! The `news_image` byte proxy (plan 5.2, 5.4, 8.3): opaque image ids map in memory to an allowlisted https URL; the
//! renderer never names a URL. Rust fetches with no cookies from the outlet's `image_hosts`, checks the bytes (sniffed
//! type, header-only dimensions, size caps) and returns them unchanged for the renderer to show as a `blob:` URL.
//! Nothing here is logged or written to disk.

use super::feed::{hex16, validate_url};
use super::outlets::{self, Outlet};
use super::NewsError;
use crate::sync_ext::LockExt;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

pub(crate) const MAX_IMAGE_BYTES: usize = 3 * 1024 * 1024;
pub(crate) const MAX_FAVICON_BYTES: usize = 64 * 1024;
pub(crate) const MAX_DIMENSION: u32 = 4096;
pub(crate) const MAX_PIXELS: u64 = 16_000_000;
const MAX_REGISTERED: usize = 4096;
const MAX_CACHED_IMAGES: usize = 48;
const MAX_CACHED_BYTES: usize = 24 * 1024 * 1024;
const IMAGE_CONCURRENCY: usize = 4;

static IMAGE_GATE: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(IMAGE_CONCURRENCY);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Jpeg,
    Png,
    Webp,
    Gif,
    Ico,
}

/// The image type by magic bytes; the server's `Content-Type` is never trusted.
pub(crate) fn sniff(bytes: &[u8]) -> Option<Kind> {
    if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some(Kind::Jpeg)
    } else if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]) {
        Some(Kind::Png)
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some(Kind::Gif)
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some(Kind::Webp)
    } else if bytes.starts_with(&[0, 0, 1, 0]) {
        Some(Kind::Ico)
    } else {
        None
    }
}

fn be16(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from(u16::from_be_bytes([
        *bytes.get(at)?,
        *bytes.get(at + 1)?,
    ])))
}

fn le16(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from(u16::from_le_bytes([
        *bytes.get(at)?,
        *bytes.get(at + 1)?,
    ])))
}

fn le24(bytes: &[u8], at: usize) -> Option<u32> {
    Some(
        u32::from(*bytes.get(at)?)
            | u32::from(*bytes.get(at + 1)?) << 8
            | u32::from(*bytes.get(at + 2)?) << 16,
    )
}

fn jpeg_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    let mut at = 2;
    while at + 4 <= bytes.len() {
        if bytes[at] != 0xff {
            return None;
        }
        let marker = bytes[at + 1];
        if marker == 0xff {
            at += 1;
            continue;
        }
        // Standalone markers carry no length.
        if marker == 0x01 || (0xd0..=0xd8).contains(&marker) {
            at += 2;
            continue;
        }
        if marker == 0xd9 || marker == 0xda {
            return None;
        }
        let length = be16(bytes, at + 2)? as usize;
        if length < 2 {
            return None;
        }
        if matches!(marker, 0xc0..=0xcf) && !matches!(marker, 0xc4 | 0xc8 | 0xcc) {
            return Some((be16(bytes, at + 7)?, be16(bytes, at + 5)?));
        }
        at += 2 + length;
    }
    None
}

fn webp_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    match bytes.get(12..16)? {
        b"VP8 " => {
            if bytes.get(23..26)? != [0x9d, 0x01, 0x2a] {
                return None;
            }
            Some((le16(bytes, 26)? & 0x3fff, le16(bytes, 28)? & 0x3fff))
        }
        b"VP8L" => {
            if *bytes.get(20)? != 0x2f {
                return None;
            }
            let bits = u32::from_le_bytes([
                *bytes.get(21)?,
                *bytes.get(22)?,
                *bytes.get(23)?,
                *bytes.get(24)?,
            ]);
            Some(((bits & 0x3fff) + 1, ((bits >> 14) & 0x3fff) + 1))
        }
        b"VP8X" => Some((le24(bytes, 24)? + 1, le24(bytes, 27)? + 1)),
        _ => None,
    }
}

/// Width and height from the header alone; `None` when the header is unreadable (and for icons, which are not sized).
pub(crate) fn dimensions(bytes: &[u8], kind: Kind) -> Option<(u32, u32)> {
    match kind {
        Kind::Png => {
            if bytes.get(12..16)? != b"IHDR" {
                return None;
            }
            let word = |at: usize| {
                Some(u32::from_be_bytes([
                    *bytes.get(at)?,
                    *bytes.get(at + 1)?,
                    *bytes.get(at + 2)?,
                    *bytes.get(at + 3)?,
                ]))
            };
            Some((word(16)?, word(20)?))
        }
        Kind::Gif => Some((le16(bytes, 6)?, le16(bytes, 8)?)),
        Kind::Jpeg => jpeg_dimensions(bytes),
        Kind::Webp => webp_dimensions(bytes),
        Kind::Ico => None,
    }
}

/// Accepts jpeg, png, webp and gif (icons only for a favicon) up to 4096 x 4096 and 16 MP; anything else is a bad
/// response. The bytes are never re-encoded.
pub(crate) fn validate(bytes: &[u8], favicon: bool) -> Result<Kind, NewsError> {
    let kind = sniff(bytes).ok_or(NewsError::BadResponse)?;
    if kind == Kind::Ico {
        return if favicon {
            Ok(kind)
        } else {
            Err(NewsError::BadResponse)
        };
    }
    let (width, height) = dimensions(bytes, kind).ok_or(NewsError::BadResponse)?;
    if width == 0
        || height == 0
        || width > MAX_DIMENSION
        || height > MAX_DIMENSION
        || u64::from(width) * u64::from(height) > MAX_PIXELS
    {
        return Err(NewsError::BadResponse);
    }
    Ok(kind)
}

// ---- registry ---------------------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct Entry {
    outlet: &'static Outlet,
    /// The URL fetched first (the upgraded one for a thumbnail).
    url: String,
    /// The validated URL as the feed or page gave it; the fallback when the upgraded one fails.
    original: String,
    favicon: bool,
}

#[derive(Default)]
struct Registry {
    entries: HashMap<String, Entry>,
    order: VecDeque<String>,
}

static REGISTRY: Mutex<Option<Registry>> = Mutex::new(None);

fn registry() -> std::sync::MutexGuard<'static, Option<Registry>> {
    REGISTRY.lock_or_recover()
}

fn image_id(outlet: &Outlet, url: &str, favicon: bool) -> String {
    let mut hasher = Sha256::new();
    hasher.update(if favicon { b"icon:" } else { b"imag:" });
    hasher.update(outlet.id.as_bytes());
    hasher.update(b"\0");
    hasher.update(url.as_bytes());
    hex16(&hasher.finalize())
}

fn allowed_hosts(outlet: &Outlet, favicon: bool) -> Vec<&'static str> {
    let mut hosts = outlet.image_hosts.to_vec();
    if favicon {
        hosts.extend_from_slice(outlet.article_hosts);
    }
    hosts
}

const BBC_TARGET_WIDTH: u32 = 976;
const GUARDIAN_TARGET_WIDTH: u32 = 1200;

/// Asks the same host for a larger rendition of a known thumbnail URL; everything else (other hosts, signed URLs,
/// unparseable input) is returned unchanged. The scheme, host and path shape never change.
pub(crate) fn upgrade_image_url(url: &str) -> String {
    upgraded(url).unwrap_or_else(|| url.to_owned())
}

fn upgraded(url: &str) -> Option<String> {
    let rest = url.strip_prefix("https://")?;
    let authority_end = rest.find(['/', '?', '#'])?;
    let (host, tail) = rest.split_at(authority_end);
    if host.eq_ignore_ascii_case("ichef.bbci.co.uk") {
        let (path, suffix) = tail.split_at(tail.find(['?', '#']).unwrap_or(tail.len()));
        // A size segment is purely numeric and sits within the first few segments (`/news/240/`, `/ace/standard/240/`).
        let mut segments: Vec<&str> = path.split('/').collect();
        let slot = segments
            .iter()
            .enumerate()
            .skip(2)
            .take(3)
            .find(|(_, segment)| {
                (2..=4).contains(&segment.len())
                    && segment.bytes().all(|byte| byte.is_ascii_digit())
            })
            .map(|(index, _)| index)?;
        let size = segments[slot].parse::<u32>().ok()?;
        if size >= BBC_TARGET_WIDTH {
            return None;
        }
        let target = BBC_TARGET_WIDTH.to_string();
        segments[slot] = &target;
        return Some(format!("https://{host}{}{suffix}", segments.join("/")));
    }
    if host.eq_ignore_ascii_case("i.guim.co.uk") {
        let (before_fragment, fragment) = tail.split_at(tail.find('#').unwrap_or(tail.len()));
        let (path, query) = before_fragment.split_once('?')?;
        let mut params: Vec<String> = query.split('&').map(str::to_owned).collect();
        // A `s=` signature covers the other parameters: a signed URL is never edited.
        if params.iter().any(|param| param.starts_with("s=")) {
            return None;
        }
        let param = params
            .iter_mut()
            .find(|param| param.starts_with("width="))?;
        let width = param["width=".len()..].parse::<u32>().ok()?;
        if width >= GUARDIAN_TARGET_WIDTH {
            return None;
        }
        *param = format!("width={GUARDIAN_TARGET_WIDTH}");
        return Some(format!(
            "https://{host}{path}?{}{fragment}",
            params.join("&")
        ));
    }
    None
}

/// Registers an image URL of `outlet` and returns its opaque id; `None` unless it is https on one of the outlet's image
/// hosts (a favicon may also sit on an article host). A non-favicon URL is first upgraded to a larger rendition.
pub(crate) fn register(outlet: &'static Outlet, url: &str, favicon: bool) -> Option<String> {
    let hosts = allowed_hosts(outlet, favicon);
    // Normalise first (scheme case, http to https), then upgrade, then validate the result again.
    let original = validate_url(url, &hosts)?;
    let valid = if favicon {
        original.clone()
    } else {
        validate_url(&upgrade_image_url(&original.link), &hosts).unwrap_or_else(|| original.clone())
    };
    let id = image_id(outlet, &valid.link, favicon);
    let mut guard = registry();
    let registry = guard.get_or_insert_with(Registry::default);
    if !registry.entries.contains_key(&id) {
        if registry.order.len() >= MAX_REGISTERED {
            if let Some(oldest) = registry.order.pop_front() {
                registry.entries.remove(&oldest);
            }
        }
        registry.order.push_back(id.clone());
        registry.entries.insert(
            id.clone(),
            Entry {
                outlet,
                url: valid.link,
                original: original.link,
                favicon,
            },
        );
    }
    Some(id)
}

/// The outlet favicon's id (registered from the outlet's constant icon URL).
pub(crate) fn register_favicon(outlet: &'static Outlet) -> Option<String> {
    register(outlet, outlet.icon_url, true)
}

pub(crate) fn clear() {
    *registry() = None;
    with_cache(|cache| *cache = ImageCache::default());
}

// ---- byte cache -------------------------------------------------------------------------------------

#[derive(Default)]
struct ImageCache {
    entries: HashMap<String, Arc<Vec<u8>>>,
    order: VecDeque<String>,
    bytes: usize,
}

static CACHE: Mutex<Option<ImageCache>> = Mutex::new(None);

fn with_cache<R>(work: impl FnOnce(&mut ImageCache) -> R) -> R {
    let mut guard = CACHE.lock_or_recover();
    work(guard.get_or_insert_with(ImageCache::default))
}

fn remember(id: &str, bytes: Arc<Vec<u8>>) {
    with_cache(|cache| {
        if cache.entries.contains_key(id) || bytes.len() > MAX_CACHED_BYTES {
            return;
        }
        while cache.order.len() >= MAX_CACHED_IMAGES || cache.bytes + bytes.len() > MAX_CACHED_BYTES
        {
            let Some(oldest) = cache.order.pop_front() else {
                break;
            };
            if let Some(removed) = cache.entries.remove(&oldest) {
                cache.bytes -= removed.len();
            }
        }
        cache.bytes += bytes.len();
        cache.order.push_back(id.to_owned());
        cache.entries.insert(id.to_owned(), bytes);
    });
}

/// The bytes of one registered image. `NotFound` for an unknown id; the fetch is limited to the outlet's image hosts,
/// four at a time.
pub(crate) async fn load(id: &str) -> Result<Vec<u8>, NewsError> {
    if let Some(hit) = with_cache(|cache| cache.entries.get(id).cloned()) {
        return Ok(hit.as_ref().clone());
    }
    let entry = registry()
        .as_ref()
        .and_then(|registry| registry.entries.get(id).cloned())
        .ok_or(NewsError::NotFound)?;
    // The host check is repeated at fetch time: the registry is only a convenience, never the authority.
    if outlets::outlet(entry.outlet.id).is_none()
        || validate_url(&entry.url, &allowed_hosts(entry.outlet, entry.favicon)).is_none()
    {
        return Err(NewsError::NotFound);
    }
    let _permit = IMAGE_GATE
        .acquire()
        .await
        .map_err(|_| NewsError::ShuttingDown)?;
    let cap = if entry.favicon {
        MAX_FAVICON_BYTES
    } else {
        MAX_IMAGE_BYTES
    };
    let body = match fetch_checked(&entry.url, cap, entry.favicon).await {
        Ok(body) => body,
        Err(error) => {
            let Some(original) = fallback_url(
                &entry.url,
                &entry.original,
                entry.outlet,
                entry.favicon,
                &error,
            ) else {
                return Err(error);
            };
            fetch_checked(&original, cap, entry.favicon).await?
        }
    };
    remember(id, Arc::new(body.clone()));
    Ok(body)
}

/// One fetch with the status and byte checks applied.
async fn fetch_checked(url: &str, cap: usize, favicon: bool) -> Result<Vec<u8>, NewsError> {
    let fetched = super::fetch_bytes(url, cap).await?;
    if !fetched.is_success() {
        return Err(if fetched.status == 404 || fetched.status == 410 {
            NewsError::NotFound
        } else {
            NewsError::BadResponse
        });
    }
    validate(&fetched.body, favicon)?;
    Ok(fetched.body)
}

/// The original URL to retry once when the upgraded one is missing or unusable; `None` when there is nothing different
/// to try or the failure is not about the image itself (offline, timeout). Re-validated against the allowlist.
pub(crate) fn fallback_url(
    url: &str,
    original: &str,
    outlet: &Outlet,
    favicon: bool,
    error: &NewsError,
) -> Option<String> {
    if !matches!(error, NewsError::NotFound | NewsError::BadResponse) || original == url {
        return None;
    }
    validate_url(original, &allowed_hosts(outlet, favicon)).map(|valid| valid.link)
}
