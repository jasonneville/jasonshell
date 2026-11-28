//! Local custom (Google) fonts: SEC-09.
//!
//! The webviews never talk to Google. Settings "Install font" asks this module to download the font once
//! into `%LOCALAPPDATA%\JasonShell\fonts\<id>\` and the webview then loads it from the local `font` URI scheme
//! (`http://font.localhost/<id>/font.css`), so the CSP carries no remote origin.
//!
//! * Only the normalized `https://fonts.googleapis.com/css2?family=...&display=swap` form is accepted.
//! * The fetched stylesheet may reference fonts only as `url(https://fonts.gstatic.com/...)` with a font extension;
//!   anything else (an `@import`, another host, a data URL, an escape) fails the whole install.
//! * Caps: stylesheet 256 KiB, 64 font files, 4 MiB per file, 24 MiB in total. Every cap is enforced on the bytes
//!   returned by the fetcher, whatever the fetcher does.
//! * The install is staged in a sibling directory and renamed into place: a failure leaves nothing behind.
//! * [`serve`] answers `GET|HEAD /<32 hex id>/font.css` and `/<32 hex id>/<64 hex>.<font ext>`; any other path is 404.

use crate::ipc::IpcError;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, SystemTime};
use tauri::http::{header, Method, Response, StatusCode};
use tauri::{Builder, Runtime};

pub(crate) const FONT_ORIGIN: &str = "http://font.localhost";
const SCHEME: &str = "font";
const CSS_HOST: &str = "fonts.googleapis.com";
const FONT_HOST: &str = "fonts.gstatic.com";
const CSS_FILE: &str = "font.css";
const MAX_CSS_URL_BYTES: usize = 2048;
const MAX_CSS_BYTES: usize = 256 * 1024;
const MAX_FONT_FILES: usize = 64;
const MAX_FONT_BYTES: usize = 4 * 1024 * 1024;
const MAX_TOTAL_BYTES: usize = 24 * 1024 * 1024;
const FONT_EXTENSIONS: [(&str, &str); 4] = [
    ("woff2", "font/woff2"),
    ("woff", "font/woff"),
    ("ttf", "font/ttf"),
    ("otf", "font/otf"),
];
const MAX_SAVED_FONTS: usize = 24;
/// A staging directory older than this belongs to a crashed install, not a running one.
const STALE_STAGING_AGE: Duration = Duration::from_secs(10 * 60);
const IMMUTABLE_CACHE: &str = "public, max-age=31536000, immutable";

type Reply = Response<Cow<'static, [u8]>>;

/// Downloads one URL. Implementations should read at most `max_bytes + 1` bytes; the module enforces the
/// caps itself on whatever comes back.
pub(crate) trait FontFetcher {
    fn fetch(&self, url: &str, max_bytes: usize) -> Result<Vec<u8>, String>;
}

#[derive(Debug)]
pub(crate) enum InstallError {
    Invalid(String),
    Fetch(String),
    Io(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub(crate) struct InstalledFont {
    pub(crate) id: String,
    pub(crate) css_href: String,
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// First 128 bits of SHA-256 of the css URL, lowercase hex (32 characters).
pub(crate) fn font_id(css_url: &str) -> String {
    hex(&Sha256::digest(css_url.as_bytes())[..16])
}

fn is_lower_hex(text: &str, len: usize) -> bool {
    text.len() == len
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn installed(id: String) -> InstalledFont {
    InstalledFont {
        css_href: format!("{FONT_ORIGIN}/{id}/{CSS_FILE}"),
        id,
    }
}

// ---- css url validation ------------------------------------------------------------------------

/// `family` value as `URLSearchParams` writes it: unreserved characters and uppercase `%XX` escapes that do
/// not decode to a control character.
fn is_valid_family(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.is_empty() {
        return false;
    }
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte == b'%' {
            let Some(pair) = bytes.get(index + 1..index + 3) else {
                return false;
            };
            let hex_digit = |b: u8| b.is_ascii_digit() || (b'A'..=b'F').contains(&b);
            if !pair.iter().all(|b| hex_digit(*b)) {
                return false;
            }
            let Ok(decoded) = u8::from_str_radix(std::str::from_utf8(pair).unwrap_or("00"), 16)
            else {
                return false;
            };
            if decoded < 0x20 || decoded == 0x7f {
                return false;
            }
            index += 3;
        } else if byte.is_ascii_alphanumeric() || b"*-._".contains(&byte) {
            index += 1;
        } else {
            return false;
        }
    }
    true
}

fn validate_css_url(css_url: &str) -> Result<(), InstallError> {
    let invalid =
        || InstallError::Invalid("That font link is not a supported Google Fonts URL".into());
    if css_url.len() > MAX_CSS_URL_BYTES {
        return Err(invalid());
    }
    let prefix = format!("https://{CSS_HOST}/css2?");
    let query = css_url.strip_prefix(prefix.as_str()).ok_or_else(invalid)?;
    let families = query.strip_suffix("&display=swap").ok_or_else(invalid)?;
    let mut count = 0;
    for part in families.split('&') {
        let value = part.strip_prefix("family=").ok_or_else(invalid)?;
        if !is_valid_family(value) {
            return Err(invalid());
        }
        count += 1;
    }
    if count == 0 {
        return Err(invalid());
    }
    Ok(())
}

// ---- css rewrite -------------------------------------------------------------------------------

/// The font extension of an allowed `https://fonts.gstatic.com/...` URL, or `None`.
fn font_extension(url: &str) -> Option<&'static str> {
    let rest = url.strip_prefix("https://fonts.gstatic.com/")?;
    if rest.is_empty()
        || !rest
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-/~".contains(&b))
        || rest
            .split('/')
            .any(|segment| segment.is_empty() || segment == "." || segment == "..")
    {
        return None;
    }
    let last = rest.rsplit('/').next()?;
    let extension = last.rsplit_once('.')?.1;
    FONT_EXTENSIONS
        .iter()
        .find(|(known, _)| *known == extension)
        .map(|(known, _)| *known)
}

/// One `url(...)` occurrence: byte range in the stylesheet plus the (validated) font URL inside.
struct UrlRef<'a> {
    start: usize,
    end: usize,
    url: &'a str,
}

fn find_font_urls(css: &str) -> Result<Vec<UrlRef<'_>>, InstallError> {
    let invalid =
        |why: &str| InstallError::Invalid(format!("The font stylesheet is not allowed: {why}"));
    let lower = css.to_ascii_lowercase();
    if lower.contains("@import") || lower.contains("image-set(") || css.contains('\\') {
        return Err(invalid("imports and escapes are not supported"));
    }
    let mut refs = Vec::new();
    let mut from = 0;
    while let Some(offset) = lower[from..].find("url(") {
        let start = from + offset;
        if &css[start..start + 4] != "url(" {
            return Err(invalid("unexpected url form"));
        }
        let body_start = start + 4;
        let rest = &css[body_start..];
        let (url, consumed) = match rest.chars().next() {
            Some(quote @ ('\'' | '"')) => {
                let inner = &rest[1..];
                let close = inner
                    .find(quote)
                    .ok_or_else(|| invalid("unterminated url"))?;
                if !inner[close + 1..].starts_with(')') {
                    return Err(invalid("unexpected url form"));
                }
                (&inner[..close], 1 + close + 1 + 1)
            }
            _ => {
                let close = rest.find(')').ok_or_else(|| invalid("unterminated url"))?;
                (&rest[..close], close + 1)
            }
        };
        if font_extension(url).is_none() {
            return Err(invalid(
                "only https://fonts.gstatic.com font files are allowed",
            ));
        }
        let end = body_start + consumed;
        refs.push(UrlRef { start, end, url });
        from = end;
    }
    if refs.is_empty() {
        return Err(invalid("it references no font file"));
    }
    Ok(refs)
}

// ---- install -----------------------------------------------------------------------------------

static STAGING_COUNTER: AtomicU32 = AtomicU32::new(0);

/// Removes the staging directory unless the install committed.
struct Staging(PathBuf);

impl Drop for Staging {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn io_error(context: &str, error: std::io::Error) -> InstallError {
    InstallError::Io(format!("{context}: {error}"))
}

fn fetch_capped(
    fetcher: &dyn FontFetcher,
    url: &str,
    max: usize,
    what: &str,
) -> Result<Vec<u8>, InstallError> {
    let bytes = fetcher.fetch(url, max).map_err(InstallError::Fetch)?;
    if bytes.len() > max {
        return Err(InstallError::Invalid(format!("The {what} is too large")));
    }
    Ok(bytes)
}

/// Installs the font for `css_url` below `root` (`root/<id>/`), downloading through `fetcher`.
/// A complete installed font (`font.css` plus every non-empty file it references) is returned without any fetch.
pub(crate) fn install_with(
    root: &Path,
    css_url: &str,
    fetcher: &dyn FontFetcher,
) -> Result<InstalledFont, InstallError> {
    validate_css_url(css_url)?;
    let id = font_id(css_url);
    let target = root.join(&id);
    if is_installed(&target, &id) {
        return Ok(installed(id));
    }
    sweep_stale_staging(root, STALE_STAGING_AGE);

    let css_bytes = fetch_capped(fetcher, css_url, MAX_CSS_BYTES, "font stylesheet")?;
    let css = String::from_utf8(css_bytes)
        .map_err(|_| InstallError::Invalid("The font stylesheet is not valid UTF-8".into()))?;
    let refs = find_font_urls(&css)?;

    let mut unique: Vec<&str> = Vec::new();
    for reference in &refs {
        if !unique.contains(&reference.url) {
            unique.push(reference.url);
        }
    }
    if unique.len() > MAX_FONT_FILES {
        return Err(InstallError::Invalid(
            "The font needs too many files".into(),
        ));
    }

    let mut names: HashMap<&str, String> = HashMap::new();
    let mut files: HashMap<String, Vec<u8>> = HashMap::new();
    let mut total = 0usize;
    for url in unique {
        let bytes = fetch_capped(fetcher, url, MAX_FONT_BYTES, "font file")?;
        if bytes.is_empty() {
            return Err(InstallError::Invalid("A font file is empty".into()));
        }
        total += bytes.len();
        if total > MAX_TOTAL_BYTES {
            return Err(InstallError::Invalid("The font is too large".into()));
        }
        let extension = font_extension(url).unwrap_or("woff2");
        let name = format!("{}.{extension}", hex(&Sha256::digest(&bytes)));
        names.insert(url, name.clone());
        files.insert(name, bytes);
    }

    let mut rewritten = String::with_capacity(css.len());
    let mut last = 0;
    for reference in &refs {
        rewritten.push_str(&css[last..reference.start]);
        let name = names.get(reference.url).map(String::as_str).unwrap_or("");
        let _ = write!(rewritten, "url({FONT_ORIGIN}/{id}/{name})");
        last = reference.end;
    }
    rewritten.push_str(&css[last..]);

    fs::create_dir_all(root).map_err(|error| io_error("create fonts directory", error))?;
    let staging_path = root.join(staging_name(&id, ""));
    let _ = fs::remove_dir_all(&staging_path);
    fs::create_dir(&staging_path).map_err(|error| io_error("create staging directory", error))?;
    let staging = Staging(staging_path);
    for (name, bytes) in &files {
        write_synced(&staging.0.join(name), bytes)
            .map_err(|error| io_error("write font file", error))?;
    }
    write_synced(&staging.0.join(CSS_FILE), rewritten.as_bytes())
        .map_err(|error| io_error("write font stylesheet", error))?;

    commit(root, &staging.0, &target, &id)?;
    Ok(installed(id))
}

fn write_synced(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut file = fs::File::create(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

fn staging_name(id: &str, tag: &str) -> String {
    format!(
        ".staging-{tag}{id}-{}-{}",
        std::process::id(),
        STAGING_COUNTER.fetch_add(1, Ordering::Relaxed)
    )
}

/// True when `font.css` exists and every local font url it references is a non-empty file next to it.
fn is_installed(dir: &Path, id: &str) -> bool {
    let Ok(css) = fs::read_to_string(dir.join(CSS_FILE)) else {
        return false;
    };
    let prefix = format!("url({FONT_ORIGIN}/{id}/");
    let mut count = 0;
    for part in css.split(prefix.as_str()).skip(1) {
        let name = part.split(')').next().unwrap_or("");
        if !matches!(classify_name(name), Some((_, _, true))) {
            return false;
        }
        match fs::metadata(dir.join(name)) {
            Ok(meta) if meta.is_file() && meta.len() > 0 => count += 1,
            _ => return false,
        }
    }
    count > 0
}

/// Removes `.staging-*` entries older than `max_age` (leftovers of a crashed install). A younger one may
/// belong to a concurrent install and is kept.
pub(crate) fn sweep_stale_staging(root: &Path, max_age: Duration) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    let now = SystemTime::now();
    for entry in entries.flatten() {
        if !entry.file_name().to_string_lossy().starts_with(".staging-") {
            continue;
        }
        let age = entry
            .metadata()
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|modified| now.duration_since(modified).ok());
        if age.is_some_and(|age| age >= max_age) {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

/// Moves the complete staging directory into place. A concurrent install of the same font that already
/// completed wins (its result is identical); only an incomplete leftover is replaced, by moving it aside first
/// (and putting it back if it turns out to have completed meanwhile).
fn commit(root: &Path, staging: &Path, target: &Path, id: &str) -> Result<(), InstallError> {
    if fs::rename(staging, target).is_ok() || is_installed(target, id) {
        return Ok(());
    }
    if target.exists() {
        let aside = root.join(staging_name(id, "stale-"));
        fs::rename(target, &aside).map_err(|error| io_error("replace stale font", error))?;
        if is_installed(&aside, id) && fs::rename(&aside, target).is_ok() {
            return Ok(());
        }
        let _ = fs::remove_dir_all(&aside).or_else(|_| fs::remove_file(&aside));
    }
    match fs::rename(staging, target) {
        Ok(()) => Ok(()),
        Err(_) if is_installed(target, id) => Ok(()),
        Err(error) => Err(io_error("install font", error)),
    }
}

/// `cssUrl` of every saved custom font in a `preferences` value that passes the install validation.
pub(crate) fn saved_css_urls(preferences: &serde_json::Value) -> Vec<String> {
    let mut urls: Vec<String> = Vec::new();
    let Some(fonts) = preferences
        .get("customFonts")
        .and_then(|fonts| fonts.as_array())
    else {
        return urls;
    };
    for font in fonts.iter().take(MAX_SAVED_FONTS) {
        let Some(url) = font.get("cssUrl").and_then(|url| url.as_str()) else {
            continue;
        };
        if validate_css_url(url).is_ok() && !urls.iter().any(|known| known == url) {
            urls.push(url.to_string());
        }
    }
    urls
}

/// Installs each saved font that is not (completely) installed yet, one attempt each. `keep_going` is asked
/// before every font (graceful exit stops the pass). Returns how many fonts were installed.
pub(crate) fn install_missing(
    root: &Path,
    css_urls: &[String],
    fetcher: &dyn FontFetcher,
    keep_going: &dyn Fn() -> bool,
) -> usize {
    let mut installed_now = 0;
    for url in css_urls {
        if !keep_going() {
            break;
        }
        if is_installed(&root.join(font_id(url)), &font_id(url)) {
            continue;
        }
        match install_with(root, url, fetcher) {
            Ok(_) => installed_now += 1,
            // Never the URL: only that a saved font could not be restored.
            Err(_) => tracing::warn!("a saved custom font could not be restored at startup"),
        }
    }
    installed_now
}

/// Startup pass for fonts saved before they were stored locally (or whose files were lost): a background
/// task that never blocks the UI and stops once graceful exit begins. Only fonts already saved in the
/// preferences are installed.
pub(crate) fn spawn_startup_install(app: &tauri::AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let Ok(store) = crate::ui_state::store_for_app(&app) else {
            return;
        };
        let Ok(section) = store.section(crate::ui_state::UiStateSectionName::Preferences) else {
            return;
        };
        let urls = section
            .value
            .as_ref()
            .map(saved_css_urls)
            .unwrap_or_default();
        if urls.is_empty() {
            return;
        }
        let (Some(root), Ok(fetcher)) = (fonts_root(), HttpsFetcher::new()) else {
            return;
        };
        install_missing(&root, &urls, &fetcher, &|| {
            crate::graceful_exit::while_running(&app, || ()).is_ok()
        });
    });
}

// ---- protocol ----------------------------------------------------------------------------------

fn reply(status: StatusCode, content_type: &str, cache: &str, body: Cow<'static, [u8]>) -> Reply {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, content_type)
        .header(header::CACHE_CONTROL, cache)
        .header("X-Content-Type-Options", "nosniff")
        .header(header::CONTENT_LENGTH, body.len().to_string())
        .body(body)
        .unwrap_or_else(|_| {
            let mut fallback = Response::new(Cow::Borrowed(&[][..]));
            *fallback.status_mut() = StatusCode::INTERNAL_SERVER_ERROR;
            fallback
        })
}

fn error_reply(status: StatusCode) -> Reply {
    reply(
        status,
        "text/plain; charset=utf-8",
        "no-store",
        Cow::Borrowed(&[]),
    )
}

/// `(content type, cache, is a font file)` for a served file name, `None` when the name is not allowed.
fn classify_name(name: &str) -> Option<(&'static str, &'static str, bool)> {
    if name == CSS_FILE {
        return Some(("text/css; charset=utf-8", "no-cache", false));
    }
    let (stem, extension) = name.split_once('.')?;
    if !is_lower_hex(stem, 64) {
        return None;
    }
    FONT_EXTENSIONS
        .iter()
        .find(|(known, _)| *known == extension)
        .map(|(_, mime)| (*mime, IMMUTABLE_CACHE, true))
}

/// Pure handler of the `font` scheme (the registered closure only adds threading), so it is testable.
pub(crate) fn serve(method: &Method, path: &str, root: &Path) -> Reply {
    let head = method == Method::HEAD;
    if method != Method::GET && !head {
        let mut response = error_reply(StatusCode::METHOD_NOT_ALLOWED);
        response
            .headers_mut()
            .insert(header::ALLOW, header::HeaderValue::from_static("GET, HEAD"));
        return response;
    }
    let mut parts = path.strip_prefix('/').unwrap_or("").split('/');
    let (Some(id), Some(name), None) = (parts.next(), parts.next(), parts.next()) else {
        return error_reply(StatusCode::NOT_FOUND);
    };
    let Some((content_type, cache, is_font)) = classify_name(name).filter(|_| is_lower_hex(id, 32))
    else {
        return error_reply(StatusCode::NOT_FOUND);
    };
    let file = root.join(id).join(name);
    let is_plain_file = fs::symlink_metadata(&file)
        .map(|meta| meta.file_type().is_file())
        .unwrap_or(false);
    let Some(bytes) = is_plain_file.then(|| fs::read(&file).ok()).flatten() else {
        return error_reply(StatusCode::NOT_FOUND);
    };
    let length = bytes.len();
    let body = if head {
        Cow::Borrowed(&[][..])
    } else {
        Cow::Owned(bytes)
    };
    let mut response = reply(StatusCode::OK, content_type, cache, body);
    if let Ok(value) = header::HeaderValue::from_str(&length.to_string()) {
        response.headers_mut().insert(header::CONTENT_LENGTH, value);
    }
    if is_font {
        // Fonts are fetched in CORS mode from the app origin; they are public, content-addressed files.
        response.headers_mut().insert(
            header::ACCESS_CONTROL_ALLOW_ORIGIN,
            header::HeaderValue::from_static("*"),
        );
    }
    response
}

/// `%LOCALAPPDATA%\JasonShell\fonts`.
pub(crate) fn fonts_root() -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from)?;
    base.is_absolute()
        .then(|| base.join("JasonShell").join("fonts"))
}

/// Registers the asynchronous `font` scheme on the app builder.
pub(crate) fn register<R: Runtime>(builder: Builder<R>) -> Builder<R> {
    builder.register_asynchronous_uri_scheme_protocol(SCHEME, |_context, request, responder| {
        let method = request.method().clone();
        let path = request.uri().path().to_string();
        // Answer off the UI thread: the handler itself runs there.
        tauri::async_runtime::spawn_blocking(move || {
            responder.respond(match fonts_root() {
                Some(root) => serve(&method, &path, &root),
                None => error_reply(StatusCode::NOT_FOUND),
            });
        });
    })
}

// ---- network fetcher and command ---------------------------------------------------------------

const FETCH_TIMEOUT: Duration = Duration::from_secs(20);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_REDIRECTS: usize = 3;
/// Google serves woff2 subsets to a current browser and legacy ttf to anything else.
const FETCH_USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0.0.0 Safari/537.36";

/// Plain-https fetcher for the two Google font hosts. Redirects only stay on the same host over https.
struct HttpsFetcher {
    client: reqwest::Client,
}

impl HttpsFetcher {
    fn new() -> Result<Self, String> {
        let client = reqwest::Client::builder()
            .user_agent(FETCH_USER_AGENT)
            .timeout(FETCH_TIMEOUT)
            .connect_timeout(CONNECT_TIMEOUT)
            .redirect(reqwest::redirect::Policy::custom(|attempt| {
                let url = attempt.url();
                let same_host = attempt
                    .previous()
                    .first()
                    .is_some_and(|first| first.host_str() == url.host_str());
                if attempt.previous().len() >= MAX_REDIRECTS {
                    attempt.error("too many redirects")
                } else if url.scheme() == "https"
                    && url.username().is_empty()
                    && url.password().is_none()
                    && same_host
                {
                    attempt.follow()
                } else {
                    attempt.error("redirect leaves the font host")
                }
            }))
            .build()
            .map_err(|error| format!("Could not start the font download: {error}"))?;
        Ok(Self { client })
    }
}

impl FontFetcher for HttpsFetcher {
    fn fetch(&self, url: &str, max_bytes: usize) -> Result<Vec<u8>, String> {
        let allowed = [CSS_HOST, FONT_HOST].iter().any(|host| {
            url.strip_prefix("https://")
                .and_then(|rest| rest.strip_prefix(host))
                .is_some_and(|tail| tail.starts_with('/'))
        });
        if !allowed {
            return Err("Refusing to download from a non-Google font host".into());
        }
        let client = self.client.clone();
        let url = url.to_string();
        tauri::async_runtime::block_on(async move {
            let mut response = client
                .get(&url)
                .send()
                .await
                .map_err(|error| format!("Font download failed: {error}"))?;
            if !response.status().is_success() {
                return Err(format!("Font download failed: HTTP {}", response.status()));
            }
            // Stop reading once the cap is exceeded by one byte: the caller rejects the oversize result.
            let limit = max_bytes.saturating_add(1);
            if response
                .content_length()
                .is_some_and(|length| length > limit as u64)
            {
                return Ok(vec![0; limit]);
            }
            let mut body = Vec::new();
            while let Some(chunk) = response
                .chunk()
                .await
                .map_err(|error| format!("Font download failed: {error}"))?
            {
                body.extend_from_slice(&chunk);
                if body.len() > max_bytes {
                    body.truncate(limit);
                    break;
                }
            }
            Ok(body)
        })
    }
}

impl From<InstallError> for IpcError {
    fn from(error: InstallError) -> Self {
        match error {
            InstallError::Invalid(message) => IpcError::invalid(message),
            InstallError::Fetch(message) => IpcError::unavailable(message),
            InstallError::Io(message) => IpcError::io(message),
        }
    }
}

/// Downloads the font for a normalized Google css2 URL into local storage and returns its local stylesheet href.
#[tauri::command]
#[specta::specta]
pub(crate) async fn install_custom_font(
    window: tauri::WebviewWindow,
    app_handle: tauri::AppHandle,
    css_url: String,
) -> Result<InstalledFont, IpcError> {
    crate::ipc::policy::authorize(&window, "install_custom_font")?;
    validate_css_url(&css_url)?;
    let admission = crate::graceful_exit::admit_mutation(&app_handle)?;
    crate::ipc::blocking::run_blocking_ipc("install_custom_font", move || {
        let _admission = admission;
        let root =
            fonts_root().ok_or_else(|| IpcError::io("The local app data folder is unavailable"))?;
        let fetcher = HttpsFetcher::new().map_err(IpcError::unavailable)?;
        Ok(install_with(&root, &css_url, &fetcher)?)
    })
    .await
}
