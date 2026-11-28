//! SEC-09 RED tests for the `custom_fonts` module (store + CSS rewrite + `font` URI scheme).
//!
//! Wiring (add to `main.rs`, next to the other test modules, once `mod custom_fonts;` exists):
//!   `#[cfg(test)] mod custom_fonts_tests;`
//!
//! Contract the implementation must provide in `crate::custom_fonts` (all `pub(crate)`):
//!
//! * `const FONT_ORIGIN: &str = "http://font.localhost"`.
//! * `trait FontFetcher { fn fetch(&self, url: &str, max_bytes: usize) -> Result<Vec<u8>, String>; }`
//!   (sync; the Tauri command runs it on a blocking thread). The module also enforces every cap on the
//!   returned bytes itself, so a fetcher that ignores `max_bytes` cannot widen a cap.
//! * `enum InstallError { Invalid(String), Fetch(String), Io(String) }` (`Debug`).
//! * `struct InstalledFont { id: String, css_href: String }` (`Debug`, `Serialize` as `{id, cssHref}`).
//! * `fn font_id(css_url: &str) -> String`: first 128 bits of SHA-256(css_url), 32 lowercase hex.
//! * `fn install_with(root: &Path, css_url: &str, fetcher: &dyn FontFetcher) -> Result<InstalledFont, InstallError>`.
//! * `fn serve(method: &Method, path: &str, root: &Path) -> Response<Cow<'static, [u8]>>`: pure handler of
//!   the `font` scheme (the registered closure only adds threading).
//! * `fn register<R: Runtime>(builder: Builder<R>) -> Builder<R>`: registers the async `font` scheme.

use crate::custom_fonts::{
    font_id, install_missing, install_with, register, saved_css_urls, serve, sweep_stale_staging,
    FontFetcher, InstallError, InstalledFont, FONT_ORIGIN,
};
use sha2::{Digest, Sha256};
use std::borrow::Cow;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;
use tauri::http::{Method, Response, StatusCode};

const ROBOTO_CSS_URL: &str = "https://fonts.googleapis.com/css2?family=Roboto&display=swap";
/// First 32 hex of SHA-256(ROBOTO_CSS_URL); the TS helper `localFontCssHref` must agree (same literal).
const ROBOTO_ID: &str = "93a233db91c2986fb211e8cca4718899";
const KIB: usize = 1024;
const MIB: usize = 1024 * 1024;

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn sha_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

/// Per-test temp dir, removed on drop.
struct TempRoot(PathBuf);

impl TempRoot {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "jasonshell-custom-fonts-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp root");
        Self(dir)
    }
    /// The fonts root handed to the module: a child, so tests can plant files beside it.
    fn fonts(&self) -> PathBuf {
        self.0.join("fonts")
    }
    fn parent(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempRoot {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[derive(Default)]
struct FakeFetcher {
    responses: HashMap<String, Result<Vec<u8>, String>>,
    calls: Mutex<Vec<String>>,
}

impl FakeFetcher {
    fn with(mut self, url: &str, body: impl Into<Vec<u8>>) -> Self {
        self.responses.insert(url.to_string(), Ok(body.into()));
        self
    }
    fn failing(mut self, url: &str) -> Self {
        self.responses
            .insert(url.to_string(), Err("network down".to_string()));
        self
    }
    fn calls(&self) -> Vec<String> {
        self.calls.lock().expect("calls").clone()
    }
}

impl FontFetcher for FakeFetcher {
    fn fetch(&self, url: &str, _max_bytes: usize) -> Result<Vec<u8>, String> {
        self.calls.lock().expect("calls").push(url.to_string());
        self.responses
            .get(url)
            .cloned()
            .unwrap_or_else(|| Err(format!("unexpected fetch of {url}")))
    }
}

fn face(src_url: &str) -> String {
    format!(
        "/* latin */\n@font-face {{\n  font-family: 'Roboto';\n  font-style: normal;\n  font-weight: 400;\n  \
         font-display: swap;\n  src: url({src_url}) format('woff2');\n  unicode-range: U+0000-00FF;\n}}\n"
    )
}

const GSTATIC: &str = "https://fonts.gstatic.com/s/roboto/v30";

fn roboto_fixture() -> (FakeFetcher, Vec<u8>, Vec<u8>) {
    let regular = b"wOF2-regular-bytes".to_vec();
    let bold = b"wOF2-bold-bytes".to_vec();
    let css = format!(
        "{}{}",
        face(&format!("{GSTATIC}/regular.woff2")),
        face(&format!("{GSTATIC}/bold.woff2"))
    );
    let fetcher = FakeFetcher::default()
        .with(ROBOTO_CSS_URL, css)
        .with(&format!("{GSTATIC}/regular.woff2"), regular.clone())
        .with(&format!("{GSTATIC}/bold.woff2"), bold.clone());
    (fetcher, regular, bold)
}

fn installed(root: &Path) -> InstalledFont {
    let (fetcher, _, _) = roboto_fixture();
    install_with(root, ROBOTO_CSS_URL, &fetcher).expect("install roboto")
}

fn is_invalid<T: std::fmt::Debug>(result: Result<T, InstallError>) -> bool {
    matches!(result, Err(InstallError::Invalid(_)))
}

fn header_of<'a>(reply: &'a Response<Cow<'static, [u8]>>, name: &str) -> &'a str {
    reply
        .headers()
        .get(name)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
}

fn dir_entries(path: &Path) -> Vec<String> {
    match std::fs::read_dir(path) {
        Ok(entries) => entries
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect(),
        Err(_) => Vec::new(),
    }
}

// ---------------------------------------------------------------------------
// id + origin
// ---------------------------------------------------------------------------

#[test]
fn font_origin_is_the_local_font_scheme() {
    assert_eq!(FONT_ORIGIN, "http://font.localhost");
}

#[test]
fn font_id_is_the_first_128_bits_of_sha256_of_the_css_url_in_lowercase_hex() {
    assert_eq!(font_id(ROBOTO_CSS_URL), ROBOTO_ID);
    assert_eq!(&sha_hex(ROBOTO_CSS_URL.as_bytes())[..32], ROBOTO_ID);
    let other = "https://fonts.googleapis.com/css2?family=Open%2BSans&display=swap";
    assert_eq!(font_id(other), "a053fea4d0bf6fca7e2efa2ba96e09d1");
    assert_ne!(font_id(other), font_id(ROBOTO_CSS_URL));
}

// ---------------------------------------------------------------------------
// install_with: success, rewrite, layout
// ---------------------------------------------------------------------------

#[test]
fn install_stores_hash_named_files_and_a_rewritten_font_css_and_returns_the_local_href() {
    let tmp = TempRoot::new();
    let (fetcher, regular, bold) = roboto_fixture();
    let font = install_with(&tmp.fonts(), ROBOTO_CSS_URL, &fetcher).expect("install");

    assert_eq!(font.id, ROBOTO_ID);
    assert_eq!(
        font.css_href,
        format!("http://font.localhost/{ROBOTO_ID}/font.css")
    );

    let dir = tmp.fonts().join(ROBOTO_ID);
    let regular_name = format!("{}.woff2", sha_hex(&regular));
    let bold_name = format!("{}.woff2", sha_hex(&bold));
    assert_eq!(
        std::fs::read(dir.join(&regular_name)).expect("regular"),
        regular
    );
    assert_eq!(std::fs::read(dir.join(&bold_name)).expect("bold"), bold);

    let css = std::fs::read_to_string(dir.join("font.css")).expect("font.css");
    assert!(!css.contains("gstatic"), "no remote origin survives: {css}");
    assert!(!css.contains("googleapis"), "{css}");
    assert!(
        css.contains(&format!(
            "url(http://font.localhost/{ROBOTO_ID}/{regular_name})"
        )),
        "{css}"
    );
    assert!(
        css.contains(&format!(
            "url(http://font.localhost/{ROBOTO_ID}/{bold_name})"
        )),
        "{css}"
    );
    // Everything that is not a font url is preserved verbatim.
    assert!(css.contains("font-family: 'Roboto';"), "{css}");
    assert!(css.contains("unicode-range: U+0000-00FF;"), "{css}");
    assert!(css.contains("format('woff2')"), "{css}");

    let mut names = dir_entries(&dir);
    names.sort();
    let mut expected = vec!["font.css".to_string(), regular_name, bold_name];
    expected.sort();
    assert_eq!(
        names, expected,
        "only the css and the font files live in the font dir"
    );
    assert_eq!(
        dir_entries(&tmp.fonts()),
        vec![ROBOTO_ID.to_string()],
        "staging dirs are gone"
    );
}

#[test]
fn installed_font_serializes_as_id_and_css_href() {
    let tmp = TempRoot::new();
    let font = installed(&tmp.fonts());
    let json = serde_json::to_value(&font).expect("json");
    assert_eq!(
        json,
        serde_json::json!({ "id": ROBOTO_ID, "cssHref": format!("http://font.localhost/{ROBOTO_ID}/font.css") })
    );
}

#[test]
fn quoted_urls_and_all_four_font_extensions_are_supported_and_keep_their_extension() {
    let tmp = TempRoot::new();
    let css = format!(
        "@font-face{{src:url('{GSTATIC}/a.woff') format('woff');}}\n\
         @font-face{{src:url(\"{GSTATIC}/b.ttf\") format('truetype');}}\n\
         @font-face{{src:url({GSTATIC}/c.otf) format('opentype');}}\n\
         @font-face{{src:url({GSTATIC}/d.woff2) format('woff2');}}\n"
    );
    let fetcher = FakeFetcher::default()
        .with(ROBOTO_CSS_URL, css)
        .with(&format!("{GSTATIC}/a.woff"), b"A".to_vec())
        .with(&format!("{GSTATIC}/b.ttf"), b"B".to_vec())
        .with(&format!("{GSTATIC}/c.otf"), b"C".to_vec())
        .with(&format!("{GSTATIC}/d.woff2"), b"D".to_vec());
    install_with(&tmp.fonts(), ROBOTO_CSS_URL, &fetcher).expect("install");
    let dir = tmp.fonts().join(ROBOTO_ID);
    for (body, ext) in [("A", "woff"), ("B", "ttf"), ("C", "otf"), ("D", "woff2")] {
        let name = format!("{}.{ext}", sha_hex(body.as_bytes()));
        assert!(dir.join(&name).is_file(), "missing {name}");
    }
    let css = std::fs::read_to_string(dir.join("font.css")).expect("css");
    assert!(!css.contains("gstatic"), "{css}");
    assert_eq!(css.matches("http://font.localhost/").count(), 4, "{css}");
}

#[test]
fn a_font_url_used_twice_is_fetched_and_stored_once() {
    let tmp = TempRoot::new();
    let url = format!("{GSTATIC}/same.woff2");
    let css = format!("{}{}", face(&url), face(&url));
    let fetcher = FakeFetcher::default()
        .with(ROBOTO_CSS_URL, css)
        .with(&url, b"same-bytes".to_vec());
    install_with(&tmp.fonts(), ROBOTO_CSS_URL, &fetcher).expect("install");
    assert_eq!(
        fetcher.calls().iter().filter(|call| **call == url).count(),
        1
    );
    let dir = tmp.fonts().join(ROBOTO_ID);
    assert_eq!(dir_entries(&dir).len(), 2, "font.css + one font file");
}

#[test]
fn identical_bytes_from_different_urls_share_one_content_hash_file() {
    let tmp = TempRoot::new();
    let css = format!(
        "{}{}",
        face(&format!("{GSTATIC}/one.woff2")),
        face(&format!("{GSTATIC}/two.woff2"))
    );
    let fetcher = FakeFetcher::default()
        .with(ROBOTO_CSS_URL, css)
        .with(&format!("{GSTATIC}/one.woff2"), b"identical".to_vec())
        .with(&format!("{GSTATIC}/two.woff2"), b"identical".to_vec());
    install_with(&tmp.fonts(), ROBOTO_CSS_URL, &fetcher).expect("install");
    assert_eq!(dir_entries(&tmp.fonts().join(ROBOTO_ID)).len(), 2);
}

// ---------------------------------------------------------------------------
// install_with: idempotence
// ---------------------------------------------------------------------------

#[test]
fn installing_again_returns_the_same_result_without_any_fetch() {
    let tmp = TempRoot::new();
    let first = installed(&tmp.fonts());
    let offline = FakeFetcher::default();
    let second = install_with(&tmp.fonts(), ROBOTO_CSS_URL, &offline).expect("already installed");
    assert_eq!(second.id, first.id);
    assert_eq!(second.css_href, first.css_href);
    assert!(
        offline.calls().is_empty(),
        "no network when already installed"
    );
}

// ---------------------------------------------------------------------------
// install_with: input validation (cssUrl)
// ---------------------------------------------------------------------------

#[test]
fn only_the_normalized_google_css2_url_is_accepted_and_nothing_is_fetched_for_others() {
    let bad = [
        "",
        "not a url",
        "http://fonts.googleapis.com/css2?family=Roboto&display=swap",
        "https://fonts.googleapis.com/css?family=Roboto&display=swap",
        "https://fonts.googleapis.com/css2?display=swap",
        "https://fonts.googleapis.com/css2?family=Roboto",
        "https://fonts.googleapis.com/css2?family=Roboto&display=swap#frag",
        "https://fonts.googleapis.com/css2?family=Roboto&display=swap&extra=1",
        "https://fonts.googleapis.com:8443/css2?family=Roboto&display=swap",
        "https://user@fonts.googleapis.com/css2?family=Roboto&display=swap",
        "https://fonts.googleapis.com.evil.example/css2?family=Roboto&display=swap",
        "https://evil.example/css2?family=Roboto&display=swap",
        "https://fonts.gstatic.com/css2?family=Roboto&display=swap",
        "file:///C:/Windows/win.ini",
        "https://fonts.googleapis.com/css2?family=Roboto&display=swap\n",
        " https://fonts.googleapis.com/css2?family=Roboto&display=swap",
        "https://fonts.googleapis.com/css2?family=Roboto%0A&display=swap",
        "https://fonts.googleapis.com/css2?family=../../x&display=swap",
    ];
    for url in bad {
        let tmp = TempRoot::new();
        let fetcher = FakeFetcher::default();
        let result = install_with(&tmp.fonts(), url, &fetcher);
        assert!(is_invalid(result), "must be Invalid: {url:?}");
        assert!(fetcher.calls().is_empty(), "no fetch for {url:?}");
        assert!(
            dir_entries(&tmp.fonts()).is_empty(),
            "nothing written for {url:?}"
        );
    }
}

#[test]
fn multi_family_urls_in_the_normalized_form_are_accepted() {
    let tmp = TempRoot::new();
    let url = "https://fonts.googleapis.com/css2?family=Roboto%3Awght%40400%3B700&family=Lato&display=swap";
    let fetcher = FakeFetcher::default()
        .with(url, face(&format!("{GSTATIC}/m.woff2")))
        .with(&format!("{GSTATIC}/m.woff2"), b"m".to_vec());
    let font = install_with(&tmp.fonts(), url, &fetcher).expect("install");
    assert_eq!(font.id, font_id(url));
}

// ---------------------------------------------------------------------------
// install_with: font source allowlist (whole install fails `Invalid`, nothing stored)
// ---------------------------------------------------------------------------

fn assert_css_rejected(label: &str, css: String) {
    let tmp = TempRoot::new();
    let fetcher = FakeFetcher::default()
        .with(ROBOTO_CSS_URL, css)
        .with(&format!("{GSTATIC}/ok.woff2"), b"ok".to_vec());
    let result = install_with(&tmp.fonts(), ROBOTO_CSS_URL, &fetcher);
    assert!(is_invalid(result), "{label}: must be Invalid");
    assert!(
        dir_entries(&tmp.fonts()).is_empty(),
        "{label}: leaves no partial dir: {:?}",
        dir_entries(&tmp.fonts())
    );
    let calls = fetcher.calls();
    assert!(
        calls
            .iter()
            .all(|call| call == ROBOTO_CSS_URL || call.starts_with("https://fonts.gstatic.com/")),
        "{label}: never fetches a foreign host: {calls:?}"
    );
}

#[test]
fn any_non_gstatic_font_source_fails_the_whole_install() {
    let ok = face(&format!("{GSTATIC}/ok.woff2"));
    let hostile = [
        "https://evil.example/x.woff2",
        "http://fonts.gstatic.com/s/x.woff2",
        "https://fonts.gstatic.com.evil.example/x.woff2",
        "https://evil.example/fonts.gstatic.com/x.woff2",
        "https://user@fonts.gstatic.com/x.woff2",
        "https://fonts.gstatic.com:8443/x.woff2",
        "//fonts.gstatic.com/x.woff2",
        "/s/roboto/x.woff2",
        "x.woff2",
        "data:font/woff2;base64,AAAA",
        "file:///C:/Windows/Fonts/arial.ttf",
        "ftp://fonts.gstatic.com/x.woff2",
        "https://fonts.googleapis.com/css2?family=Other",
        "https://fonts.gstatic.com/s/x.exe",
        "https://fonts.gstatic.com/s/x.svg",
        "https://fonts.gstatic.com/s/x",
        "https://fonts.gstatic.com/s/x.woff2/..%2f..%2fsecret",
    ];
    for url in hostile {
        assert_css_rejected(url, format!("{ok}{}", face(url)));
        // Order must not matter: the hostile source first.
        assert_css_rejected(url, format!("{}{ok}", face(url)));
    }
}

#[test]
fn imports_and_unquoted_or_quoted_foreign_urls_fail_the_install() {
    assert_css_rejected(
        "@import url",
        "@import url(https://evil.example/x.css);\n".to_string(),
    );
    assert_css_rejected(
        "@import string",
        format!(
            "@import \"https://evil.example/x.css\";\n{}",
            face(&format!("{GSTATIC}/ok.woff2"))
        ),
    );
    assert_css_rejected(
        "quoted",
        "@font-face{src:url('https://evil.example/x.woff2');}".to_string(),
    );
    assert_css_rejected(
        "dquoted",
        "@font-face{src:url(\"https://evil.example/x.woff2\");}".to_string(),
    );
    assert_css_rejected(
        "spaced",
        "@font-face{src:url(  https://evil.example/x.woff2  );}".to_string(),
    );
    assert_css_rejected(
        "uppercase",
        "@font-face{src:URL(https://evil.example/x.woff2);}".to_string(),
    );
}

#[test]
fn css_without_any_font_source_is_invalid() {
    assert_css_rejected("empty", String::new());
    assert_css_rejected("no urls", "body { color: red; }".to_string());
}

// ---------------------------------------------------------------------------
// install_with: caps
// ---------------------------------------------------------------------------

fn css_for(count: usize, tag: &str) -> (String, Vec<String>) {
    let urls: Vec<String> = (0..count)
        .map(|i| format!("{GSTATIC}/{tag}{i}.woff2"))
        .collect();
    let css = urls.iter().map(|url| face(url)).collect::<String>();
    (css, urls)
}

#[test]
fn css_over_256_kib_is_invalid_and_exactly_256_kib_is_accepted() {
    let tmp = TempRoot::new();
    let font_url = format!("{GSTATIC}/pad.woff2");
    let mut css = face(&font_url);
    let over = KIB * 256 + 1;
    css.push_str(&" ".repeat(over - css.len()));
    assert_eq!(css.len(), over);
    let fetcher = FakeFetcher::default()
        .with(ROBOTO_CSS_URL, css.clone())
        .with(&font_url, b"p".to_vec());
    assert!(is_invalid(install_with(
        &tmp.fonts(),
        ROBOTO_CSS_URL,
        &fetcher
    )));
    assert!(dir_entries(&tmp.fonts()).is_empty());

    css.truncate(KIB * 256);
    let fetcher = FakeFetcher::default()
        .with(ROBOTO_CSS_URL, css)
        .with(&font_url, b"p".to_vec());
    install_with(&tmp.fonts(), ROBOTO_CSS_URL, &fetcher).expect("exactly at the cap is fine");
}

#[test]
fn more_than_64_font_files_is_invalid_and_exactly_64_is_accepted() {
    let tmp = TempRoot::new();
    let (css, urls) = css_for(65, "f");
    let mut fetcher = FakeFetcher::default().with(ROBOTO_CSS_URL, css);
    for (i, url) in urls.iter().enumerate() {
        fetcher = fetcher.with(url, format!("body-{i}").into_bytes());
    }
    assert!(is_invalid(install_with(
        &tmp.fonts(),
        ROBOTO_CSS_URL,
        &fetcher
    )));
    assert!(dir_entries(&tmp.fonts()).is_empty());

    let (css, urls) = css_for(64, "g");
    let mut fetcher = FakeFetcher::default().with(ROBOTO_CSS_URL, css);
    for (i, url) in urls.iter().enumerate() {
        fetcher = fetcher.with(url, format!("body-{i}").into_bytes());
    }
    install_with(&tmp.fonts(), ROBOTO_CSS_URL, &fetcher).expect("64 files is the cap, not over it");
    assert_eq!(dir_entries(&tmp.fonts().join(ROBOTO_ID)).len(), 65);
}

#[test]
fn a_font_over_4_mib_is_invalid_and_exactly_4_mib_is_accepted() {
    let tmp = TempRoot::new();
    let url = format!("{GSTATIC}/big.woff2");
    let fetcher = FakeFetcher::default()
        .with(ROBOTO_CSS_URL, face(&url))
        .with(&url, vec![7u8; 4 * MIB + 1]);
    assert!(is_invalid(install_with(
        &tmp.fonts(),
        ROBOTO_CSS_URL,
        &fetcher
    )));
    assert!(dir_entries(&tmp.fonts()).is_empty());

    let fetcher = FakeFetcher::default()
        .with(ROBOTO_CSS_URL, face(&url))
        .with(&url, vec![7u8; 4 * MIB]);
    install_with(&tmp.fonts(), ROBOTO_CSS_URL, &fetcher).expect("exactly 4 MiB is fine");
}

#[test]
fn total_font_bytes_over_24_mib_is_invalid_and_exactly_24_mib_is_accepted() {
    let (css, urls) = css_for(7, "t");
    let build = |last_len: usize| {
        let mut fetcher = FakeFetcher::default().with(ROBOTO_CSS_URL, css.clone());
        for (i, url) in urls.iter().enumerate() {
            let len = if i == 6 { last_len } else { 4 * MIB };
            fetcher = fetcher.with(url, vec![i as u8 + 1; len]);
        }
        fetcher
    };
    // 6 * 4 MiB = 24 MiB exactly with a zero-length 7th is not interesting; use 6 full + 1 byte over.
    let tmp = TempRoot::new();
    assert!(
        is_invalid(install_with(&tmp.fonts(), ROBOTO_CSS_URL, &build(1))),
        "24 MiB + 1 byte"
    );
    assert!(dir_entries(&tmp.fonts()).is_empty());

    let (css6, urls6) = css_for(6, "u");
    let mut fetcher = FakeFetcher::default().with(ROBOTO_CSS_URL, css6);
    for (i, url) in urls6.iter().enumerate() {
        fetcher = fetcher.with(url, vec![i as u8 + 1; 4 * MIB]);
    }
    install_with(&tmp.fonts(), ROBOTO_CSS_URL, &fetcher).expect("exactly 24 MiB is fine");
}

// ---------------------------------------------------------------------------
// install_with: failure atomicity
// ---------------------------------------------------------------------------

#[test]
fn a_failed_font_fetch_leaves_no_partial_dir_and_a_later_install_succeeds() {
    let tmp = TempRoot::new();
    let (css, urls) = css_for(3, "x");
    let failing = FakeFetcher::default()
        .with(ROBOTO_CSS_URL, css.clone())
        .with(&urls[0], b"zero".to_vec())
        .failing(&urls[1])
        .with(&urls[2], b"two".to_vec());
    let result = install_with(&tmp.fonts(), ROBOTO_CSS_URL, &failing);
    assert!(matches!(result, Err(InstallError::Fetch(_))), "{result:?}");
    assert!(
        !tmp.fonts().join(ROBOTO_ID).exists(),
        "no partial font dir: {:?}",
        dir_entries(&tmp.fonts())
    );
    assert!(dir_entries(&tmp.fonts()).is_empty(), "no staging leftovers");

    let healthy = FakeFetcher::default()
        .with(ROBOTO_CSS_URL, css)
        .with(&urls[0], b"zero".to_vec())
        .with(&urls[1], b"one".to_vec())
        .with(&urls[2], b"two".to_vec());
    install_with(&tmp.fonts(), ROBOTO_CSS_URL, &healthy).expect("retry installs");
}

#[test]
fn a_failed_css_fetch_is_a_fetch_error_and_writes_nothing() {
    let tmp = TempRoot::new();
    let fetcher = FakeFetcher::default().failing(ROBOTO_CSS_URL);
    let result = install_with(&tmp.fonts(), ROBOTO_CSS_URL, &fetcher);
    assert!(matches!(result, Err(InstallError::Fetch(_))), "{result:?}");
    assert!(dir_entries(&tmp.fonts()).is_empty());
}

#[test]
fn a_directory_without_font_css_is_not_treated_as_installed() {
    let tmp = TempRoot::new();
    std::fs::create_dir_all(tmp.fonts().join(ROBOTO_ID)).expect("stale dir");
    let (fetcher, _, _) = roboto_fixture();
    install_with(&tmp.fonts(), ROBOTO_CSS_URL, &fetcher).expect("repairs a stale empty dir");
    assert!(tmp.fonts().join(ROBOTO_ID).join("font.css").is_file());
    assert!(!fetcher.calls().is_empty());
}

// ---------------------------------------------------------------------------
// font:// protocol handler
// ---------------------------------------------------------------------------

fn font_paths(root: &Path) -> (String, String) {
    let dir = root.join(ROBOTO_ID);
    let woff2 = dir_entries(&dir)
        .into_iter()
        .find(|name| name.ends_with(".woff2"))
        .expect("a woff2 file");
    (
        format!("/{ROBOTO_ID}/font.css"),
        format!("/{ROBOTO_ID}/{woff2}"),
    )
}

#[test]
fn serves_font_css_as_text_css_with_nosniff() {
    let tmp = TempRoot::new();
    installed(&tmp.fonts());
    let (css_path, _) = font_paths(&tmp.fonts());
    let reply = serve(&Method::GET, &css_path, &tmp.fonts());
    assert_eq!(reply.status(), StatusCode::OK);
    assert!(
        header_of(&reply, "content-type").starts_with("text/css"),
        "{}",
        header_of(&reply, "content-type")
    );
    assert_eq!(header_of(&reply, "x-content-type-options"), "nosniff");
    let on_disk = std::fs::read(tmp.fonts().join(ROBOTO_ID).join("font.css")).expect("css");
    assert_eq!(reply.body().as_ref(), on_disk.as_slice());
    assert_eq!(
        header_of(&reply, "content-length"),
        on_disk.len().to_string()
    );
    assert!(reply.headers().get("access-control-allow-origin").is_none());
}

#[test]
fn serves_each_font_extension_with_its_mime_type_and_exact_bytes() {
    let tmp = TempRoot::new();
    let id = ROBOTO_ID;
    let dir = tmp.fonts().join(id);
    std::fs::create_dir_all(&dir).expect("dir");
    for (ext, mime) in [
        ("woff2", "font/woff2"),
        ("woff", "font/woff"),
        ("ttf", "font/ttf"),
        ("otf", "font/otf"),
    ] {
        let body = format!("bytes-{ext}").into_bytes();
        let name = format!("{}.{ext}", sha_hex(&body));
        std::fs::write(dir.join(&name), &body).expect("write");
        let reply = serve(&Method::GET, &format!("/{id}/{name}"), &tmp.fonts());
        assert_eq!(reply.status(), StatusCode::OK, "{ext}");
        assert_eq!(header_of(&reply, "content-type"), mime, "{ext}");
        assert_eq!(
            header_of(&reply, "x-content-type-options"),
            "nosniff",
            "{ext}"
        );
        assert_eq!(reply.body().as_ref(), body.as_slice(), "{ext}");
    }
}

#[test]
fn head_returns_headers_and_length_without_a_body() {
    let tmp = TempRoot::new();
    installed(&tmp.fonts());
    let (css_path, font_path) = font_paths(&tmp.fonts());
    for path in [css_path, font_path] {
        let get = serve(&Method::GET, &path, &tmp.fonts());
        let head = serve(&Method::HEAD, &path, &tmp.fonts());
        assert_eq!(head.status(), StatusCode::OK, "{path}");
        assert!(head.body().is_empty(), "{path}");
        assert_eq!(
            header_of(&head, "content-type"),
            header_of(&get, "content-type"),
            "{path}"
        );
        assert_eq!(
            header_of(&head, "content-length"),
            get.body().len().to_string(),
            "{path}"
        );
        assert_eq!(
            header_of(&head, "x-content-type-options"),
            "nosniff",
            "{path}"
        );
    }
}

#[test]
fn only_get_and_head_are_allowed() {
    let tmp = TempRoot::new();
    installed(&tmp.fonts());
    let (css_path, _) = font_paths(&tmp.fonts());
    for method in [
        Method::POST,
        Method::PUT,
        Method::DELETE,
        Method::PATCH,
        Method::OPTIONS,
    ] {
        let reply = serve(&method, &css_path, &tmp.fonts());
        assert_eq!(reply.status(), StatusCode::METHOD_NOT_ALLOWED, "{method}");
        assert_eq!(header_of(&reply, "allow"), "GET, HEAD", "{method}");
        assert!(reply.body().is_empty(), "{method}");
    }
}

#[test]
fn strict_path_grammar_unknown_and_hostile_paths_are_404_and_never_leave_the_fonts_root() {
    let tmp = TempRoot::new();
    installed(&tmp.fonts());
    // Plant files that a sloppy handler could be tricked into serving.
    std::fs::write(tmp.parent().join("secret.woff2"), b"outside-root").expect("secret");
    std::fs::write(tmp.fonts().join("secret.css"), b"outside-id").expect("secret2");
    std::fs::write(tmp.fonts().join(ROBOTO_ID).join("notes.txt"), b"not a font").expect("notes");
    std::fs::write(tmp.fonts().join(ROBOTO_ID).join("font.css.bak"), b"bak").expect("bak");
    let missing_hash = "0".repeat(64);
    let upper_id = ROBOTO_ID.to_uppercase();
    let bad = [
        "".to_string(),
        "/".to_string(),
        format!("/{ROBOTO_ID}"),
        format!("/{ROBOTO_ID}/"),
        format!("/{ROBOTO_ID}/notes.txt"),
        format!("/{ROBOTO_ID}/font.css.bak"),
        format!("/{ROBOTO_ID}/font.CSS"),
        format!("/{ROBOTO_ID}/FONT.css"),
        format!("/{ROBOTO_ID}/{missing_hash}.woff2"),
        format!("/{ROBOTO_ID}/{missing_hash}.exe"),
        format!("/{ROBOTO_ID}/{missing_hash}.svg"),
        format!("/{ROBOTO_ID}/{missing_hash}"),
        format!("/{ROBOTO_ID}/{}.woff2", "0".repeat(63)),
        format!("/{ROBOTO_ID}/{}.woff2", "0".repeat(65)),
        format!("/{ROBOTO_ID}/{}.woff2", "G".repeat(64)),
        format!("/{ROBOTO_ID}/{}.woff2", "A".repeat(64)),
        format!("/{upper_id}/font.css"),
        format!("/{}/font.css", &ROBOTO_ID[..31]),
        format!("/{ROBOTO_ID}0/font.css"),
        format!("/{}/font.css", "0".repeat(32)),
        "/../secret.woff2".to_string(),
        format!("/{ROBOTO_ID}/../secret.css"),
        format!("/{ROBOTO_ID}/../../secret.woff2"),
        format!("/{ROBOTO_ID}/..%2f..%2fsecret.woff2"),
        format!("/{ROBOTO_ID}%2ffont.css"),
        format!("/{ROBOTO_ID}/font.css/extra"),
        format!("//{ROBOTO_ID}/font.css"),
        format!("/{ROBOTO_ID}//font.css"),
        format!("/{ROBOTO_ID}\\font.css"),
        format!("/{ROBOTO_ID}/font.css\0"),
        format!("/{ROBOTO_ID}/font.css?x=1"),
        format!("/{ROBOTO_ID}/font.css#x"),
        "/C:/Windows/win.ini".to_string(),
        format!("/{ROBOTO_ID}/C:\\Windows\\win.ini"),
        format!("/{ROBOTO_ID}/font.css::$DATA"),
    ];
    for path in &bad {
        let reply = serve(&Method::GET, path, &tmp.fonts());
        assert_eq!(reply.status(), StatusCode::NOT_FOUND, "path {path:?}");
        assert!(reply.body().is_empty(), "path {path:?} leaked a body");
        assert_eq!(
            header_of(&reply, "x-content-type-options"),
            "nosniff",
            "path {path:?}"
        );
        let head = serve(&Method::HEAD, path, &tmp.fonts());
        assert_eq!(head.status(), StatusCode::NOT_FOUND, "HEAD path {path:?}");
    }
}

#[test]
fn well_formed_paths_for_an_uninstalled_font_are_404_and_a_missing_root_is_404() {
    let tmp = TempRoot::new();
    // Root does not exist at all.
    let reply = serve(
        &Method::GET,
        &format!("/{ROBOTO_ID}/font.css"),
        &tmp.fonts(),
    );
    assert_eq!(reply.status(), StatusCode::NOT_FOUND);
    installed(&tmp.fonts());
    let other = "1".repeat(32);
    let reply = serve(&Method::GET, &format!("/{other}/font.css"), &tmp.fonts());
    assert_eq!(reply.status(), StatusCode::NOT_FOUND);
}

#[test]
fn a_font_dir_that_is_a_file_or_a_font_name_that_is_a_directory_is_404_not_a_panic() {
    let tmp = TempRoot::new();
    std::fs::create_dir_all(tmp.fonts()).expect("root");
    std::fs::write(tmp.fonts().join(ROBOTO_ID), b"a file, not a dir").expect("file");
    assert_eq!(
        serve(
            &Method::GET,
            &format!("/{ROBOTO_ID}/font.css"),
            &tmp.fonts()
        )
        .status(),
        StatusCode::NOT_FOUND
    );
    let id2 = "2".repeat(32);
    let name = format!("{}.woff2", "3".repeat(64));
    std::fs::create_dir_all(tmp.fonts().join(&id2).join(&name)).expect("dir named like a font");
    assert_eq!(
        serve(&Method::GET, &format!("/{id2}/{name}"), &tmp.fonts()).status(),
        StatusCode::NOT_FOUND
    );
}

// ---------------------------------------------------------------------------
// install -> serve integration, registration
// ---------------------------------------------------------------------------

#[test]
fn every_url_in_the_served_font_css_resolves_through_the_protocol() {
    let tmp = TempRoot::new();
    let (fetcher, regular, bold) = roboto_fixture();
    let font = install_with(&tmp.fonts(), ROBOTO_CSS_URL, &fetcher).expect("install");
    let css_path = font
        .css_href
        .strip_prefix(FONT_ORIGIN)
        .expect("local href")
        .to_string();
    let reply = serve(&Method::GET, &css_path, &tmp.fonts());
    assert_eq!(reply.status(), StatusCode::OK);
    let css = String::from_utf8(reply.body().to_vec()).expect("utf8 css");
    let mut resolved = Vec::new();
    for part in css.split("url(").skip(1) {
        let url = part.split(')').next().expect("closing paren");
        let path = url
            .strip_prefix(FONT_ORIGIN)
            .unwrap_or_else(|| panic!("non-local url {url}"));
        let font_reply = serve(&Method::GET, path, &tmp.fonts());
        assert_eq!(font_reply.status(), StatusCode::OK, "{url}");
        resolved.push(font_reply.body().to_vec());
    }
    resolved.sort();
    let mut expected = vec![regular, bold];
    expected.sort();
    assert_eq!(resolved, expected);
}

#[test]
fn register_adds_the_font_scheme_to_a_builder() {
    // Compiles and runs only if `register` has the `Builder<R> -> Builder<R>` shape of `icon_store::protocol::register`.
    let _builder = register(tauri::Builder::<tauri::test::MockRuntime>::new());
}

// ---------------------------------------------------------------------------
// Integrity of the installed fast path, staging hygiene, concurrency
// ---------------------------------------------------------------------------

#[test]
fn a_missing_or_empty_referenced_font_file_makes_the_install_incomplete_and_it_is_repaired() {
    for damage in ["missing", "empty"] {
        let tmp = TempRoot::new();
        installed(&tmp.fonts());
        let (_, font_path) = font_paths(&tmp.fonts());
        let file = tmp
            .fonts()
            .join(ROBOTO_ID)
            .join(font_path.rsplit('/').next().expect("name"));
        if damage == "missing" {
            std::fs::remove_file(&file).expect("remove");
        } else {
            std::fs::write(&file, b"").expect("truncate");
        }
        let (fetcher, _, _) = roboto_fixture();
        install_with(&tmp.fonts(), ROBOTO_CSS_URL, &fetcher).expect("repair");
        assert!(
            !fetcher.calls().is_empty(),
            "{damage}: reinstalled instead of trusting font.css"
        );
        assert!(
            std::fs::metadata(&file).expect("file back").len() > 0,
            "{damage}"
        );
        assert_eq!(
            dir_entries(&tmp.fonts()),
            vec![ROBOTO_ID.to_string()],
            "{damage}: no leftovers"
        );
    }
}

#[test]
fn an_empty_font_body_is_invalid() {
    let tmp = TempRoot::new();
    let url = format!("{GSTATIC}/empty.woff2");
    let fetcher = FakeFetcher::default()
        .with(ROBOTO_CSS_URL, face(&url))
        .with(&url, Vec::new());
    assert!(is_invalid(install_with(
        &tmp.fonts(),
        ROBOTO_CSS_URL,
        &fetcher
    )));
    assert!(dir_entries(&tmp.fonts()).is_empty());
}

#[test]
fn stale_staging_dirs_are_swept_but_a_fresh_one_of_a_concurrent_install_is_kept() {
    let tmp = TempRoot::new();
    let fresh = tmp.fonts().join(".staging-concurrent");
    std::fs::create_dir_all(fresh.join("x")).expect("fresh staging");
    installed(&tmp.fonts());
    assert!(
        fresh.is_dir(),
        "a young staging dir may belong to a running install"
    );
    sweep_stale_staging(&tmp.fonts(), std::time::Duration::ZERO);
    assert!(!fresh.exists(), "an aged staging dir is removed");
    assert!(
        tmp.fonts().join(ROBOTO_ID).join("font.css").is_file(),
        "installed fonts are never swept"
    );
}

#[test]
fn concurrent_installs_of_the_same_font_all_succeed_and_leave_one_complete_dir() {
    let tmp = TempRoot::new();
    let root = tmp.fonts();
    std::thread::scope(|scope| {
        for _ in 0..6 {
            scope.spawn(|| {
                let (fetcher, _, _) = roboto_fixture();
                install_with(&root, ROBOTO_CSS_URL, &fetcher).expect("concurrent install");
            });
        }
    });
    assert_eq!(dir_entries(&root), vec![ROBOTO_ID.to_string()]);
    let (css_path, font_path) = font_paths(&root);
    assert_eq!(
        serve(&Method::GET, &css_path, &root).status(),
        StatusCode::OK
    );
    assert_eq!(
        serve(&Method::GET, &font_path, &root).status(),
        StatusCode::OK
    );
}

// ---------------------------------------------------------------------------
// Startup restore of fonts saved before local storage existed
// ---------------------------------------------------------------------------

#[test]
fn saved_css_urls_selects_only_valid_unique_saved_urls() {
    let open_sans = "https://fonts.googleapis.com/css2?family=Open%2BSans&display=swap";
    let prefs = serde_json::json!({
        "fontId": "x",
        "customFonts": [
            { "cssUrl": ROBOTO_CSS_URL, "label": "Roboto" },
            { "cssUrl": ROBOTO_CSS_URL },
            { "cssUrl": "https://evil.example/css2?family=Roboto&display=swap" },
            { "cssUrl": 5 },
            { "label": "no url" },
            "not an object",
            { "cssUrl": open_sans }
        ]
    });
    assert_eq!(
        saved_css_urls(&prefs),
        vec![ROBOTO_CSS_URL.to_string(), open_sans.to_string()]
    );
    assert!(saved_css_urls(&serde_json::json!({})).is_empty());
    assert!(saved_css_urls(&serde_json::json!({ "customFonts": "nope" })).is_empty());
    assert!(saved_css_urls(&serde_json::Value::Null).is_empty());
}

#[test]
fn startup_install_restores_only_missing_saved_fonts_once() {
    let tmp = TempRoot::new();
    installed(&tmp.fonts());
    let open_sans = "https://fonts.googleapis.com/css2?family=Open%2BSans&display=swap".to_string();
    let urls = vec![ROBOTO_CSS_URL.to_string(), open_sans.clone()];
    let fetcher = FakeFetcher::default()
        .with(&open_sans, face(&format!("{GSTATIC}/os.woff2")))
        .with(&format!("{GSTATIC}/os.woff2"), b"os".to_vec());
    assert_eq!(install_missing(&tmp.fonts(), &urls, &fetcher, &|| true), 1);
    assert!(
        fetcher.calls().iter().all(|call| !call.contains("Roboto")),
        "the already installed font is not fetched: {:?}",
        fetcher.calls()
    );
    assert!(tmp
        .fonts()
        .join(font_id(&open_sans))
        .join("font.css")
        .is_file());
    let again = FakeFetcher::default();
    assert_eq!(install_missing(&tmp.fonts(), &urls, &again, &|| true), 0);
    assert!(again.calls().is_empty());
}

#[test]
fn startup_install_is_best_effort_and_stops_when_exit_begins() {
    let tmp = TempRoot::new();
    let open_sans = "https://fonts.googleapis.com/css2?family=Open%2BSans&display=swap".to_string();
    let urls = vec![ROBOTO_CSS_URL.to_string(), open_sans.clone()];
    // First font fails, the second still installs.
    let fetcher = FakeFetcher::default()
        .failing(ROBOTO_CSS_URL)
        .with(&open_sans, face(&format!("{GSTATIC}/os.woff2")))
        .with(&format!("{GSTATIC}/os.woff2"), b"os".to_vec());
    assert_eq!(install_missing(&tmp.fonts(), &urls, &fetcher, &|| true), 1);
    // Exit admitted: nothing is fetched.
    let tmp2 = TempRoot::new();
    let idle = FakeFetcher::default();
    assert_eq!(install_missing(&tmp2.fonts(), &urls, &idle, &|| false), 0);
    assert!(idle.calls().is_empty());
}

// ---------------------------------------------------------------------------
// Query strings: Tauri hands the handler `uri.path()` only, so a retry's `?r=n` never reaches `serve`.
// ---------------------------------------------------------------------------

#[test]
fn a_cache_busting_query_on_the_request_uri_is_not_part_of_the_path_the_handler_serves() {
    let tmp = TempRoot::new();
    installed(&tmp.fonts());
    let uri: tauri::http::Uri = format!("http://font.localhost/{ROBOTO_ID}/font.css?r=2")
        .parse()
        .expect("uri");
    assert_eq!(uri.path(), format!("/{ROBOTO_ID}/font.css"));
    assert_eq!(
        serve(&Method::GET, uri.path(), &tmp.fonts()).status(),
        StatusCode::OK
    );
    // A query that somehow stays in the path is still a strict-grammar 404.
    assert_eq!(
        serve(
            &Method::GET,
            &format!("/{ROBOTO_ID}/font.css?r=2"),
            &tmp.fonts()
        )
        .status(),
        StatusCode::NOT_FOUND
    );
}
