//! User-added outlets (plan section 15, P3-B). The user types one https feed URL; Rust validates it, resolves it, fetches
//! it with the same client, caps and DOCTYPE rejection as the fixed outlets, derives a name, and stores
//! `{id, name, feedUrl}` in the `news` UI-state section. Threat review: docs/architecture/island-news.md.
//!
//! The rules (all of them re-checked at every fetch, not only at add time):
//! - https only, port 443 (or none), no user info, no IP literal, no `localhost`, `.local`, `.internal` and similar names;
//! - the host must resolve, and EVERY address it resolves to must be public (see `is_blocked_ip`). The check runs inside
//!   the client's DNS resolver (`PublicResolver`), so the address that is checked is the address that is connected to:
//!   a rebinding answer between a check and a connect cannot slip through, and the same applies to redirects;
//! - a story link or image of a custom outlet is kept only on the feed host or a subdomain of its registrable domain.

use super::outlets::{Feed, Outlet};
use super::{feed, NewsCustomOutlet, NewsError, MAX_FEED_BYTES};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// At most this many user-added outlets.
pub(crate) const MAX_CUSTOM_OUTLETS: usize = 5;
/// A feed URL is at most this many characters.
pub(crate) const MAX_FEED_URL_CHARS: usize = 512;
/// An outlet name is at most this many characters.
pub(crate) const MAX_NAME_CHARS: usize = 40;
/// Distinct outlet definitions kept for the life of the process (see `outlet_for`).
const MAX_INTERNED: usize = 64;
const RESOLVE_TIMEOUT: Duration = Duration::from_secs(5);

/// Name suffixes that are never a news host.
const BLOCKED_SUFFIXES: &[&str] = &[
    "localhost",
    "local",
    "internal",
    "localdomain",
    "lan",
    "home.arpa",
    "arpa",
];

/// Suffixes under which the registrable domain has three labels instead of two: common multi-part public suffixes and
/// shared-hosting suffixes where every customer owns a subdomain. This is a small heuristic, not the Public Suffix List:
/// a suffix missing from it widens "same site" to the whole suffix (for example `example.com.xx` would allow every
/// `*.com.xx`), and an unlisted shared host does the same. The list errs on the side of common cases.
const THREE_LABEL_SUFFIXES: &[&str] = &[
    "co.uk", "org.uk", "me.uk", "ac.uk", "gov.uk", "ltd.uk", "plc.uk", "net.uk", "sch.uk", "com.au", "net.au",
    "org.au", "edu.au", "gov.au", "co.nz", "org.nz", "net.nz", "govt.nz", "co.jp", "or.jp", "ne.jp", "ac.jp",
    "co.in", "net.in", "org.in", "gov.in", "co.za", "org.za", "com.br", "net.br", "org.br", "com.mx", "com.ar",
    "com.cn", "net.cn", "org.cn", "gov.cn", "com.hk", "com.sg", "com.tw", "com.tr", "com.my", "com.ph", "co.id",
    "co.kr", "or.kr", "co.il", "co.ke", "com.ng", "com.pk", "com.eg", "com.sa", "com.ua", "com.pl", "com.pt",
    // Shared hosting: one subdomain per customer.
    "github.io", "gitlab.io", "blogspot.com", "wordpress.com", "substack.com", "medium.com", "tumblr.com",
    "netlify.app", "vercel.app", "pages.dev", "workers.dev", "web.app", "firebaseapp.com", "herokuapp.com",
    "appspot.com", "onrender.com", "fly.dev", "azurewebsites.net", "cloudfront.net", "s3.amazonaws.com",
    "ghost.io", "wixsite.com", "weebly.com", "squarespace.com", "bearblog.dev", "hashnode.dev", "dev.to",
    "neocities.org", "glitch.me", "codeberg.page", "pythonanywhere.com", "myshopify.com", "co.com", "com.es",
];

/// Entries of `THREE_LABEL_SUFFIXES` that are also a real site with its own feed (`https://medium.com/feed/...`): the
/// bare name is a valid feed host, only its subdomains are other people's.
const SUFFIX_SITES: &[&str] = &["wordpress.com", "substack.com", "medium.com", "tumblr.com", "squarespace.com", "dev.to"];

/// Whether `host` IS a shared or public suffix (`github.io`, `blogspot.com`, `co.uk`): every customer of it would share
/// the "same site" scope, so it is never accepted as a feed host.
pub(crate) fn is_public_suffix(host: &str) -> bool {
    THREE_LABEL_SUFFIXES.contains(&host) && !SUFFIX_SITES.contains(&host)
}

/// The hosts a custom outlet may link to: the feed host exactly, plus (unless the feed host is itself a shared-hosting
/// site such as `medium.com`, whose subdomains belong to other people) the registrable domain and every subdomain of it.
pub(crate) fn scope_hosts(host: &str) -> Vec<String> {
    if SUFFIX_SITES.contains(&host) {
        vec![host.to_owned()]
    } else {
        vec![host.to_owned(), format!("*.{}", registrable_domain(host))]
    }
}

// ---- addresses ----------------------------------------------------------------------------------

fn blocked_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    ip.is_unspecified()
        || ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_multicast()
        || a == 0
        // Carrier-grade NAT 100.64.0.0/10.
        || (a == 100 && (64..=127).contains(&b))
        // IETF protocol assignments 192.0.0.0/24, documentation ranges, benchmarking 198.18.0.0/15.
        || (a == 192 && b == 0 && c == 0)
        || (a == 192 && b == 0 && c == 2)
        || (a == 198 && b == 51 && c == 100)
        || (a == 203 && b == 0 && c == 113)
        || (a == 198 && (b == 18 || b == 19))
        // Reserved 240.0.0.0/4.
        || a >= 240
}

fn blocked_v6(ip: Ipv6Addr) -> bool {
    if let Some(mapped) = ip.to_ipv4_mapped() {
        return blocked_v4(mapped);
    }
    let segments = ip.segments();
    if ip.is_unspecified() || ip.is_loopback() || ip.is_multicast() {
        return true;
    }
    // Unique local fc00::/7, link-local fe80::/10, site-local fec0::/10.
    if (segments[0] & 0xfe00) == 0xfc00 || (segments[0] & 0xffc0) == 0xfe80 || (segments[0] & 0xffc0) == 0xfec0 {
        return true;
    }
    // Documentation 2001:db8::/32.
    if segments[0] == 0x2001 && segments[1] == 0x0db8 {
        return true;
    }
    // Teredo 2001::/32, local-use NAT64 64:ff9b:1::/48 and the discard prefix 100::/64 are never a public news host.
    if (segments[0] == 0x2001 && segments[1] == 0)
        || (segments[0] == 0x0064 && segments[1] == 0xff9b && segments[2] == 1)
        || (segments[0] == 0x0100 && segments[1..4].iter().all(|segment| *segment == 0))
    {
        return true;
    }
    // IPv4-compatible (::a.b.c.d), NAT64 (64:ff9b::/96) and 6to4 (2002::/16) carry an IPv4 address: check it too.
    let embedded = |high: u16, low: u16| {
        Ipv4Addr::new((high >> 8) as u8, high as u8, (low >> 8) as u8, low as u8)
    };
    if segments[..6].iter().all(|segment| *segment == 0) {
        return blocked_v4(embedded(segments[6], segments[7]));
    }
    if segments[0] == 0x0064 && segments[1] == 0xff9b && segments[2..6].iter().all(|segment| *segment == 0) {
        return blocked_v4(embedded(segments[6], segments[7]));
    }
    if segments[0] == 0x2002 {
        return blocked_v4(embedded(segments[1], segments[2]));
    }
    false
}

/// Loopback, private, link-local, carrier-grade NAT, unspecified, multicast, unique-local and other non-public addresses.
pub(crate) fn is_blocked_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => blocked_v4(ip),
        IpAddr::V6(ip) => blocked_v6(ip),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ResolveFailure {
    /// At least one resolved address is not public.
    Blocked,
    /// The name did not resolve.
    Failed,
}

/// Resolves `host` and returns its addresses only when every one of them is public.
pub(crate) async fn resolve_public(host: &str) -> Result<Vec<SocketAddr>, ResolveFailure> {
    let name = host.to_owned();
    let lookup = tauri::async_runtime::spawn_blocking(move || {
        (name.as_str(), 443_u16)
            .to_socket_addrs()
            .map(|addresses| addresses.collect::<Vec<_>>())
    });
    let addresses = lookup
        .await
        .map_err(|_| ResolveFailure::Failed)?
        .map_err(|_| ResolveFailure::Failed)?;
    if addresses.is_empty() {
        return Err(ResolveFailure::Failed);
    }
    if addresses.iter().any(|address| is_blocked_ip(address.ip())) {
        return Err(ResolveFailure::Blocked);
    }
    Ok(addresses)
}

#[derive(Debug)]
struct Refused;

impl std::fmt::Display for Refused {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("the address is not public")
    }
}

impl std::error::Error for Refused {}

/// The News client's DNS resolver: a name that resolves to any non-public address is refused, so the connection never
/// opens. It applies to every request of the client (fixed outlets, custom outlets, article pages, images, redirects).
pub(crate) struct PublicResolver;

impl reqwest::dns::Resolve for PublicResolver {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let host = name.as_str().to_owned();
        Box::pin(async move {
            match tokio::time::timeout(RESOLVE_TIMEOUT, resolve_public(&host)).await {
                Ok(Ok(addresses)) => Ok(Box::new(addresses.into_iter()) as reqwest::dns::Addrs),
                _ => Err(Box::new(Refused) as Box<dyn std::error::Error + Send + Sync>),
            }
        })
    }
}

pub(crate) fn resolver() -> Arc<PublicResolver> {
    Arc::new(PublicResolver)
}

// ---- the URL ------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ValidFeedUrl {
    /// Normalised: lowercase scheme and host, no fragment, no default port.
    pub url: String,
    pub host: String,
}

fn name_blocked(host: &str) -> bool {
    BLOCKED_SUFFIXES
        .iter()
        .any(|suffix| host == *suffix || host.ends_with(&format!(".{suffix}")))
}

/// The syntactic rules, with no network: https, port 443, no user info, no fragment kept, a real DNS name (no IP literal,
/// no single label, no `localhost` or private-network suffix), at most 512 characters. Idempotent: a stored URL equals
/// its own normalisation.
pub(crate) fn parse_feed_url(raw: &str) -> Result<ValidFeedUrl, NewsError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.chars().count() > MAX_FEED_URL_CHARS
        || trimmed
            .chars()
            .any(|ch| ch.is_control() || ch.is_whitespace() || ch == '\\')
        || !trimmed
            .get(..8)
            .is_some_and(|head| head.eq_ignore_ascii_case("https://"))
    {
        return Err(NewsError::InvalidInput);
    }
    let mut url = reqwest::Url::parse(trimmed).map_err(|_| NewsError::InvalidInput)?;
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
    {
        return Err(NewsError::InvalidInput);
    }
    // `domain()` is `None` for an IPv4 or IPv6 host (the parser also turns `0x7f.1` and `2130706433` into IPv4).
    let host = url
        .domain()
        .map(str::to_ascii_lowercase)
        .ok_or(NewsError::InvalidInput)?;
    let labels: Vec<&str> = host.split('.').collect();
    let label_ok = |label: &&str| {
        !label.is_empty()
            && label.len() <= 63
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    };
    if host.len() > 253
        || labels.len() < 2
        || !labels.iter().all(label_ok)
        || labels
            .last()
            .is_some_and(|tld| tld.bytes().all(|byte| byte.is_ascii_digit()))
        || name_blocked(&host)
        || is_public_suffix(&host)
    {
        return Err(NewsError::InvalidInput);
    }
    url.set_fragment(None);
    let normalised = url.to_string();
    if normalised.chars().count() > MAX_FEED_URL_CHARS {
        return Err(NewsError::InvalidInput);
    }
    Ok(ValidFeedUrl {
        url: normalised,
        host,
    })
}

/// `u` plus 8 hex characters of `sha256(feed_url)`.
pub(crate) fn feed_id(feed_url: &str) -> String {
    use std::fmt::Write as _;
    let digest = Sha256::digest(feed_url.as_bytes());
    digest
        .iter()
        .take(4)
        .fold(String::from("u"), |mut out, byte| {
            let _ = write!(out, "{byte:02x}");
            out
        })
}

/// Whether `id` has the shape of a custom outlet id.
pub(crate) fn is_custom_id_shape(id: &str) -> bool {
    id.len() == 9
        && id.starts_with('u')
        && id[1..]
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

/// The registrable domain of `host` by the small suffix heuristic above (the host itself when it has two labels).
pub(crate) fn registrable_domain(host: &str) -> &str {
    let labels: Vec<&str> = host.split('.').collect();
    let count = labels.len();
    if count <= 2 {
        return host;
    }
    let last_two_len = labels[count - 2].len() + 1 + labels[count - 1].len();
    let last_two = &host[host.len() - last_two_len..];
    let keep = if THREE_LABEL_SUFFIXES.contains(&last_two) {
        3
    } else {
        2
    };
    let skipped: usize = labels[..count - keep]
        .iter()
        .map(|label| label.len() + 1)
        .sum();
    &host[skipped..]
}

/// A name from the feed title: sanitised text of at most 40 characters, else the host without a leading `www.`.
pub(crate) fn display_name(title: Option<&str>, host: &str) -> String {
    let from_title = title
        .map(|title| feed::clean_text(title, MAX_NAME_CHARS))
        .map(|name| name.trim().to_owned())
        .filter(|name| !name.is_empty());
    from_title.unwrap_or_else(|| {
        let bare = host.strip_prefix("www.").unwrap_or(host);
        bare.chars().take(MAX_NAME_CHARS).collect()
    })
}

/// Whether a stored `{id, name, feedUrl}` is internally consistent (what `validate_news` and every fetch require).
pub(crate) fn entry_valid(entry: &NewsCustomOutlet) -> bool {
    parse_feed_url(&entry.feed_url).is_ok_and(|valid| valid.url == entry.feed_url)
        && entry.id == feed_id(&entry.feed_url)
        && !entry.name.is_empty()
        && entry.name.chars().count() <= MAX_NAME_CHARS
        && !entry.name.chars().any(char::is_control)
        && entry.name.trim() == entry.name
}

// ---- the outlet ---------------------------------------------------------------------------------

fn leak(text: String) -> &'static str {
    Box::leak(text.into_boxed_str())
}

static INTERNED: Mutex<Option<HashMap<String, &'static Outlet>>> = Mutex::new(None);

/// Why an entry has no outlet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InternError {
    /// The entry is not valid (`entry_valid`).
    Invalid,
    /// `MAX_INTERNED` distinct feeds were already accepted in this process.
    Full,
}

/// The `&'static Outlet` for a stored entry, or `None` when the entry is not valid or the table is full.
pub(crate) fn outlet_for(entry: &NewsCustomOutlet) -> Option<&'static Outlet> {
    intern(entry).ok()
}

/// The `&'static Outlet` for an entry. The outlet table is `'static` all the way down (feeds, hosts, parsers), so a custom
/// outlet is built once per distinct `(id, feedUrl)` and leaked: a few hundred bytes each, at most `MAX_INTERNED` (64)
/// for the life of the process. Only an entry that passed the probe (or was loaded from the saved list) is ever interned,
/// so failed probes cost nothing; a feed that was removed and added again reuses its slot. A changed name replaces the
/// slot's outlet (the previous one stays leaked, but the count does not grow).
pub(crate) fn intern(entry: &NewsCustomOutlet) -> Result<&'static Outlet, InternError> {
    let mut guard = crate::sync_ext::LockExt::lock_or_recover(&INTERNED);
    intern_into(guard.get_or_insert_with(HashMap::new), MAX_INTERNED, entry)
}

fn intern_key(entry: &NewsCustomOutlet) -> String {
    format!("{}\u{0}{}", entry.id, entry.feed_url)
}

/// Whether `entry` holds a slot in the process-wide table (tests).
#[cfg(test)]
pub(crate) fn is_interned(entry: &NewsCustomOutlet) -> bool {
    crate::sync_ext::LockExt::lock_or_recover(&INTERNED)
        .as_ref()
        .is_some_and(|table| table.contains_key(&intern_key(entry)))
}

fn intern_into(
    table: &mut HashMap<String, &'static Outlet>,
    capacity: usize,
    entry: &NewsCustomOutlet,
) -> Result<&'static Outlet, InternError> {
    if !entry_valid(entry) {
        return Err(InternError::Invalid);
    }
    let host = parse_feed_url(&entry.feed_url)
        .map_err(|_| InternError::Invalid)?
        .host;
    let key = intern_key(entry);
    let previous = match table.get(&key) {
        Some(known) if known.name == entry.name => return Ok(known),
        Some(known) => Some(*known),
        None if table.len() >= capacity => return Err(InternError::Full),
        None => None,
    };
    let outlet: &'static Outlet = if let Some(old) = previous {
        // A changed title for the same feed: only the name is new, everything else is shared with the old outlet, so a
        // rename leaks one short string instead of a whole outlet.
        Box::leak(Box::new(Outlet {
            name: leak(entry.name.clone()),
            ..*old
        }))
    } else {
        let scope: &'static [&'static str] = Box::leak(
            scope_hosts(&host)
                .into_iter()
                .map(leak)
                .collect::<Vec<_>>()
                .into_boxed_slice(),
        );
        let feeds: &'static [Feed] = Box::leak(
            vec![Feed {
                topic: None,
                url: leak(entry.feed_url.clone()),
            }]
            .into_boxed_slice(),
        );
        Box::leak(Box::new(Outlet {
            id: leak(entry.id.clone()),
            name: leak(entry.name.clone()),
            feeds,
            article_hosts: scope,
            image_hosts: scope,
            icon_url: leak(format!("https://{host}/favicon.ico")),
            extract: true,
            paywall_markers: &[],
            ignore_jsonld_paywall: false,
        }))
    };
    table.insert(key, outlet);
    Ok(outlet)
}

/// Frees every slot of the feed `id` (a removed outlet). The leaked outlet itself is never reclaimed (other threads may
/// still hold the `&'static`), but the slot count drops so add/remove cycles never exhaust `MAX_INTERNED`.
pub(crate) fn release(id: &str) {
    if let Some(table) = crate::sync_ext::LockExt::lock_or_recover(&INTERNED).as_mut() {
        release_from(table, id);
    }
}

fn release_from(table: &mut HashMap<String, &'static Outlet>, id: &str) {
    table.retain(|_, outlet| outlet.id != id);
}

/// `release` against a private table (tests).
#[cfg(test)]
pub(crate) fn release_with_table(table: &mut HashMap<String, &'static Outlet>, id: &str) {
    release_from(table, id);
}

/// `intern` against a private table with its own capacity (tests: the real table is shared by every test).
#[cfg(test)]
pub(crate) fn intern_with_capacity(
    table: &mut HashMap<String, &'static Outlet>,
    capacity: usize,
    entry: &NewsCustomOutlet,
) -> Result<&'static Outlet, InternError> {
    intern_into(table, capacity, entry)
}

// ---- add ----------------------------------------------------------------------------------------

/// Validates `valid`, resolves it (every address public), fetches it (512 KiB cap, same client and redirect rules) and
/// parses it. Returns the entry to store. A refused address is `InvalidInput`; a name that does not resolve, a failed
/// request or a non-success status is `Unreachable`; anything that is not an RSS or Atom document with at least one story
/// from the last 48 hours on its own domain (including an oversized body, a DTD or a redirect to another host) is
/// `NotAFeed`.
pub(crate) async fn probe(valid: &ValidFeedUrl, now_ms: i64) -> Result<NewsCustomOutlet, NewsError> {
    match tokio::time::timeout(RESOLVE_TIMEOUT, resolve_public(&valid.host)).await {
        Ok(Ok(_)) => {}
        Ok(Err(ResolveFailure::Blocked)) => return Err(NewsError::InvalidInput),
        Ok(Err(ResolveFailure::Failed)) | Err(_) => return Err(NewsError::Unreachable),
    }
    let id = feed_id(&valid.url);
    // A borrowed scope: nothing is interned (and no slot is spent) until the caller stores the accepted entry.
    let reach = scope_hosts(&valid.host);
    let hosts: Vec<&str> = reach.iter().map(String::as_str).collect();
    let scope = feed::FeedScope {
        id: &id,
        article_hosts: &hosts,
        image_hosts: &hosts,
    };
    let fetched = super::fetch_bytes(&valid.url, MAX_FEED_BYTES)
        .await
        .map_err(|error| match error {
            NewsError::Offline | NewsError::Timeout => NewsError::Unreachable,
            _ => NewsError::NotAFeed,
        })?;
    if !fetched.is_success() {
        return Err(NewsError::Unreachable);
    }
    let stories = feed::parse_feed_scoped(&fetched.body, &scope, now_ms).map_err(|_| NewsError::NotAFeed)?;
    if stories.is_empty() {
        return Err(NewsError::NotAFeed);
    }
    let title = feed::feed_title(&fetched.body, MAX_NAME_CHARS);
    Ok(NewsCustomOutlet {
        id,
        name: display_name(title.as_deref(), &valid.host),
        feed_url: valid.url.clone(),
    })
}
