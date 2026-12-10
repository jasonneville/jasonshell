//! Island News tab backend: a fixed list of outlets' RSS/Atom feeds, clustered by event, an optional in-panel article
//! reader, an image byte proxy and the `news` UI-state writer. Design: docs/plans/island-news-tab.md and
//! docs/architecture/island-news.md.
//!
//! Privacy: only constant outlet URLs, the feed addresses the user added (`custom.rs`) and, for a story the user opens,
//! that story's own link leave the machine, over
//! https, with no cookies and no identifiers. Nothing about a request, a story, an id or reading behaviour is logged
//! or persisted by this module; stories live in memory only and are dropped 30 minutes after the last News view. The
//! only stored data is the `news` UI-state section (ids and numbers, plus the user's own outlets: name and feed address), written through `save_news_state` and the two outlet commands. The renderer
//! never names a URL: it names story ids and opaque image ids that Rust maps back to allowlisted links.

pub(crate) mod cluster;
pub(crate) mod custom;
pub(crate) mod feed;
pub(crate) mod image;
pub(crate) mod outlets;
pub(crate) mod reader;

use crate::ipc::{IpcError, IpcErrorCode};
use crate::sync_ext::LockExt;
use feed::ParsedStory;
use futures_util::StreamExt as _;
use outlets::{NewsTopic, Outlet, Region};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;
use tauri::{AppHandle, WebviewWindow};

const REQUEST_TIMEOUT: Duration = Duration::from_secs(8);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_REDIRECTS: usize = 3;
/// A feed body larger than this is never read or parsed.
pub(crate) const MAX_FEED_BYTES: usize = 512 * 1024;
const NEWS_USER_AGENT: &str = concat!("JasonShell/", env!("CARGO_PKG_VERSION"), " (island news)");
/// A built feed younger than this is served without a fetch.
pub(crate) const FRESH_MS: i64 = 10 * 60_000;
/// A forced refresh sooner than this after the last one is served from the cache.
pub(crate) const FORCE_MIN_GAP_MS: i64 = 60_000;
/// A failed source keeps its last stories for this long.
pub(crate) const RETAIN_MS: i64 = 3_600_000;
/// The cache is dropped this long after the last News view.
pub(crate) const VIEW_TTL_MS: i64 = 30 * 60_000;
pub(crate) const MAX_STORIES: usize = 300;
const MAX_PARALLEL_FETCHES: usize = 4;
const MAX_CACHED_ARTICLES: usize = 20;
const ARTICLE_CONCURRENCY: usize = 2;
const GLANCE_CANDIDATES: usize = 12;

static ARTICLE_GATE: tokio::sync::Semaphore =
    tokio::sync::Semaphore::const_new(ARTICLE_CONCURRENCY);

// ---- errors -----------------------------------------------------------------------------------

/// What can go wrong with a news request. Messages never carry a URL, a story id or a host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NewsError {
    Offline,
    Timeout,
    BadResponse,
    NotFound,
    InvalidInput,
    ShuttingDown,
    /// Adding an outlet: the limit of five custom outlets is reached.
    TooManyOutlets,
    /// Adding an outlet: that feed URL is already added.
    DuplicateOutlet,
    /// Adding an outlet: the address did not resolve, did not answer or answered with an error status.
    Unreachable,
    /// Adding an outlet: the answer is not an RSS or Atom feed we can use.
    NotAFeed,
}

impl NewsError {
    pub(crate) fn kind(&self) -> &'static str {
        match self {
            Self::Offline => "offline",
            Self::Timeout => "timeout",
            Self::BadResponse => "badResponse",
            Self::NotFound => "notFound",
            Self::InvalidInput => "invalidInput",
            Self::ShuttingDown => "shuttingDown",
            Self::TooManyOutlets => "tooManyOutlets",
            Self::DuplicateOutlet => "duplicateOutlet",
            Self::Unreachable => "unreachable",
            Self::NotAFeed => "notAFeed",
        }
    }

    pub(crate) fn to_ipc(self) -> IpcError {
        let (code, message) = match self {
            Self::Offline => (
                IpcErrorCode::Unavailable,
                "The news sources could not be reached",
            ),
            Self::Timeout => (IpcErrorCode::Timeout, "The news sources took too long"),
            Self::BadResponse => (
                IpcErrorCode::Unavailable,
                "A news source sent an unusable answer",
            ),
            Self::NotFound => (IpcErrorCode::NotFound, "That story is no longer available"),
            Self::InvalidInput => (IpcErrorCode::Invalid, "That news request is not valid"),
            Self::ShuttingDown => (IpcErrorCode::Cancelled, "The shell is closing"),
            Self::TooManyOutlets => (
                IpcErrorCode::Invalid,
                "You can add at most five outlets",
            ),
            Self::DuplicateOutlet => (IpcErrorCode::Invalid, "That outlet is already added"),
            Self::Unreachable => (IpcErrorCode::Unavailable, "That address could not be reached"),
            Self::NotAFeed => (IpcErrorCode::Invalid, "That address is not a news feed"),
        };
        IpcError::new(code, message).with_detail("kind", self.kind())
    }
}

impl From<NewsError> for IpcError {
    fn from(error: NewsError) -> Self {
        error.to_ipc()
    }
}

// ---- wire types -------------------------------------------------------------------------------

/// One story. `cluster_id` is the id of the story's cluster (its lead's id).
#[derive(Debug, Clone, PartialEq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct NewsStory {
    pub id: String,
    pub outlet_id: String,
    pub outlet_name: String,
    pub title: String,
    /// Plain text, at most 600 characters; empty when the feed had none.
    pub summary: String,
    #[specta(type = f64)]
    pub published_ms: i64,
    pub topic: NewsTopic,
    /// From a feed bound to the chosen region; such a story never appears in Top stories.
    pub local: bool,
    pub cluster_id: String,
    /// Opaque id for `news_image`; `None` when the feed carried no allowed thumbnail.
    pub image_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct NewsCluster {
    /// The lead story's id.
    pub id: String,
    pub lead_id: String,
    /// Every member including the lead, newest first.
    pub member_ids: Vec<String>,
    /// Distinct outlets among the members (the coverage breadth).
    pub outlet_count: u32,
    pub topic: NewsTopic,
    pub local: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct NewsOutlet {
    pub id: String,
    pub name: String,
    /// Opaque id for `news_image` (the outlet favicon).
    pub icon_id: Option<String>,
    /// True for an outlet the user added (it can be removed); false for the fixed allowlist and regional outlets.
    pub custom: bool,
}

/// A user-added outlet as stored in the `news` section (P3-B): its id (`u` + 8 hex of `sha256(feedUrl)`), the name derived
/// from the feed title and the https feed URL the user typed (normalised). The only URLs in the section; Rust is the only
/// writer (`news_add_outlet`, `news_remove_outlet`), `save_news_state` keeps the stored list whatever the renderer sends.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NewsCustomOutlet {
    pub id: String,
    pub name: String,
    pub feed_url: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct NewsFeed {
    /// Newest first.
    pub stories: Vec<NewsStory>,
    pub clusters: Vec<NewsCluster>,
    pub outlets: Vec<NewsOutlet>,
    #[specta(type = f64)]
    pub fetched_at_ms: i64,
    /// Outlets with at least one source that failed in the latest attempt.
    pub failed_outlets: Vec<String>,
    /// True when every fetch failed and this is the previous feed again.
    pub stale: bool,
    /// The Local section's region name (from the Weather default city); `None` hides Local.
    pub local_region: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "lowercase")]
pub enum NewsArticleStatus {
    Ok,
    Paywall,
    Unsupported,
}

#[derive(Debug, Clone, PartialEq, Serialize, specta::Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum NewsSpan {
    Text {
        text: String,
    },
    Em {
        text: String,
    },
    Strong {
        text: String,
    },
    /// A link is shown by its label and host only; the renderer never receives the address.
    Link {
        text: String,
        host: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, specta::Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum NewsBlock {
    Paragraph {
        spans: Vec<NewsSpan>,
    },
    /// `level` is 2 or 3.
    Heading {
        level: u8,
        text: String,
    },
    Quote {
        text: String,
    },
    List {
        ordered: bool,
        items: Vec<String>,
    },
    Image {
        #[serde(rename = "imageId")]
        image_id: String,
        alt: String,
        caption: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct NewsArticle {
    pub status: NewsArticleStatus,
    pub title: String,
    pub byline: Option<String>,
    /// The page's own description, shown under the headline.
    pub dek: Option<String>,
    #[specta(type = Option<f64>)]
    pub published_ms: Option<i64>,
    pub read_minutes: u16,
    /// "In short": up to 3 sentences the article already contains.
    pub summary: Vec<String>,
    pub blocks: Vec<NewsBlock>,
    pub hero_image_id: Option<String>,
    /// True when only the feed's own summary could be shown (the page and the feed carried no article text): the
    /// reader then offers "Open in browser for the full story". Always false for a full article.
    pub partial: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "lowercase")]
pub enum NewsTextSize {
    S,
    M,
    L,
    Xl,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "lowercase")]
pub enum NewsLineWidth {
    Narrow,
    Normal,
    Wide,
}

/// A learned weight in `[-1, 1]` and the time of its last write.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(deny_unknown_fields)]
pub struct NewsWeight {
    pub w: f64,
    #[specta(type = f64)]
    pub at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(deny_unknown_fields)]
pub struct NewsDismissed {
    pub topic: NewsTopic,
    #[specta(type = f64)]
    pub at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(deny_unknown_fields)]
pub struct NewsReadEntry {
    /// 16 lowercase hex characters (a story id).
    pub id: String,
    #[specta(type = f64)]
    pub at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(deny_unknown_fields)]
pub struct NewsReaderPrefs {
    pub size: NewsTextSize,
    pub width: NewsLineWidth,
}

/// The persisted News state (the `news` UI-state section). Ids and numbers, plus `custom_outlets` (the only URLs and names; written only by the outlet commands).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NewsState {
    pub version: u32,
    pub learning: bool,
    /// Keys are topic ids.
    pub topics: BTreeMap<String, NewsWeight>,
    /// Keys are outlet ids.
    pub outlets: BTreeMap<String, NewsWeight>,
    pub followed: Vec<NewsTopic>,
    pub muted: Vec<NewsTopic>,
    pub hidden_outlets: Vec<String>,
    pub dismissed: Vec<NewsDismissed>,
    pub read: Vec<NewsReadEntry>,
    pub reader: NewsReaderPrefs,
    /// User-added outlets (at most 5). Absent in sections written before P3-B, which read as empty; an older build
    /// rejects a section that has the key (the same accepted forward-compatibility limit as `weather.lastTab: "news"`).
    #[serde(default)]
    pub custom_outlets: Vec<NewsCustomOutlet>,
}

impl NewsState {
    /// The state of a user who has saved nothing yet.
    pub(crate) fn initial() -> Self {
        Self {
            version: 1,
            learning: true,
            topics: BTreeMap::new(),
            outlets: BTreeMap::new(),
            followed: Vec::new(),
            muted: Vec::new(),
            hidden_outlets: Vec::new(),
            dismissed: Vec::new(),
            read: Vec::new(),
            reader: NewsReaderPrefs {
                size: NewsTextSize::M,
                width: NewsLineWidth::Normal,
            },
            custom_outlets: Vec::new(),
        }
    }
}

// ---- client -----------------------------------------------------------------------------------

/// Whether a redirect may be followed: https, no credentials, the same host as the first request, at most 3 hops.
pub(crate) fn redirect_allowed(
    hops_so_far: usize,
    first_host: Option<&str>,
    next_scheme: &str,
    next_host: Option<&str>,
    next_has_credentials: bool,
) -> bool {
    hops_so_far < MAX_REDIRECTS
        && next_scheme == "https"
        && !next_has_credentials
        && first_host.is_some()
        && first_host == next_host
}

pub(crate) fn client() -> Result<&'static reqwest::Client, NewsError> {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    if let Some(client) = CLIENT.get() {
        return Ok(client);
    }
    let built = reqwest::Client::builder()
        .https_only(true)
        .user_agent(NEWS_USER_AGENT)
        .timeout(REQUEST_TIMEOUT)
        .connect_timeout(CONNECT_TIMEOUT)
        // Never use a system or environment proxy: a proxy resolves the name itself, which would skip the resolver below
        // (the SSRF guard). A machine that can only reach the internet through a proxy sees News as offline.
        .no_proxy()
        // Every name is resolved here and refused unless all its addresses are public (SSRF and DNS-rebinding guard).
        .dns_resolver(custom::resolver())
        // A redirect may only stay on the original host, over https, with no credentials (no cookie store either).
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            let url = attempt.url();
            let allowed = redirect_allowed(
                attempt.previous().len(),
                attempt
                    .previous()
                    .first()
                    .and_then(|first| first.host_str()),
                url.scheme(),
                url.host_str(),
                !url.username().is_empty() || url.password().is_some(),
            );
            if allowed {
                attempt.follow()
            } else {
                attempt.error("redirect leaves the news host")
            }
        }))
        .build()
        .map_err(|_| NewsError::Offline)?;
    Ok(CLIENT.get_or_init(|| built))
}

/// The error kind of a failed request. The URL names a story or a feed, so it is dropped first.
pub(crate) fn map_request_error(error: reqwest::Error) -> NewsError {
    let error = error.without_url();
    if error.is_timeout() {
        NewsError::Timeout
    } else if error.is_connect() {
        NewsError::Offline
    } else {
        NewsError::BadResponse
    }
}

pub(crate) struct Fetched {
    pub status: u16,
    pub body: Vec<u8>,
    pub content_type: Option<String>,
}

impl Fetched {
    pub(crate) fn is_success(&self) -> bool {
        (200..300).contains(&self.status)
    }
}

/// GETs `url` with a body cap enforced on `Content-Length` and while streaming. A non-success status returns without
/// reading a body.
pub(crate) async fn fetch_bytes(url: &str, cap: usize) -> Result<Fetched, NewsError> {
    fetch_with(url, cap, None).await
}

/// What a plain browser sends for a page (`Accept`, `Accept-Language`). The user agent stays the fixed News one, and
/// there is no `Accept-Encoding` (the client does not decompress) and no cookie, referrer or identifier.
pub(crate) const PAGE_ACCEPT: &str =
    "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8";
pub(crate) const PAGE_ACCEPT_LANGUAGE: &str = "en-US,en;q=0.9";

pub(crate) fn page_headers() -> reqwest::header::HeaderMap {
    use reqwest::header::{HeaderValue, ACCEPT, ACCEPT_LANGUAGE};
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert(ACCEPT, HeaderValue::from_static(PAGE_ACCEPT));
    headers.insert(
        ACCEPT_LANGUAGE,
        HeaderValue::from_static(PAGE_ACCEPT_LANGUAGE),
    );
    headers
}

/// `fetch_bytes` for an article page: the same client, caps and redirect rules, plus the browser-like headers.
pub(crate) async fn fetch_page(url: &str, cap: usize) -> Result<Fetched, NewsError> {
    fetch_with(url, cap, Some(page_headers())).await
}

async fn fetch_with(
    url: &str,
    cap: usize,
    headers: Option<reqwest::header::HeaderMap>,
) -> Result<Fetched, NewsError> {
    let mut request = client()?.get(url);
    if let Some(headers) = headers {
        request = request.headers(headers);
    }
    let mut response = request.send().await.map_err(map_request_error)?;
    let status = response.status().as_u16();
    let content_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .map(|value| value.to_ascii_lowercase());
    if !response.status().is_success() {
        return Ok(Fetched {
            status,
            body: Vec::new(),
            content_type,
        });
    }
    if response
        .content_length()
        .is_some_and(|length| length > cap as u64)
    {
        return Err(NewsError::BadResponse);
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(map_request_error)? {
        body.extend_from_slice(&chunk);
        if body.len() > cap {
            return Err(NewsError::BadResponse);
        }
    }
    Ok(Fetched {
        status,
        body,
        content_type,
    })
}

pub(crate) fn now_ms() -> i64 {
    crate::weather::now_ms()
}

// ---- sources and the feed build ---------------------------------------------------------------

/// One feed to fetch. `order` decides which duplicate wins: specific-topic feeds, then general ones, then regional.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Source {
    pub outlet: &'static Outlet,
    pub url: &'static str,
    pub topic: Option<NewsTopic>,
    pub local: bool,
    order: u8,
}

/// Every feed of every outlet plus the chosen region's feed.
#[cfg(test)]
pub(crate) fn sources(region: Option<&'static Region>) -> Vec<Source> {
    sources_with(region, &[])
}

/// `sources` plus the general feed of every user-added outlet (they rank with the other general feeds).
pub(crate) fn sources_with(
    region: Option<&'static Region>,
    custom: &[&'static Outlet],
) -> Vec<Source> {
    let mut out: Vec<Source> = Vec::new();
    for outlet in outlets::OUTLETS.iter().chain(custom.iter().copied()) {
        for feed in outlet.feeds {
            out.push(Source {
                outlet,
                url: feed.url,
                topic: feed.topic,
                local: false,
                order: if feed.topic.is_some() { 0 } else { 1 },
            });
        }
    }
    if let Some(region) = region {
        if let Some(outlet) = outlets::outlet(region.outlet) {
            out.push(Source {
                outlet,
                url: region.url,
                topic: None,
                local: true,
                order: 2,
            });
        }
    }
    out.sort_by_key(|source| source.order);
    out
}

#[derive(Debug, Clone)]
pub(crate) struct SourceEntry {
    pub stories: Vec<ParsedStory>,
    pub fetched_ms: i64,
}

#[derive(Debug, Clone)]
pub(crate) struct StoryRef {
    outlet: &'static Outlet,
    link: String,
    title: String,
    published_ms: i64,
    /// The feed's plain-text summary (at most 600 characters).
    summary: String,
    /// The feed thumbnail URL (an allowed image host), used as the hero of a feed-based reader page.
    image_url: Option<String>,
    /// The article markup the feed item carried, if any (memory only).
    content_html: Option<String>,
}

/// What the pill glance needs of a top cluster: filtered later by the user's hidden outlets and muted topics.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct GlanceCandidate {
    pub headline: String,
    pub outlet_id: String,
    pub outlet_name: String,
    pub topic: &'static str,
}

#[derive(Debug, Clone)]
pub(crate) struct Built {
    pub feed: NewsFeed,
    pub region: Option<&'static str>,
    /// The sorted custom outlet ids this feed was built for (a change refetches).
    pub custom_key: String,
    pub built_ms: i64,
    refs: HashMap<String, StoryRef>,
    pub glance: Vec<GlanceCandidate>,
}

struct Staged {
    story: ParsedStory,
    outlet: &'static Outlet,
    topic: NewsTopic,
    local: bool,
}

/// The outlets Following lists: the national allowlist, then the regional and user-added outlets that have a source in
/// this build (a regional outlet only while its region is the chosen one).
fn listed_outlets(sources: &[Source]) -> Vec<&'static Outlet> {
    let mut listed: Vec<&'static Outlet> = outlets::OUTLETS.iter().collect();
    for source in sources {
        if listed.iter().all(|known| known.id != source.outlet.id) {
            listed.push(source.outlet);
        }
    }
    listed
}

/// Builds the feed from the per-source entries: dedupes by story id (first source in `sources` order wins), drops
/// stories older than 48 h and sources older than 1 h, keeps the newest 300, tags topics, clusters and orders Top
/// stories candidates for the glance. Pure.
pub(crate) fn build_feed(
    sources: &[Source],
    entries: &HashMap<&'static str, SourceEntry>,
    failed_outlets: &[String],
    region: Option<&'static Region>,
    now_ms: i64,
) -> Built {
    let mut staged: Vec<Staged> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for source in sources {
        let Some(entry) = entries.get(source.url) else {
            continue;
        };
        if now_ms.saturating_sub(entry.fetched_ms) > RETAIN_MS {
            continue;
        }
        for story in &entry.stories {
            if now_ms.saturating_sub(story.published_ms) > feed::MAX_AGE_MS
                || story.published_ms - now_ms > feed::MAX_FUTURE_MS
                || !seen.insert(story.id.clone())
            {
                continue;
            }
            staged.push(Staged {
                topic: source
                    .topic
                    .unwrap_or_else(|| cluster::tag_topic(&story.title, &story.summary)),
                story: story.clone(),
                outlet: source.outlet,
                local: source.local,
            });
        }
    }
    staged.sort_by(|a, b| {
        b.story
            .published_ms
            .cmp(&a.story.published_ms)
            .then_with(|| a.story.id.cmp(&b.story.id))
    });
    staged.truncate(MAX_STORIES);

    let items: Vec<cluster::Item> = staged
        .iter()
        .map(|staged| cluster::Item {
            id: staged.story.id.clone(),
            outlet: staged.outlet.id.to_owned(),
            published_ms: staged.story.published_ms,
            tokens: cluster::tokenize(&staged.story.title),
        })
        .collect();
    let groups = cluster::cluster(&items);
    let mut cluster_of: Vec<String> = vec![String::new(); staged.len()];
    let mut clusters = Vec::with_capacity(groups.len());
    let mut candidates: Vec<(f64, i64, String, GlanceCandidate)> = Vec::new();
    for group in &groups {
        let lead = &staged[group.lead];
        let id = lead.story.id.clone();
        for member in &group.members {
            cluster_of[*member] = id.clone();
        }
        let local = group.members.iter().all(|member| staged[*member].local);
        clusters.push(NewsCluster {
            id: id.clone(),
            lead_id: id.clone(),
            member_ids: group
                .members
                .iter()
                .map(|member| staged[*member].story.id.clone())
                .collect(),
            outlet_count: u32::try_from(group.outlet_count).unwrap_or(u32::MAX),
            topic: lead.topic,
            local,
        });
        if !local {
            candidates.push((
                cluster::top_score(
                    now_ms.saturating_sub(lead.story.published_ms),
                    group.outlet_count,
                    group.members.len(),
                ),
                lead.story.published_ms,
                id,
                GlanceCandidate {
                    headline: lead.story.title.clone(),
                    outlet_id: lead.outlet.id.to_owned(),
                    outlet_name: outlets::shown_name(lead.outlet),
                    topic: lead.topic.id(),
                },
            ));
        }
    }
    candidates.sort_by(|a, b| {
        b.0.partial_cmp(&a.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| a.2.cmp(&b.2))
    });
    let glance = candidates
        .into_iter()
        .take(GLANCE_CANDIDATES)
        .map(|(_, _, _, candidate)| candidate)
        .collect();

    let mut refs = HashMap::with_capacity(staged.len());
    let mut stories = Vec::with_capacity(staged.len());
    for (index, mut staged) in staged.into_iter().enumerate() {
        let image_id = staged
            .story
            .image_url
            .as_deref()
            .and_then(|url| image::register(staged.outlet, url, false));
        refs.insert(
            staged.story.id.clone(),
            StoryRef {
                outlet: staged.outlet,
                link: staged.story.link.clone(),
                title: staged.story.title.clone(),
                published_ms: staged.story.published_ms,
                summary: staged.story.summary.clone(),
                image_url: staged.story.image_url.clone(),
                content_html: staged.story.content_html.take(),
            },
        );
        stories.push(NewsStory {
            id: staged.story.id,
            outlet_id: staged.outlet.id.to_owned(),
            outlet_name: outlets::shown_name(staged.outlet),
            title: staged.story.title,
            summary: staged.story.summary,
            published_ms: staged.story.published_ms,
            topic: staged.topic,
            local: staged.local,
            cluster_id: std::mem::take(&mut cluster_of[index]),
            image_id,
        });
    }
    let mut failed: Vec<String> = failed_outlets.to_vec();
    failed.sort();
    failed.dedup();
    Built {
        feed: NewsFeed {
            stories,
            clusters,
            outlets: listed_outlets(sources)
                .into_iter()
                .map(|outlet| NewsOutlet {
                    id: outlet.id.to_owned(),
                    name: outlets::shown_name(outlet),
                    icon_id: image::register_favicon(outlet),
                    custom: outlets::is_custom(outlet),
                })
                .collect(),
            fetched_at_ms: now_ms,
            failed_outlets: failed,
            stale: false,
            local_region: region.map(|region| region.label.to_owned()),
        },
        region: region.map(|region| region.id),
        custom_key: String::new(),
        built_ms: now_ms,
        refs,
        glance,
    }
}

// ---- cache ------------------------------------------------------------------------------------

#[derive(Default)]
struct Cache {
    sources: HashMap<&'static str, SourceEntry>,
    built: Option<Built>,
    last_force_ms: i64,
    last_view_ms: i64,
    articles: VecDeque<(String, NewsArticle)>,
}

static CACHE: Mutex<Option<Cache>> = Mutex::new(None);

fn with_cache<R>(work: impl FnOnce(&mut Cache) -> R) -> R {
    let mut guard = CACHE.lock_or_recover();
    work(guard.get_or_insert_with(Cache::default))
}

/// Drops everything held in memory (the cache, the article cache and the image registry and bytes).
pub(crate) fn clear_cache() {
    *CACHE.lock_or_recover() = None;
    image::clear();
}

/// Records a News view and drops a cache that went unviewed for 30 minutes.
fn touch(now_ms: i64) {
    let expired = with_cache(|cache| {
        let expired =
            cache.last_view_ms != 0 && now_ms.saturating_sub(cache.last_view_ms) > VIEW_TTL_MS;
        if !expired {
            cache.last_view_ms = now_ms;
        }
        expired
    });
    if expired {
        clear_cache();
        with_cache(|cache| cache.last_view_ms = now_ms);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Decision {
    Serve,
    Fetch,
}

/// Serve the built feed when it is for this region and fresh (under 10 minutes), or when a forced refresh comes within
/// a minute of the last one; otherwise fetch. With nothing built there is always a fetch.
pub(crate) fn decide(
    built_region_matches: Option<bool>,
    built_age_ms: i64,
    force: bool,
    since_last_force_ms: i64,
) -> Decision {
    match built_region_matches {
        None | Some(false) => Decision::Fetch,
        Some(true) => {
            if force {
                if since_last_force_ms < FORCE_MIN_GAP_MS {
                    Decision::Serve
                } else {
                    Decision::Fetch
                }
            } else if built_age_ms < FRESH_MS {
                Decision::Serve
            } else {
                Decision::Fetch
            }
        }
    }
}

async fn fetch_source(source: &Source, now_ms: i64) -> Result<Vec<ParsedStory>, NewsError> {
    let fetched = fetch_bytes(source.url, MAX_FEED_BYTES).await?;
    if !fetched.is_success() {
        return Err(NewsError::BadResponse);
    }
    feed::parse_feed(&fetched.body, source.outlet, now_ms)
}

/// After every fetch failed: marks the built feed stale and returns it. The mark is kept on the build, so a forced Retry
/// served from it within the minute (see `decide`) still tells the UI to keep its offline banner.
fn mark_stale(cache: &mut Cache) -> Option<NewsFeed> {
    let built = cache.built.as_mut()?;
    built.feed.stale = true;
    Some(built.feed.clone())
}

/// Serves or refreshes the feed for `region`. All fetches run in parallel, four at a time.
async fn service_feed(
    region: Option<&'static Region>,
    custom: Vec<&'static Outlet>,
    force: bool,
) -> Result<NewsFeed, NewsError> {
    let now = now_ms();
    touch(now);
    let region_id = region.map(|region| region.id);
    let mut ids: Vec<&str> = custom.iter().map(|outlet| outlet.id).collect();
    ids.sort_unstable();
    let custom_key = ids.join(",");
    let served = with_cache(|cache| {
        let decision = decide(
            cache
                .built
                .as_ref()
                .map(|built| built.region == region_id && built.custom_key == custom_key),
            cache
                .built
                .as_ref()
                .map_or(0, |built| now.saturating_sub(built.built_ms)),
            force,
            now.saturating_sub(cache.last_force_ms),
        );
        match (decision, &cache.built) {
            (Decision::Serve, Some(built)) => Some(built.feed.clone()),
            _ => None,
        }
    });
    if let Some(feed) = served {
        return Ok(feed);
    }
    if force {
        with_cache(|cache| cache.last_force_ms = now);
    }
    let plan = sources_with(region, &custom);
    let results: Vec<(Source, Result<Vec<ParsedStory>, NewsError>)> =
        futures_util::stream::iter(plan.iter().copied().map(|source| async move {
            let result = fetch_source(&source, now).await;
            (source, result)
        }))
        .buffer_unordered(MAX_PARALLEL_FETCHES)
        .collect()
        .await;
    let mut failed: Vec<String> = Vec::new();
    let mut errors: Vec<NewsError> = Vec::new();
    let mut fresh: Vec<(&'static str, SourceEntry)> = Vec::new();
    for (source, result) in results {
        match result {
            Ok(stories) => fresh.push((
                source.url,
                SourceEntry {
                    stories,
                    fetched_ms: now,
                },
            )),
            Err(error) => {
                errors.push(error);
                failed.push(source.outlet.id.to_owned());
            }
        }
    }
    let all_failed = fresh.is_empty();
    with_cache(|cache| {
        if all_failed {
            return match mark_stale(cache) {
                Some(feed) => Ok(feed),
                None => Err(if errors.iter().all(|error| *error == NewsError::Timeout) {
                    NewsError::Timeout
                } else {
                    NewsError::Offline
                }),
            };
        }
        for (url, entry) in fresh {
            cache.sources.insert(url, entry);
        }
        let mut built = build_feed(&plan, &cache.sources, &failed, region, now);
        built.custom_key = custom_key;
        let feed = built.feed.clone();
        cache.built = Some(built);
        Ok(feed)
    })
}

/// The top clusters' headlines for the pill glance, `None`-free: empty when nothing is cached or the cache expired.
/// Never fetches.
pub(crate) fn glance_candidates() -> Vec<GlanceCandidate> {
    let now = now_ms();
    let expired = with_cache(|cache| {
        cache.last_view_ms != 0 && now.saturating_sub(cache.last_view_ms) > VIEW_TTL_MS
    });
    if expired {
        clear_cache();
        return Vec::new();
    }
    with_cache(|cache| {
        cache
            .built
            .as_ref()
            .map(|built| built.glance.clone())
            .unwrap_or_default()
    })
}

fn story_ref(story_id: &str) -> Result<StoryRef, NewsError> {
    if !feed::is_story_id(story_id) {
        return Err(NewsError::InvalidInput);
    }
    with_cache(|cache| {
        cache
            .built
            .as_ref()
            .and_then(|built| built.refs.get(story_id).cloned())
    })
    .ok_or(NewsError::NotFound)
}

// ---- the chosen region ------------------------------------------------------------------------

/// The Local region for the Weather default city (or the first saved city when no default is set); `None` when there
/// is no city or no regional feed for it.
pub(crate) fn region_for_weather(state: &crate::weather::WeatherState) -> Option<&'static Region> {
    let city = state
        .default_city_id
        .as_deref()
        .and_then(|id| state.cities.iter().find(|city| city.id == id))
        .or_else(|| state.cities.first())?;
    outlets::region_for(&city.country_code, city.admin1.as_deref())
}

/// What a feed request reads from the saved sections: the Local region and the user-added outlets.
struct Inputs {
    region: Option<&'static Region>,
    custom: Vec<&'static Outlet>,
}

/// Reads the Weather default city (region) and the saved custom outlets. An entry that is not valid is skipped, and the
/// active custom set is replaced by what is saved, so a removed or invalid outlet stops resolving (images included).
fn selected_inputs(app: &AppHandle) -> Result<Inputs, IpcError> {
    let store = crate::ui_state::store_for_app(app)?;
    let weather = store.section(crate::ui_state::UiStateSectionName::Weather)?;
    let region = weather
        .value
        .and_then(|value| serde_json::from_value::<crate::weather::WeatherState>(value).ok())
        .and_then(|state| region_for_weather(&state));
    let saved = store.section(crate::ui_state::UiStateSectionName::News)?;
    let custom: Vec<&'static Outlet> = saved
        .value
        .and_then(|value| serde_json::from_value::<NewsState>(value).ok())
        .map(|state| state.custom_outlets)
        .unwrap_or_default()
        .iter()
        .filter_map(custom::outlet_for)
        .take(custom::MAX_CUSTOM_OUTLETS)
        .collect();
    outlets::set_active_custom(custom.clone());
    Ok(Inputs { region, custom })
}

// ---- state write ------------------------------------------------------------------------------

/// Replaces the `customOutlets` of `next` with those of the saved section (the key is written only when non-empty, so a
/// section without custom outlets stays readable by builds that predate them).
fn keep_saved_custom_outlets(next: &mut Value, saved: Option<&Value>) {
    let Some(object) = next.as_object_mut() else {
        return;
    };
    object.remove("customOutlets");
    let kept = saved
        .and_then(|saved| saved.get("customOutlets"))
        .filter(|list| list.as_array().is_some_and(|list| !list.is_empty()));
    if let Some(kept) = kept {
        object.insert("customOutlets".to_owned(), kept.clone());
    }
}

/// What `save_news_state` does inside the blocking lane: validates and writes only the `news` section.
/// `Some(revision)` is a compare-and-swap (a lost race is `stale`); `None` overwrites, retrying a few lost races.
/// Returns the section revision after the write.
pub(crate) fn apply_news_state(
    store: &crate::ui_state::UiStateStore,
    value: Value,
    expected_revision: Option<u32>,
) -> Result<u32, IpcError> {
    use crate::ui_state::{SaveUiStateRequest, UiStateSectionName};
    let section = UiStateSectionName::News;
    let mut attempts = if expected_revision.is_some() { 1 } else { 3 };
    loop {
        let current = store.section(section)?;
        let expected = expected_revision.unwrap_or(current.revision);
        // The renderer never writes the custom outlets (they hold URLs): whatever it sent is replaced by the saved list.
        let mut next = value.clone();
        keep_saved_custom_outlets(&mut next, current.value.as_ref());
        let request = SaveUiStateRequest {
            section,
            expected_revision: expected,
            value: next,
        };
        match store.save(request) {
            Ok(snapshot) => return Ok(snapshot.news.revision),
            Err(error) if error.code == IpcErrorCode::Stale && attempts > 1 => attempts -= 1,
            Err(error) => return Err(error),
        }
    }
}

// ---- commands ---------------------------------------------------------------------------------

/// The cached or freshly fetched feed. Island panel only. `force` is honoured at most once a minute.
#[tauri::command]
#[specta::specta]
pub async fn news_feed(
    window: WebviewWindow,
    app: AppHandle,
    force: bool,
) -> Result<NewsFeed, IpcError> {
    crate::ipc::policy::authorize(&window, "news_feed")?;
    crate::graceful_exit::while_running(&app, || ())
        .map_err(|_| NewsError::ShuttingDown.to_ipc())?;
    let inputs_app = app.clone();
    let inputs =
        crate::ipc::blocking::run_blocking_ipc("news_feed", move || selected_inputs(&inputs_app))
            .await?;
    let feed = service_feed(inputs.region, inputs.custom, force).await?;
    crate::island_glance::news_changed(&app);
    Ok(feed)
}

/// What step one of the reader ladder (the article page) produced.
pub(crate) enum PageResult {
    /// The page was not fetched (the outlet's `extract` flag is off) or was not an HTML page.
    Skipped,
    /// The request failed; the ladder still tries the feed, and this is the answer only if the feed has nothing.
    Failed(NewsError),
    /// HTTP 401, 402 or 403: the paywall card, never worked around.
    Paywall,
    Html(Vec<u8>),
}

/// Fetches a story's own page (two at a time) with the browser-like headers. A shutdown is the only error returned;
/// every other failure becomes `PageResult::Failed` so the ladder can fall back to the feed.
async fn fetch_article_page(link: &str) -> Result<PageResult, IpcError> {
    let permit = ARTICLE_GATE
        .acquire()
        .await
        .map_err(|_| NewsError::ShuttingDown.to_ipc())?;
    let fetched = fetch_page(link, reader::MAX_HTML_BYTES).await;
    drop(permit);
    Ok(page_result(fetched))
}

fn page_result(fetched: Result<Fetched, NewsError>) -> PageResult {
    let fetched = match fetched {
        Ok(fetched) => fetched,
        Err(error) => return PageResult::Failed(error),
    };
    match fetched.status {
        401..=403 => return PageResult::Paywall,
        404 | 410 => return PageResult::Failed(NewsError::NotFound),
        _ if !fetched.is_success() => return PageResult::Failed(NewsError::BadResponse),
        _ => {}
    }
    if fetched
        .content_type
        .as_deref()
        .is_some_and(|kind| !kind.contains("html"))
    {
        return PageResult::Skipped;
    }
    PageResult::Html(fetched.body)
}

/// The reader ladder (plan 15, P3-A1): the article page; else the article text embedded in the feed item
/// (`content:encoded` or Atom `content`); else the feed summary as a short page marked `partial` (the UI offers "Open in
/// browser for the full story"). `unsupported` only when all three yield nothing. A paywall is final: the card stays.
/// When the outlet's `extract` flag is off, the page and the feed's full text are not used; only the summary is.
pub(crate) fn resolve_article(
    story: &StoryRef,
    page: PageResult,
) -> Result<NewsArticle, NewsError> {
    let mut failure = None;
    match page {
        PageResult::Paywall => {
            return Ok(reader::bare(
                NewsArticleStatus::Paywall,
                &story.title,
                Some(story.published_ms),
            ));
        }
        PageResult::Html(body) if story.outlet.extract => {
            let html = String::from_utf8_lossy(&body);
            let article = reader::extract(&html, story.outlet, &story.title, story.published_ms);
            if article.status != NewsArticleStatus::Unsupported {
                return Ok(article);
            }
        }
        PageResult::Failed(error) => failure = Some(error),
        PageResult::Html(_) | PageResult::Skipped => {}
    }
    let item = reader::FeedItem {
        outlet: story.outlet,
        title: &story.title,
        published_ms: story.published_ms,
        summary: &story.summary,
        image_url: story.image_url.as_deref(),
        content_html: story
            .content_html
            .as_deref()
            .filter(|_| story.outlet.extract),
    };
    if let Some(article) = reader::from_feed(&item) {
        return Ok(article);
    }
    if let Some(article) = reader::from_summary(&item) {
        return Ok(article);
    }
    match failure {
        Some(error) => Err(error),
        None => Ok(reader::bare(
            NewsArticleStatus::Unsupported,
            &story.title,
            Some(story.published_ms),
        )),
    }
}

/// One story's article for the reader. Island panel only; `storyId` must be in the current cache.
#[tauri::command]
#[specta::specta]
pub async fn news_article(
    window: WebviewWindow,
    app: AppHandle,
    story_id: String,
) -> Result<NewsArticle, IpcError> {
    crate::ipc::policy::authorize(&window, "news_article")?;
    crate::graceful_exit::while_running(&app, || ())
        .map_err(|_| NewsError::ShuttingDown.to_ipc())?;
    touch(now_ms());
    let story = story_ref(&story_id)?;
    if let Some(hit) = with_cache(|cache| {
        cache
            .articles
            .iter()
            .find(|(id, _)| *id == story_id)
            .map(|(_, article)| article.clone())
    }) {
        return Ok(hit);
    }
    let page = if story.outlet.extract {
        fetch_article_page(&story.link).await?
    } else {
        PageResult::Skipped
    };
    // A page that failed on the network is not cached, so a retry can still reach the full article.
    let cacheable = !matches!(
        page,
        PageResult::Failed(NewsError::Offline | NewsError::Timeout)
    );
    let article = crate::ipc::blocking::run_blocking_ipc("news_article", move || {
        resolve_article(&story, page).map_err(NewsError::to_ipc)
    })
    .await?;
    with_cache(|cache| {
        if cacheable && cache.articles.iter().all(|(id, _)| *id != story_id) {
            if cache.articles.len() >= MAX_CACHED_ARTICLES {
                cache.articles.pop_front();
            }
            cache
                .articles
                .push_back((story_id.clone(), article.clone()));
        }
    });
    Ok(article)
}

/// Bytes of one registered image (a thumbnail, an article image or an outlet favicon). Island panel only; the id is
/// opaque and never a URL. Raw response, typed by hand in `src/ipc/rawCommands.ts`.
#[tauri::command]
pub async fn news_image(
    window: WebviewWindow,
    app: AppHandle,
    image_id: String,
) -> Result<tauri::ipc::Response, IpcError> {
    crate::ipc::policy::authorize(&window, "news_image")?;
    crate::graceful_exit::while_running(&app, || ())
        .map_err(|_| NewsError::ShuttingDown.to_ipc())?;
    if !feed::is_story_id(&image_id) {
        return Err(NewsError::InvalidInput.to_ipc());
    }
    let bytes = image::load(&image_id).await?;
    Ok(tauri::ipc::Response::new(bytes))
}

/// Opens the story's own cached link in the default browser. Island panel only; the renderer cannot supply a URL.
#[tauri::command]
#[specta::specta]
pub async fn news_open_original(
    window: WebviewWindow,
    app: AppHandle,
    story_id: String,
) -> Result<(), IpcError> {
    crate::ipc::policy::authorize(&window, "news_open_original")?;
    crate::graceful_exit::while_running(&app, || ())
        .map_err(|_| NewsError::ShuttingDown.to_ipc())?;
    let link = story_ref(&story_id)?.link;
    // ShellExecute may load protocol handlers or show a prompt: it runs on the interactive worker.
    crate::ipc::blocking::run_blocking("news_open_original", move || {
        crate::search::providers::web::validate_search_open_url(&link)?;
        crate::search_panel::open_search_url_blocking(link)
    })
    .await
    .map_err(|_| IpcError::unavailable("The browser could not be opened"))
}

/// Writes the story's own cached link to the clipboard. Island panel only; the renderer cannot supply a URL.
#[tauri::command]
#[specta::specta]
pub async fn news_copy_link(
    window: WebviewWindow,
    app: AppHandle,
    story_id: String,
) -> Result<(), IpcError> {
    crate::ipc::policy::authorize(&window, "news_copy_link")?;
    crate::graceful_exit::while_running(&app, || ())
        .map_err(|_| NewsError::ShuttingDown.to_ipc())?;
    let link = story_ref(&story_id)?.link;
    crate::ipc::blocking::run_blocking("news_copy_link", move || {
        crate::speech_clipboard::write_unicode_text(&link)
            .map_err(|_| "The link could not be copied".to_owned())
    })
    .await
    .map_err(IpcError::unavailable)
}

/// Saves the News state (learned weights, follows, hidden outlets, read ids, reader options) to the `news` UI-state
/// section only.
#[tauri::command]
#[specta::specta]
pub async fn save_news_state(
    window: WebviewWindow,
    app_handle: AppHandle,
    value: NewsState,
    expected_revision: Option<u32>,
) -> Result<u32, IpcError> {
    crate::ipc::policy::authorize(&window, "save_news_state")?;
    let admission = crate::graceful_exit::admit_mutation(&app_handle)
        .map_err(|_| NewsError::ShuttingDown.to_ipc())?;
    let value = serde_json::to_value(&value)
        .map_err(|_| IpcError::invalid("The news settings could not be read"))?;
    let notifier = app_handle.clone();
    let (revision, changed) =
        crate::ipc::blocking::run_blocking_ipc("save_news_state", move || {
            let _admission = admission;
            let store = crate::ui_state::store_for_app(&app_handle)?;
            let section = crate::ui_state::UiStateSectionName::News;
            let before = store.section_revision(section)?;
            let revision = apply_news_state(store, value, expected_revision)?;
            Ok((revision, revision != before))
        })
        .await?;
    if changed {
        crate::ui_state::notify_changed(&notifier);
    }
    Ok(revision)
}

// ---- custom outlets (P3-B) --------------------------------------------------------------------

/// The saved state of `section`, or the initial one when nothing is saved. A saved value that does not parse is an error
/// (it is never overwritten from here).
fn saved_state(section: &crate::ui_state::UiStateSection) -> Result<NewsState, NewsError> {
    match &section.value {
        None => Ok(NewsState::initial()),
        Some(value) => serde_json::from_value::<NewsState>(value.clone())
            .map_err(|_| NewsError::BadResponse),
    }
}

/// Compare-and-swap edit of the saved custom outlets: `edit` sees the freshly read state and returns the error to
/// report, or `Ok` after changing it. A lost race re-reads and runs `edit` again (`update_section_with_retry`).
fn edit_custom_outlets(
    app: &AppHandle,
    mut edit: impl FnMut(&mut NewsState) -> Result<(), NewsError>,
) -> Result<(), IpcError> {
    let mut outcome: Result<(), NewsError> = Ok(());
    crate::ui_state::update_section_with_retry(
        app,
        crate::ui_state::UiStateSectionName::News,
        |section| {
            outcome = Ok(());
            let mut state = match saved_state(section) {
                Ok(state) => state,
                Err(error) => {
                    outcome = Err(error);
                    return None;
                }
            };
            if let Err(error) = edit(&mut state) {
                outcome = Err(error);
                return None;
            }
            let mut value = serde_json::to_value(&state).ok()?;
            // An empty list is not written: the section stays readable by builds that predate custom outlets.
            if state.custom_outlets.is_empty() {
                value.as_object_mut()?.remove("customOutlets");
            }
            Some(value)
        },
    )?;
    outcome.map_err(NewsError::to_ipc)
}

/// Adds one outlet the user typed. Island panel only. Rust validates the address (https, port 443, a real DNS name that
/// resolves only to public addresses), fetches it with the News client (512 KiB, same-host https redirects), requires an
/// RSS or Atom feed with at least one story from the last 48 hours on its own domain, names it from the feed title and
/// stores `{id, name, feedUrl}` in the `news` section. The renderer receives the outlet, never another URL.
#[tauri::command]
#[specta::specta]
pub async fn news_add_outlet(
    window: WebviewWindow,
    app: AppHandle,
    feed_url: String,
) -> Result<NewsOutlet, IpcError> {
    crate::ipc::policy::authorize(&window, "news_add_outlet")?;
    crate::graceful_exit::while_running(&app, || ())
        .map_err(|_| NewsError::ShuttingDown.to_ipc())?;
    let valid = custom::parse_feed_url(&feed_url)?;
    let id = custom::feed_id(&valid.url);
    // Refuse a full list or a duplicate before any network traffic.
    let check_app = app.clone();
    crate::ipc::blocking::run_blocking_ipc("news_add_outlet", move || {
        let section = crate::ui_state::store_for_app(&check_app)?
            .section(crate::ui_state::UiStateSectionName::News)?;
        let state = saved_state(&section)?;
        if state.custom_outlets.iter().any(|entry| entry.id == id) {
            return Err(NewsError::DuplicateOutlet.to_ipc());
        }
        if state.custom_outlets.len() >= custom::MAX_CUSTOM_OUTLETS {
            return Err(NewsError::TooManyOutlets.to_ipc());
        }
        Ok(())
    })
    .await?;
    let entry = custom::probe(&valid, now_ms()).await?;
    // Interned only now that the probe passed: a failed probe spends no slot. A full table is a distinct, reported error.
    let outlet = custom::intern(&entry).map_err(|error| match error {
        custom::InternError::Full => NewsError::TooManyOutlets,
        custom::InternError::Invalid => NewsError::InvalidInput,
    })?;
    let admission = crate::graceful_exit::admit_mutation(&app)
        .map_err(|_| NewsError::ShuttingDown.to_ipc())?;
    let write_app = app.clone();
    let stored = entry.clone();
    let changed = crate::ipc::blocking::run_blocking_ipc("news_add_outlet", move || {
        let _admission = admission;
        edit_custom_outlets(&write_app, |state| {
            if state.custom_outlets.iter().any(|known| known.id == stored.id) {
                return Err(NewsError::DuplicateOutlet);
            }
            if state.custom_outlets.len() >= custom::MAX_CUSTOM_OUTLETS {
                return Err(NewsError::TooManyOutlets);
            }
            state.custom_outlets.push(stored.clone());
            Ok(())
        })
    })
    .await;
    changed?;
    outlets::activate_custom(outlet);
    Ok(NewsOutlet {
        id: entry.id,
        name: outlets::shown_name(outlet),
        icon_id: image::register_favicon(outlet),
        custom: true,
    })
}

/// Removes one user-added outlet by id. Island panel only. The saved outlet, its learned weight and its hidden flag go in
/// one write; the in-memory caches (feeds, articles, images) are dropped so nothing of it outlives the removal.
#[tauri::command]
#[specta::specta]
pub async fn news_remove_outlet(
    window: WebviewWindow,
    app: AppHandle,
    outlet_id: String,
) -> Result<(), IpcError> {
    crate::ipc::policy::authorize(&window, "news_remove_outlet")?;
    let admission = crate::graceful_exit::admit_mutation(&app)
        .map_err(|_| NewsError::ShuttingDown.to_ipc())?;
    if !custom::is_custom_id_shape(&outlet_id) {
        return Err(NewsError::InvalidInput.to_ipc());
    }
    let write_app = app.clone();
    let id = outlet_id.clone();
    crate::ipc::blocking::run_blocking_ipc("news_remove_outlet", move || {
        let _admission = admission;
        edit_custom_outlets(&write_app, |state| {
            let before = state.custom_outlets.len();
            state.custom_outlets.retain(|entry| entry.id != id);
            if state.custom_outlets.len() == before {
                return Err(NewsError::NotFound);
            }
            state.outlets.remove(&id);
            state.hidden_outlets.retain(|hidden| *hidden != id);
            Ok(())
        })
    })
    .await?;
    outlets::deactivate_custom(&outlet_id);
    custom::release(&outlet_id);
    clear_cache();
    Ok(())
}

#[cfg(test)]
#[path = "news_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "news_custom_tests.rs"]
mod custom_tests;
