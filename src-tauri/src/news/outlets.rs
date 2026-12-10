//! The fixed News allowlist: outlets, their feed URLs, the hosts their links and images may use, and the regional
//! feed table behind the Local section. Every URL is a constant here; the renderer can only ever name an outlet id.
//!
//! LICENSING (plan decision 13.1, overridden by the user's P3 decision, plan section 15): `extract` is `true` for every
//! outlet, so articles open in the in-panel reader (page extraction, then the feed item's own article text, then the
//! feed summary). The flag stays as the policy switch: for an outlet with `extract: false` the reader never fetches the
//! page or shows feed full text, it offers the feed summary and the original in the browser. Paywalls are never worked
//! around: a paywalled page keeps the paywall card whatever this flag says. The one exception is the per-outlet
//! `ignore_jsonld_paywall` flag (The Verge only, the user's decision): that outlet's JSON-LD not-free marker is not
//! decisive, nothing else is relaxed.
//! The feed URLs were chosen from each outlet's published RSS directory; they were fetched live when P3 landed (see
//! docs/architecture/island-news.md) but no test touches the network.

use crate::sync_ext::LockExt;
use serde::{Deserialize, Serialize};
use std::sync::Mutex;

/// The fixed topics, in pill order. The wire form is the lowercase id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "lowercase")]
pub enum NewsTopic {
    Tech,
    Science,
    Space,
    World,
    Business,
    Climate,
    Health,
    Sports,
}

impl NewsTopic {
    pub const ALL: [NewsTopic; 8] = [
        NewsTopic::Tech,
        NewsTopic::Science,
        NewsTopic::Space,
        NewsTopic::World,
        NewsTopic::Business,
        NewsTopic::Climate,
        NewsTopic::Health,
        NewsTopic::Sports,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Tech => "tech",
            Self::Science => "science",
            Self::Space => "space",
            Self::World => "world",
            Self::Business => "business",
            Self::Climate => "climate",
            Self::Health => "health",
            Self::Sports => "sports",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|topic| topic.id() == id)
    }
}

/// One feed of an outlet. `topic: None` is a general feed: each story is tagged from a keyword table.
#[derive(Debug, Clone, Copy)]
pub struct Feed {
    pub topic: Option<NewsTopic>,
    pub url: &'static str,
}

#[derive(Debug)]
pub struct Outlet {
    pub id: &'static str,
    pub name: &'static str,
    pub feeds: &'static [Feed],
    /// Hosts a story link may use. A link anywhere else is dropped at parse time (SSRF guard).
    pub article_hosts: &'static [&'static str],
    /// Hosts this outlet's thumbnails, article images and favicon may be fetched from.
    pub image_hosts: &'static [&'static str],
    pub icon_url: &'static str,
    /// Whether the in-app reader may extract this outlet's articles (licensing, see the module note).
    pub extract: bool,
    /// CSS selectors that mark a paywalled page for this outlet.
    pub paywall_markers: &'static [&'static str],
    /// When true, a JSON-LD `isAccessibleForFree: false` marker is not treated as a paywall for this outlet (its pages
    /// declare it even when the full text is served). Set only for The Verge, by the user's decision. HTTP 401-403 and
    /// `paywall_markers` still give the paywall card, and a page whose body is under the minimum text falls down the
    /// reader ladder to the feed text or summary.
    pub ignore_jsonld_paywall: bool,
}

const fn feed(topic: Option<NewsTopic>, url: &'static str) -> Feed {
    Feed { topic, url }
}

pub static OUTLETS: &[Outlet] = &[
    Outlet {
        id: "bbc",
        ignore_jsonld_paywall: false,
        name: "BBC News",
        feeds: &[
            feed(None, "https://feeds.bbci.co.uk/news/rss.xml"),
            feed(
                Some(NewsTopic::Tech),
                "https://feeds.bbci.co.uk/news/technology/rss.xml",
            ),
            feed(
                Some(NewsTopic::Science),
                "https://feeds.bbci.co.uk/news/science_and_environment/rss.xml",
            ),
            feed(
                Some(NewsTopic::Business),
                "https://feeds.bbci.co.uk/news/business/rss.xml",
            ),
            feed(
                Some(NewsTopic::Health),
                "https://feeds.bbci.co.uk/news/health/rss.xml",
            ),
            feed(
                Some(NewsTopic::Sports),
                "https://feeds.bbci.co.uk/sport/rss.xml",
            ),
        ],
        article_hosts: &["www.bbc.com", "www.bbc.co.uk", "bbc.com", "bbc.co.uk"],
        image_hosts: &["ichef.bbci.co.uk", "news.bbcimg.co.uk"],
        icon_url: "https://www.bbc.co.uk/favicon.ico",
        extract: true,
        paywall_markers: &[],
    },
    Outlet {
        id: "npr",
        ignore_jsonld_paywall: false,
        name: "NPR",
        feeds: &[
            feed(None, "https://feeds.npr.org/1001/rss.xml"),
            feed(Some(NewsTopic::Tech), "https://feeds.npr.org/1019/rss.xml"),
            feed(
                Some(NewsTopic::Science),
                "https://feeds.npr.org/1007/rss.xml",
            ),
            feed(
                Some(NewsTopic::Business),
                "https://feeds.npr.org/1006/rss.xml",
            ),
            feed(
                Some(NewsTopic::Health),
                "https://feeds.npr.org/1128/rss.xml",
            ),
        ],
        article_hosts: &["www.npr.org", "npr.org"],
        image_hosts: &["npr.brightspotcdn.com", "media.npr.org"],
        icon_url: "https://www.npr.org/favicon.ico",
        extract: true,
        paywall_markers: &[],
    },
    Outlet {
        id: "guardian",
        ignore_jsonld_paywall: false,
        name: "The Guardian",
        feeds: &[
            feed(
                Some(NewsTopic::World),
                "https://www.theguardian.com/world/rss",
            ),
            feed(
                Some(NewsTopic::Tech),
                "https://www.theguardian.com/technology/rss",
            ),
            feed(
                Some(NewsTopic::Science),
                "https://www.theguardian.com/science/rss",
            ),
            feed(
                Some(NewsTopic::Climate),
                "https://www.theguardian.com/environment/climate-crisis/rss",
            ),
            feed(
                Some(NewsTopic::Sports),
                "https://www.theguardian.com/sport/rss",
            ),
        ],
        article_hosts: &["www.theguardian.com", "theguardian.com"],
        image_hosts: &["i.guim.co.uk", "media.guim.co.uk"],
        icon_url: "https://www.theguardian.com/favicon.ico",
        extract: true,
        paywall_markers: &[],
    },
    Outlet {
        id: "ars",
        ignore_jsonld_paywall: false,
        name: "Ars Technica",
        feeds: &[
            feed(
                Some(NewsTopic::Tech),
                "https://feeds.arstechnica.com/arstechnica/index",
            ),
            feed(
                Some(NewsTopic::Science),
                "https://feeds.arstechnica.com/arstechnica/science",
            ),
        ],
        article_hosts: &["arstechnica.com", "www.arstechnica.com"],
        image_hosts: &["cdn.arstechnica.net"],
        icon_url: "https://arstechnica.com/favicon.ico",
        extract: true,
        paywall_markers: &[],
    },
    Outlet {
        id: "verge",
        ignore_jsonld_paywall: true,
        name: "The Verge",
        feeds: &[feed(
            Some(NewsTopic::Tech),
            "https://www.theverge.com/rss/index.xml",
        )],
        article_hosts: &["www.theverge.com", "theverge.com"],
        image_hosts: &["platform.theverge.com", "duet-cdn.vox-cdn.com"],
        icon_url: "https://www.theverge.com/favicon.ico",
        extract: true,
        paywall_markers: &[],
    },
    Outlet {
        id: "nasa",
        ignore_jsonld_paywall: false,
        name: "NASA",
        feeds: &[feed(Some(NewsTopic::Space), "https://www.nasa.gov/feed/")],
        article_hosts: &["www.nasa.gov", "science.nasa.gov"],
        image_hosts: &[
            "www.nasa.gov",
            "science.nasa.gov",
            "assets.science.nasa.gov",
            "images-assets.nasa.gov",
        ],
        icon_url: "https://www.nasa.gov/favicon.ico",
        extract: true,
        paywall_markers: &[],
    },
    Outlet {
        id: "espn",
        ignore_jsonld_paywall: false,
        name: "ESPN",
        feeds: &[feed(
            Some(NewsTopic::Sports),
            "https://www.espn.com/espn/rss/news",
        )],
        article_hosts: &["www.espn.com", "espn.com"],
        image_hosts: &[
            "a.espncdn.com",
            "a1.espncdn.com",
            "a2.espncdn.com",
            "a3.espncdn.com",
            "a4.espncdn.com",
        ],
        icon_url: "https://www.espn.com/favicon.ico",
        extract: true,
        paywall_markers: &[".piano-paywall", "[data-paywall]"],
    },
];

/// The user-added outlets currently in the saved `news` section (P3-B). Set from the section on every feed request and by
/// the add and remove commands; `outlet` and the image proxy honour only these, so a removed outlet stops resolving.
static ACTIVE_CUSTOM: Mutex<Vec<&'static Outlet>> = Mutex::new(Vec::new());

/// Outlets that only serve a region's Local feed (P3-C). They are never fetched for the national sections: the region
/// table below is their only source, so they are fetched only while the Weather default city maps to their region. Their
/// `feeds` repeat that regional feed for the allowlist's own consistency checks; `sources()` ignores them.
pub static REGION_OUTLETS: &[Outlet] = &[
    Outlet {
        id: "cbc",
        ignore_jsonld_paywall: false,
        name: "CBC News",
        feeds: &[feed(None, "https://www.cbc.ca/webfeed/rss/rss-topstories")],
        article_hosts: &["www.cbc.ca", "cbc.ca"],
        image_hosts: &["i.cbc.ca"],
        icon_url: "https://www.cbc.ca/favicon.ico",
        extract: true,
        paywall_markers: &[],
    },
    Outlet {
        id: "abcau",
        ignore_jsonld_paywall: false,
        name: "ABC News (Australia)",
        feeds: &[feed(None, "https://www.abc.net.au/news/feed/51120/rss.xml")],
        article_hosts: &["www.abc.net.au", "abc.net.au"],
        image_hosts: &["live-production.wcms.abc-cdn.net.au"],
        icon_url: "https://www.abc.net.au/favicon.ico",
        extract: true,
        paywall_markers: &[],
    },
    Outlet {
        id: "rte",
        ignore_jsonld_paywall: false,
        name: "RTE News",
        feeds: &[feed(None, "https://www.rte.ie/feeds/rss/?index=/news/")],
        article_hosts: &["www.rte.ie", "rte.ie"],
        image_hosts: &["www.rte.ie", "img.rasset.ie"],
        icon_url: "https://www.rte.ie/favicon.ico",
        extract: true,
        paywall_markers: &[],
    },
    Outlet {
        id: "hindu",
        ignore_jsonld_paywall: false,
        name: "The Hindu",
        feeds: &[feed(
            None,
            "https://www.thehindu.com/news/national/feeder/default.rss",
        )],
        article_hosts: &["www.thehindu.com", "thehindu.com"],
        image_hosts: &["th-i.thgim.com"],
        icon_url: "https://www.thehindu.com/favicon.ico",
        extract: true,
        paywall_markers: &[],
    },
    Outlet {
        id: "dw",
        ignore_jsonld_paywall: false,
        name: "Deutsche Welle",
        feeds: &[feed(None, "https://rss.dw.com/xml/rss-en-ger")],
        article_hosts: &["www.dw.com", "dw.com"],
        image_hosts: &["static.dw.com"],
        icon_url: "https://www.dw.com/favicon.ico",
        extract: true,
        paywall_markers: &[],
    },
];

/// A built-in (listed or region-only) outlet or an active custom one.
pub fn outlet(id: &str) -> Option<&'static Outlet> {
    OUTLETS
        .iter()
        .chain(REGION_OUTLETS)
        .find(|outlet| outlet.id == id)
        .or_else(|| {
            ACTIVE_CUSTOM
                .lock_or_recover()
                .iter()
                .copied()
                .find(|outlet| outlet.id == id)
        })
}

/// An id from the fixed tables (custom ids are checked against the saved section by the validators).
pub fn is_builtin_outlet_id(id: &str) -> bool {
    OUTLETS
        .iter()
        .chain(REGION_OUTLETS)
        .any(|outlet| outlet.id == id)
}

/// Whether `outlet` is user-added (not in the fixed tables).
pub fn is_custom(outlet: &Outlet) -> bool {
    !is_builtin_outlet_id(outlet.id)
}

/// Whether `outlet` is always part of the Following list (the national allowlist).
#[cfg(test)]
pub fn is_national(outlet: &Outlet) -> bool {
    OUTLETS.iter().any(|known| known.id == outlet.id)
}

/// The name the UI shows. A user-added outlet always carries its feed host (`Name (host)`), so a feed that names itself
/// after a real outlet cannot pass for it; a fixed outlet shows its plain name.
pub(crate) fn shown_name(outlet: &Outlet) -> String {
    match outlet.article_hosts.first() {
        Some(host) if is_custom(outlet) => format!("{} ({host})", outlet.name),
        _ => outlet.name.to_owned(),
    }
}

/// Replaces the active custom outlets.
pub(crate) fn set_active_custom(outlets: Vec<&'static Outlet>) {
    *ACTIVE_CUSTOM.lock_or_recover() = outlets;
}

pub(crate) fn activate_custom(outlet: &'static Outlet) {
    let mut active = ACTIVE_CUSTOM.lock_or_recover();
    if active.iter().all(|known| known.id != outlet.id) {
        active.push(outlet);
    }
}

pub(crate) fn deactivate_custom(id: &str) {
    ACTIVE_CUSTOM
        .lock_or_recover()
        .retain(|outlet| outlet.id != id);
}

/// A regional feed behind the Local section. `url` must be a feed of `outlet` (the outlet's host rules apply).
#[derive(Debug)]
pub struct Region {
    pub id: &'static str,
    pub label: &'static str,
    pub country: &'static str,
    /// Matches the saved city's `admin1` (case-insensitive); `None` is the country-wide fallback.
    pub admin1: Option<&'static str>,
    pub outlet: &'static str,
    pub url: &'static str,
}

/// Specific regions first: the first match wins.
pub static REGIONS: &[Region] = &[
    Region {
        id: "gb-england",
        label: "England",
        country: "GB",
        admin1: Some("England"),
        outlet: "bbc",
        url: "https://feeds.bbci.co.uk/news/england/rss.xml",
    },
    Region {
        id: "gb-scotland",
        label: "Scotland",
        country: "GB",
        admin1: Some("Scotland"),
        outlet: "bbc",
        url: "https://feeds.bbci.co.uk/news/scotland/rss.xml",
    },
    Region {
        id: "gb-wales",
        label: "Wales",
        country: "GB",
        admin1: Some("Wales"),
        outlet: "bbc",
        url: "https://feeds.bbci.co.uk/news/wales/rss.xml",
    },
    Region {
        id: "gb-northern-ireland",
        label: "Northern Ireland",
        country: "GB",
        admin1: Some("Northern Ireland"),
        outlet: "bbc",
        url: "https://feeds.bbci.co.uk/news/northern_ireland/rss.xml",
    },
    Region {
        id: "gb",
        label: "United Kingdom",
        country: "GB",
        admin1: None,
        outlet: "guardian",
        url: "https://www.theguardian.com/uk-news/rss",
    },
    Region {
        id: "us",
        label: "United States",
        country: "US",
        admin1: None,
        outlet: "npr",
        url: "https://feeds.npr.org/1003/rss.xml",
    },
    Region {
        id: "ca",
        label: "Canada",
        country: "CA",
        admin1: None,
        outlet: "cbc",
        url: "https://www.cbc.ca/webfeed/rss/rss-topstories",
    },
    Region {
        id: "au",
        label: "Australia",
        country: "AU",
        admin1: None,
        outlet: "abcau",
        url: "https://www.abc.net.au/news/feed/51120/rss.xml",
    },
    Region {
        id: "ie",
        label: "Ireland",
        country: "IE",
        admin1: None,
        outlet: "rte",
        url: "https://www.rte.ie/feeds/rss/?index=/news/",
    },
    Region {
        id: "in",
        label: "India",
        country: "IN",
        admin1: None,
        outlet: "hindu",
        url: "https://www.thehindu.com/news/national/feeder/default.rss",
    },
    Region {
        id: "de",
        label: "Germany",
        country: "DE",
        admin1: None,
        outlet: "dw",
        url: "https://rss.dw.com/xml/rss-en-ger",
    },
];

/// The region for a saved city's country code and first-level admin area; `None` hides Local.
pub fn region_for(country_code: &str, admin1: Option<&str>) -> Option<&'static Region> {
    let country = country_code.trim();
    REGIONS.iter().find(|region| {
        region.country.eq_ignore_ascii_case(country)
            && match (region.admin1, admin1) {
                (None, _) => true,
                (Some(wanted), Some(actual)) => wanted.eq_ignore_ascii_case(actual.trim()),
                (Some(_), None) => false,
            }
    })
}

#[cfg(test)]
pub fn region(id: &str) -> Option<&'static Region> {
    REGIONS.iter().find(|region| region.id == id)
}

/// Whether `host` is one of `allowed` (exact, ASCII case-insensitive; a subdomain is not a match). An entry written
/// `*.example.com` (custom outlets only) matches `example.com` and any subdomain of it, on a label boundary.
pub fn host_allowed(allowed: &[&str], host: &str) -> bool {
    allowed.iter().any(|known| match known.strip_prefix("*.") {
        Some(base) => {
            let host = host.to_ascii_lowercase();
            let base = base.to_ascii_lowercase();
            host == base
                || host
                    .strip_suffix(base.as_str())
                    .is_some_and(|head| head.ends_with('.') && head.len() > 1)
        }
        None => known.eq_ignore_ascii_case(host),
    })
}
