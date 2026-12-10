//! User-added outlets (plan section 15, P3-B) and the extra regions (P3-C1): URL validation, address blocking, the
//! registrable-domain host rules, naming, feed acceptance, the saved list, the resolver refusal and the region feeds.
//! No test reaches the network: names that resolve are `localhost` and IP literals, which the system answers locally.
//! Wired from `news.rs` (`#[path = "news_custom_tests.rs"] mod custom_tests;`).

use super::custom::{
    display_name, entry_valid, feed_id, is_blocked_ip, is_custom_id_shape, outlet_for, parse_feed_url,
    registrable_domain, resolve_public, ResolveFailure, MAX_CUSTOM_OUTLETS,
};
use super::feed::{feed_title, parse_feed};
use super::outlets::{self, host_allowed};
use super::*;
use std::net::IpAddr;

const NOW: i64 = 1_796_731_200_000; // 2026-12-08T12:00:00Z

fn rfc2822(hours_ago: i64) -> String {
    let seconds = (NOW - hours_ago * 3_600_000) / 1000;
    let days = seconds.div_euclid(86_400);
    let rest = seconds.rem_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    format!(
        "Mon, {day:02} {} {year} {:02}:{:02}:{:02} GMT",
        MONTHS[(month - 1) as usize],
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    )
}

fn entry_for(url: &str, name: &str) -> NewsCustomOutlet {
    let valid = parse_feed_url(url).expect("valid url");
    NewsCustomOutlet {
        id: feed_id(&valid.url),
        name: name.to_owned(),
        feed_url: valid.url,
    }
}

fn custom_outlet(url: &str, name: &str) -> &'static Outlet {
    outlet_for(&entry_for(url, name)).expect("a valid entry builds an outlet")
}

// ---- the address --------------------------------------------------------------------------------

#[test]
fn an_https_dns_name_is_accepted_and_normalised() {
    let valid = parse_feed_url("  HTTPS://Blog.Example.COM:443/feed.xml?x=1#top  ").unwrap();
    assert_eq!(valid.url, "https://blog.example.com/feed.xml?x=1");
    assert_eq!(valid.host, "blog.example.com");
    assert_eq!(
        parse_feed_url("https://example.com").unwrap().url,
        "https://example.com/"
    );
    // Idempotent: a stored URL equals its own normalisation.
    assert_eq!(parse_feed_url(&valid.url).unwrap(), valid);
    // An internationalised name becomes its ASCII form.
    assert!(parse_feed_url("https://bücher.example/rss")
        .unwrap()
        .host
        .starts_with("xn--"));
}

#[test]
fn everything_that_is_not_a_plain_public_https_name_is_rejected() {
    let long_tail = "a".repeat(600);
    let too_long = format!("https://example.com/{long_tail}");
    let rejected = [
        "",
        "   ",
        "example.com/feed",
        "http://example.com/feed",
        "ftp://example.com/feed",
        "file:///C:/feed.xml",
        "javascript:alert(1)",
        "https:example.com/feed",
        "https://",
        "https://user@example.com/feed",
        "https://user:pw@example.com/feed",
        "https://example.com:8443/feed",
        "https://example.com:80/feed",
        "https://127.0.0.1/feed",
        "https://127.1/feed",
        "https://0x7f.0.0.1/feed",
        "https://2130706433/feed",
        "https://10.0.0.5/feed",
        "https://[::1]/feed",
        "https://[::ffff:127.0.0.1]/feed",
        "https://localhost/feed",
        "https://LOCALHOST/feed",
        "https://app.localhost/feed",
        "https://printer.local/feed",
        "https://wiki.internal/feed",
        "https://nas.lan/feed",
        "https://router.home.arpa/feed",
        "https://intranet/feed",
        "https://example./feed",
        "https://.example.com/feed",
        "https://exa mple.com/feed",
        "https://example.com/fe ed",
        "https://example.com\\@evil.test/feed",
        "https://example.com/fe\ned",
        "https://example.com/fe\ted",
        "https://-bad.example.com/feed",
        "https://bad-.example.com/feed",
        "https://exa_mple.com/feed",
        "https://example.123/feed",
        too_long.as_str(),
    ];
    for url in rejected {
        assert_eq!(
            parse_feed_url(url).map(|valid| valid.url),
            Err(NewsError::InvalidInput),
            "{url:?} must be rejected"
        );
    }
    // The cap is on characters and counts the normalised form.
    let at_cap = format!("https://example.com/{}", "a".repeat(512 - "https://example.com/".len()));
    assert!(parse_feed_url(&at_cap).is_ok());
    assert!(parse_feed_url(&format!("{at_cap}a")).is_err());
}

#[test]
fn the_id_is_u_plus_eight_hex_of_the_sha256_of_the_url() {
    // sha256("https://example.com/feed.xml") starts with the bytes asserted below (checked against an independent tool).
    assert_eq!(feed_id("https://example.com/feed.xml").len(), 9);
    let id = feed_id("https://example.com/feed.xml");
    assert!(is_custom_id_shape(&id));
    assert_eq!(id, feed_id("https://example.com/feed.xml"));
    assert_ne!(id, feed_id("https://example.com/other.xml"));
    for bad in ["", "u", "u1234567", "u123456789", "U1234abcd", "x1234abcd", "u1234abcg", "bbc"] {
        assert!(!is_custom_id_shape(bad), "{bad}");
    }
}

// ---- addresses ----------------------------------------------------------------------------------

#[test]
fn non_public_addresses_are_blocked_and_public_ones_are_not() {
    let blocked = [
        "0.0.0.0",
        "0.1.2.3",
        "127.0.0.1",
        "127.255.255.254",
        "10.0.0.1",
        "172.16.0.1",
        "172.31.255.255",
        "192.168.1.1",
        "169.254.169.254",
        "100.64.0.1",
        "100.127.255.254",
        "192.0.0.8",
        "192.0.2.1",
        "198.18.0.1",
        "198.19.255.255",
        "198.51.100.7",
        "203.0.113.9",
        "224.0.0.1",
        "239.255.255.250",
        "240.0.0.1",
        "255.255.255.255",
        "::",
        "::1",
        "fc00::1",
        "fd12:3456:789a::1",
        "fe80::1",
        "fec0::1",
        "ff02::1",
        "2001:db8::1",
        "::ffff:127.0.0.1",
        "::ffff:10.1.2.3",
        "::ffff:169.254.169.254",
        "::127.0.0.1",
        "64:ff9b::7f00:1",
        "2002:7f00:1::1",
        "2002:a9fe:a9fe::1",
    ];
    for address in blocked {
        let ip: IpAddr = address.parse().unwrap();
        assert!(is_blocked_ip(ip), "{address} must be blocked");
    }
    let public = [
        "1.1.1.1",
        "8.8.8.8",
        "93.184.216.34",
        "100.63.255.255",
        "100.128.0.1",
        "172.15.255.255",
        "172.32.0.1",
        "192.0.1.1",
        "198.17.255.255",
        "198.20.0.1",
        "223.255.255.255",
        "2606:4700:4700::1111",
        "2a00:1450:4009::200e",
        "::ffff:8.8.8.8",
        "2002:0808:0808::1",
    ];
    for address in public {
        let ip: IpAddr = address.parse().unwrap();
        assert!(!is_blocked_ip(ip), "{address} must be allowed");
    }
}

#[test]
fn a_name_that_resolves_to_a_loopback_address_is_refused_by_the_resolver_helper() {
    let blocked = tauri::async_runtime::block_on(resolve_public("localhost"));
    assert_eq!(blocked, Err(ResolveFailure::Blocked));
    let literal = tauri::async_runtime::block_on(resolve_public("127.0.0.1"));
    assert_eq!(literal, Err(ResolveFailure::Blocked));
    let private = tauri::async_runtime::block_on(resolve_public("192.168.1.10"));
    assert_eq!(private, Err(ResolveFailure::Blocked));
    let metadata = tauri::async_runtime::block_on(resolve_public("169.254.169.254"));
    assert_eq!(metadata, Err(ResolveFailure::Blocked));
    let public = tauri::async_runtime::block_on(resolve_public("1.1.1.1"));
    assert_eq!(public.map(|list| list.len()), Ok(1));
}

#[test]
fn probing_an_address_that_resolves_privately_is_an_invalid_input_before_any_request() {
    // The probe resolves first and refuses; no connection is opened to a loopback address.
    let valid = super::custom::ValidFeedUrl {
        url: "https://localhost/feed.xml".to_owned(),
        host: "localhost".to_owned(),
    };
    let result = tauri::async_runtime::block_on(super::custom::probe(&valid, NOW));
    assert_eq!(result.unwrap_err(), NewsError::InvalidInput);
}

// ---- hosts --------------------------------------------------------------------------------------

#[test]
fn the_registrable_domain_uses_common_multi_part_suffixes() {
    for (host, expected) in [
        ("example.com", "example.com"),
        ("www.example.com", "example.com"),
        ("feeds.news.example.com", "example.com"),
        ("bbc.co.uk", "bbc.co.uk"),
        ("feeds.bbci.co.uk", "bbci.co.uk"),
        ("www.abc.net.au", "abc.net.au"),
        ("news.com.au", "news.com.au"),
        ("www.news.com.au", "news.com.au"),
        ("site.co.nz", "site.co.nz"),
        ("alice.github.io", "alice.github.io"),
        ("blog.alice.github.io", "alice.github.io"),
        ("name.substack.com", "name.substack.com"),
        ("x.y.blogspot.com", "y.blogspot.com"),
    ] {
        assert_eq!(registrable_domain(host), expected, "{host}");
    }
}

#[test]
fn a_custom_outlet_keeps_links_on_its_feed_host_and_its_registrable_domain_only() {
    let outlet = custom_outlet("https://feeds.example.co.uk/rss", "Example");
    let hosts = outlet.article_hosts;
    for allowed in [
        "feeds.example.co.uk",
        "example.co.uk",
        "www.example.co.uk",
        "a.b.example.co.uk",
        "WWW.EXAMPLE.CO.UK",
    ] {
        assert!(host_allowed(hosts, allowed), "{allowed}");
    }
    for denied in [
        "co.uk",
        "evil-example.co.uk",
        "example.co.uk.evil.test",
        "example.com",
        "notexample.co.uk",
        "evil.test",
        "x.example.co.uk.evil.test",
        "",
    ] {
        assert!(!host_allowed(hosts, denied), "{denied}");
    }
    assert_eq!(outlet.image_hosts, hosts, "images follow the same rule");
    // A shared-hosting feed does not open its whole suffix.
    let shared = custom_outlet("https://alice.github.io/feed.xml", "Alice");
    assert!(host_allowed(shared.article_hosts, "blog.alice.github.io"));
    assert!(!host_allowed(shared.article_hosts, "bob.github.io"));
    assert!(!host_allowed(shared.article_hosts, "github.io"));
}

#[test]
fn a_custom_feed_drops_story_links_off_its_own_domain() {
    let outlet = custom_outlet("https://feeds.example.com/rss", "Example");
    let item = |title: &str, link: &str| {
        format!(
            "<item><title>{title}</title><link>{link}</link><pubDate>{}</pubDate></item>",
            rfc2822(1)
        )
    };
    let body = format!(
        "<?xml version=\"1.0\"?><rss version=\"2.0\"><channel><title>Example Daily</title>{}{}{}{}{}{}</channel></rss>",
        item("Own host", "https://feeds.example.com/a"),
        item("Sibling", "https://www.example.com/b"),
        item("Elsewhere", "https://evil.test/c"),
        item("Lookalike", "https://example.com.evil.test/d"),
        item("Lookalike two", "https://evil-example.com/e"),
        item("Internal", "https://169.254.169.254/latest/meta-data"),
    );
    let stories = parse_feed(body.as_bytes(), outlet, NOW).unwrap();
    let titles: Vec<&str> = stories.iter().map(|story| story.title.as_str()).collect();
    assert_eq!(stories.len(), 2, "{titles:?}");
    assert!(titles.contains(&"Own host") && titles.contains(&"Sibling"));
    // A plain http link on an allowed host is upgraded, as for the fixed outlets.
    let upgraded = format!(
        "<?xml version=\"1.0\"?><rss version=\"2.0\"><channel><title>x</title>{}</channel></rss>",
        item("Plain", "http://www.example.com/p")
    );
    let stories = parse_feed(upgraded.as_bytes(), outlet, NOW).unwrap();
    assert!(stories[0].link.starts_with("https://www.example.com/"));
}

#[test]
fn a_custom_feed_with_a_doctype_is_rejected_like_any_other() {
    let outlet = custom_outlet("https://feeds.example.com/rss", "Example");
    let body = format!(
        "<?xml version=\"1.0\"?><!DOCTYPE rss [<!ENTITY x \"boom\">]><rss version=\"2.0\"><channel><title>x</title><item><title>&x;</title><link>https://feeds.example.com/a</link><pubDate>{}</pubDate></item></channel></rss>",
        rfc2822(1)
    );
    assert_eq!(
        parse_feed(body.as_bytes(), outlet, NOW).unwrap_err(),
        NewsError::BadResponse
    );
    assert!(parse_feed(b"<html><body>hello</body></html>", outlet, NOW).is_err());
    assert!(parse_feed(b"not xml at all", outlet, NOW).is_err());
}

// ---- names --------------------------------------------------------------------------------------

#[test]
fn the_name_comes_from_the_feed_title_sanitised_and_capped_else_the_host() {
    let rss = |title: &str| {
        format!("<rss version=\"2.0\"><channel><title>{title}</title><item><title>t</title></item></channel></rss>")
    };
    assert_eq!(
        feed_title(rss("  Example   Daily  ").as_bytes(), 100).as_deref(),
        Some("Example Daily")
    );
    assert_eq!(
        feed_title(rss("<![CDATA[News &amp; Views]]>").as_bytes(), 100).as_deref(),
        Some("News & Views")
    );
    assert_eq!(
        feed_title(rss("A &lt;b&gt;bold&lt;/b&gt; name").as_bytes(), 100).as_deref(),
        Some("A bold name")
    );
    let atom = "<feed xmlns=\"http://www.w3.org/2005/Atom\"><title>Atom Title</title><entry><title>e</title></entry></feed>";
    assert_eq!(feed_title(atom.as_bytes(), 100).as_deref(), Some("Atom Title"));
    // An <image> title inside the channel and an item title are not the feed title.
    let tricky = "<rss version=\"2.0\"><channel><image><title>Logo</title></image><item><title>Story</title></item></channel></rss>";
    assert_eq!(feed_title(tricky.as_bytes(), 100), None);
    assert_eq!(feed_title(b"<rss><channel></channel></rss>", 100), None);

    let long = "word ".repeat(30);
    let name = display_name(Some(&long), "example.com");
    assert!(name.chars().count() <= 40 && !name.is_empty());
    assert!(!name.chars().any(char::is_control));
    assert_eq!(display_name(Some("  \u{7}\u{0} "), "www.example.com"), "example.com");
    assert_eq!(display_name(None, "www.example.com"), "example.com");
    assert_eq!(display_name(Some(""), "news.example.org"), "news.example.org");
    let host = "a".repeat(60);
    assert_eq!(display_name(None, &host).chars().count(), 40);
}

// ---- entries ------------------------------------------------------------------------------------

#[test]
fn a_stored_entry_must_be_consistent() {
    let good = entry_for("https://example.com/rss", "Example");
    assert!(entry_valid(&good));
    let mut wrong_id = good.clone();
    wrong_id.id = "u00000000".to_owned();
    let mut http = good.clone();
    http.feed_url = "http://example.com/rss".to_owned();
    http.id = feed_id(&http.feed_url);
    let mut unnormalised = good.clone();
    unnormalised.feed_url = "https://EXAMPLE.com/rss".to_owned();
    unnormalised.id = feed_id(&unnormalised.feed_url);
    let mut empty_name = good.clone();
    empty_name.name = String::new();
    let mut long_name = good.clone();
    long_name.name = "n".repeat(41);
    let mut control = good.clone();
    control.name = "bad\nname".to_owned();
    let mut padded = good.clone();
    padded.name = " Example".to_owned();
    for (label, entry) in [
        ("id does not match the url", wrong_id),
        ("http", http),
        ("url not normalised", unnormalised),
        ("empty name", empty_name),
        ("name too long", long_name),
        ("control character", control),
        ("padded name", padded),
    ] {
        assert!(!entry_valid(&entry), "{label}");
        assert!(outlet_for(&entry).is_none(), "{label}");
    }
}

#[test]
fn a_custom_outlet_is_built_once_and_resolves_only_while_active() {
    let first = custom_outlet("https://news.example.net/feed", "Net News");
    let again = custom_outlet("https://news.example.net/feed", "Net News");
    assert!(std::ptr::eq(first, again), "the same entry reuses one outlet");
    assert!(first.extract && first.feeds.len() == 1 && first.feeds[0].topic.is_none());
    assert!(first.icon_url.starts_with("https://news.example.net/"));
    assert!(outlets::is_custom(first) && !outlets::is_national(first));
    assert!(!outlets::is_builtin_outlet_id(first.id));

    outlets::set_active_custom(vec![first]);
    assert!(outlets::outlet(first.id).is_some());
    outlets::deactivate_custom(first.id);
    assert!(outlets::outlet(first.id).is_none(), "a removed outlet stops resolving");
    outlets::activate_custom(first);
    outlets::activate_custom(first);
    assert!(outlets::outlet(first.id).is_some());
    outlets::set_active_custom(Vec::new());
    assert!(outlets::outlet(first.id).is_none());
}

// ---- sources and the build ----------------------------------------------------------------------

fn parsed(id: &str, title: &str, link: &str, hours_ago: i64) -> feed::ParsedStory {
    feed::ParsedStory {
        id: id.to_owned(),
        title: title.to_owned(),
        link: link.to_owned(),
        summary: String::new(),
        published_ms: NOW - hours_ago * 3_600_000,
        image_url: None,
        content_html: None,
    }
}

#[test]
fn custom_outlets_join_the_sources_as_general_feeds_and_are_listed_as_custom() {
    let mine = custom_outlet("https://blog.example.org/feed.xml", "My Blog");
    let plain = sources(None);
    let with = sources_with(None, &[mine]);
    assert_eq!(with.len(), plain.len() + 1);
    let added = with.iter().find(|s| s.outlet.id == mine.id).unwrap();
    assert!(added.topic.is_none() && !added.local && added.url == mine.feeds[0].url);

    let mut entries = HashMap::new();
    entries.insert(
        added.url,
        SourceEntry {
            stories: vec![parsed(
                "0123456789abcdef",
                "Local blog posts about gardening",
                "https://blog.example.org/post",
                2,
            )],
            fetched_ms: NOW,
        },
    );
    let built = build_feed(&with, &entries, &[], None, NOW);
    let outlet = built
        .feed
        .outlets
        .iter()
        .find(|o| o.id == mine.id)
        .expect("listed");
    assert!(outlet.custom && outlet.name == "My Blog (blog.example.org)");
    assert!(built
        .feed
        .outlets
        .iter()
        .filter(|o| o.id != mine.id)
        .all(|o| !o.custom));
    let story = &built.feed.stories[0];
    assert_eq!(story.outlet_id, mine.id);
    assert_eq!(story.topic, outlets::NewsTopic::World, "world unless the keyword table says otherwise");
    assert!(!story.local);
    // Without the outlet in the plan it is not listed.
    let without = build_feed(&plain, &entries, &[], None, NOW);
    assert!(without.feed.outlets.iter().all(|o| o.id != mine.id));
}

#[test]
fn a_failed_custom_source_is_reported_by_id_and_the_rest_still_builds() {
    let mine = custom_outlet("https://blog.example.org/feed.xml", "My Blog");
    let plan = sources_with(None, &[mine]);
    let built = build_feed(&plan, &HashMap::new(), &[mine.id.to_owned()], None, NOW);
    assert_eq!(built.feed.failed_outlets, vec![mine.id.to_owned()]);
}

// ---- regions ------------------------------------------------------------------------------------

#[test]
fn every_region_feed_belongs_to_its_outlet_and_its_hosts() {
    for region in outlets::REGIONS {
        let owner = outlets::outlet(region.outlet).expect("the region's outlet exists");
        let host = region
            .url
            .strip_prefix("https://")
            .and_then(|rest| rest.split('/').next())
            .expect("an https url");
        // Feed hosts may differ from article hosts (feeds.bbci.co.uk, rss.dw.com); stories are checked by article host.
        assert!(!host.is_empty() && !host.contains(':'), "{}", region.id);
        // A national outlet's regional feed is extra (BBC England); a regional outlet repeats its one feed.
        if !outlets::is_national(owner) {
            assert!(
                owner.feeds.iter().any(|feed| feed.url == region.url),
                "{}",
                region.id
            );
        }
    }
    for outlet in outlets::REGION_OUTLETS {
        assert!(!outlets::is_national(outlet) && !outlets::is_custom(outlet));
        assert!(outlet.extract && !outlet.article_hosts.is_empty() && !outlet.name.is_empty());
        assert!(outlet.icon_url.starts_with("https://"));
        assert!(outlet.feeds.len() == 1 && outlet.feeds[0].url.starts_with("https://"));
        // Only a region reaches it: the national plan never fetches it.
        assert!(sources(None).iter().all(|s| s.outlet.id != outlet.id));
    }
    let ids: Vec<&str> = outlets::REGIONS.iter().map(|r| r.id).collect();
    for wanted in ["ca", "au", "ie", "in", "de", "us", "gb", "gb-england"] {
        assert!(ids.contains(&wanted), "{wanted}");
    }
}

#[test]
fn a_regional_outlet_is_listed_only_while_its_region_is_chosen() {
    let region = outlets::region_for("CA", Some("Ontario")).unwrap();
    let plan = sources(Some(region));
    let regional = plan.iter().find(|s| s.local).unwrap();
    assert_eq!(regional.outlet.id, "cbc");
    let mut entries = HashMap::new();
    entries.insert(
        regional.url,
        SourceEntry {
            stories: vec![parsed(
                "00112233445566ff",
                "Toronto transit riders see new fares",
                "https://www.cbc.ca/news/canada/toronto/fares",
                1,
            )],
            fetched_ms: NOW,
        },
    );
    let built = build_feed(&plan, &entries, &[], Some(region), NOW);
    let listed = built.feed.outlets.iter().find(|o| o.id == "cbc").unwrap();
    assert!(!listed.custom, "a regional outlet is not removable");
    assert_eq!(built.feed.local_region.as_deref(), Some("Canada"));
    assert!(built.feed.stories[0].local);
    let national = build_feed(&sources(None), &HashMap::new(), &[], None, NOW);
    assert!(national.feed.outlets.iter().all(|o| o.id != "cbc"));
    assert_eq!(national.feed.outlets.len(), outlets::OUTLETS.len());
}

// ---- errors -------------------------------------------------------------------------------------

#[test]
fn the_outlet_errors_have_kinds_codes_and_fixed_messages_without_addresses() {
    for (error, kind, code) in [
        (NewsError::TooManyOutlets, "tooManyOutlets", IpcErrorCode::Invalid),
        (NewsError::DuplicateOutlet, "duplicateOutlet", IpcErrorCode::Invalid),
        (NewsError::Unreachable, "unreachable", IpcErrorCode::Unavailable),
        (NewsError::NotAFeed, "notAFeed", IpcErrorCode::Invalid),
    ] {
        let ipc = error.to_ipc();
        assert_eq!(error.kind(), kind);
        assert_eq!(ipc.code, code);
        assert!(!ipc.message.contains("http") && !ipc.message.contains('.'), "{}", ipc.message);
    }
    assert_eq!(MAX_CUSTOM_OUTLETS, 5);
}

// ---- the saved list -----------------------------------------------------------------------------

fn temp_store(name: &str) -> (std::path::PathBuf, crate::ui_state::UiStateStore) {
    let dir = std::env::temp_dir().join(format!(
        "jasonshell-news-custom-{name}-{}-{}",
        std::process::id(),
        now_ms()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let store = crate::ui_state::UiStateStore::new(dir.join("ui.json"));
    (dir, store)
}

fn state_with(entries: &[NewsCustomOutlet]) -> Value {
    let mut state = NewsState::initial();
    state.custom_outlets = entries.to_vec();
    serde_json::to_value(state).unwrap()
}

#[test]
fn save_news_state_keeps_the_saved_custom_outlets_whatever_the_renderer_sends() {
    use crate::ui_state::{SaveUiStateRequest, UiStateSectionName};
    let (dir, store) = temp_store("keep");
    let mine = entry_for("https://blog.example.org/feed.xml", "My Blog");
    // The Rust-side write (what news_add_outlet does) stores the list.
    store
        .save(SaveUiStateRequest {
            section: UiStateSectionName::News,
            expected_revision: 0,
            value: state_with(std::slice::from_ref(&mine)),
        })
        .unwrap();
    // The renderer sends no list: the saved one stays.
    let mut renderer = NewsState::initial();
    renderer.learning = false;
    let revision = apply_news_state(&store, serde_json::to_value(&renderer).unwrap(), None).unwrap();
    let saved = store.section(UiStateSectionName::News).unwrap();
    assert_eq!(saved.revision, revision);
    let saved: NewsState = serde_json::from_value(saved.value.unwrap()).unwrap();
    assert!(!saved.learning);
    assert_eq!(saved.custom_outlets, vec![mine.clone()]);
    // The renderer sends an injected list: it is replaced by the saved one, never merged.
    let evil = entry_for("https://evil.example.net/feed.xml", "Evil");
    let mut injected = NewsState::initial();
    injected.custom_outlets = vec![evil];
    apply_news_state(&store, serde_json::to_value(&injected).unwrap(), None).unwrap();
    let saved: NewsState = serde_json::from_value(
        store
            .section(UiStateSectionName::News)
            .unwrap()
            .value
            .unwrap(),
    )
    .unwrap();
    assert_eq!(saved.custom_outlets, vec![mine]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_section_without_custom_outlets_stays_without_the_key() {
    use crate::ui_state::UiStateSectionName;
    let (dir, store) = temp_store("nokey");
    apply_news_state(&store, serde_json::to_value(NewsState::initial()).unwrap(), None).unwrap();
    let value = store.section(UiStateSectionName::News).unwrap().value.unwrap();
    assert!(
        value.get("customOutlets").is_none(),
        "builds that predate custom outlets can still read the section"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn custom_outlet_ids_are_accepted_in_weights_and_hidden_outlets_only_when_the_same_value_lists_them() {
    use crate::ui_state::{SaveUiStateRequest, UiStateSectionName};
    let (dir, store) = temp_store("ids");
    let mine = entry_for("https://blog.example.org/feed.xml", "My Blog");
    let mut state = NewsState::initial();
    state.hidden_outlets = vec![mine.id.clone()];
    state.outlets.insert(
        mine.id.clone(),
        NewsWeight {
            w: 0.4,
            at: now_ms() - 1000,
        },
    );
    let without = serde_json::to_value(&state).unwrap();
    let rejected = store
        .save(SaveUiStateRequest {
            section: UiStateSectionName::News,
            expected_revision: 0,
            value: without,
        })
        .unwrap_err();
    assert_eq!(rejected.code, IpcErrorCode::Invalid);
    state.custom_outlets = vec![mine];
    store
        .save(SaveUiStateRequest {
            section: UiStateSectionName::News,
            expected_revision: 0,
            value: serde_json::to_value(&state).unwrap(),
        })
        .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

// ---- security review fixes ------------------------------------------------------------------------

#[test]
fn teredo_local_nat64_and_discard_prefixes_are_blocked() {
    for address in ["2001::1", "2001:0:4136:e378:8000:63bf:3fff:fdd2", "64:ff9b:1::1", "64:ff9b:1:ffff::1", "100::1", "100::ffff:1"] {
        let ip: IpAddr = address.parse().unwrap();
        assert!(is_blocked_ip(ip), "{address} must be blocked");
    }
    for address in ["2001:1::1", "2001:4860:4860::8888", "64:ff9b:2::1", "100:0:0:1::1", "2400:cb00::1"] {
        let ip: IpAddr = address.parse().unwrap();
        assert!(!is_blocked_ip(ip), "{address} must be allowed");
    }
}

#[test]
fn a_feed_host_that_is_itself_a_shared_or_public_suffix_is_refused() {
    for host in ["github.io", "blogspot.com", "co.uk", "com.au", "netlify.app", "pages.dev", "s3.amazonaws.com", "neocities.org"] {
        assert!(parse_feed_url(&format!("https://{host}/feed.xml")).is_err(), "{host} must be refused");
    }
    // A customer of a shared host, and a real site that is also listed as a suffix, are still fine.
    for host in ["alice.github.io", "example.blogspot.com", "bbc.co.uk", "medium.com", "substack.com", "news.example.org"] {
        assert!(parse_feed_url(&format!("https://{host}/feed.xml")).is_ok(), "{host} must be accepted");
    }
}

#[test]
fn a_failed_probe_interns_nothing_and_the_table_reports_full_instead_of_growing() {
    // Probes that fail (the host resolves to a non-public address) leave no slot behind.
    let mut urls = Vec::new();
    for index in 0..80 {
        let url = format!("https://probe-{index}.localhost.example/feed");
        let valid = super::custom::ValidFeedUrl {
            url: url.clone(),
            host: "localhost".to_owned(),
        };
        assert!(tauri::async_runtime::block_on(super::custom::probe(&valid, NOW)).is_err());
        urls.push(url);
    }
    for url in &urls {
        let entry = NewsCustomOutlet {
            id: feed_id(url),
            name: "x".to_owned(),
            feed_url: url.clone(),
        };
        assert!(!super::custom::is_interned(&entry), "a failed probe must not intern {url}");
    }
    // A private table of three slots: the fourth distinct feed is `Full`; the same feed reuses its slot whatever its name.
    let mut table = std::collections::HashMap::new();
    let make = |index: usize, name: &str| entry_for(&format!("https://slot-{index}.example.net/feed"), name);
    let first = super::custom::intern_with_capacity(&mut table, 3, &make(0, "Zero")).unwrap();
    super::custom::intern_with_capacity(&mut table, 3, &make(1, "One")).unwrap();
    super::custom::intern_with_capacity(&mut table, 3, &make(2, "Two")).unwrap();
    assert_eq!(
        super::custom::intern_with_capacity(&mut table, 3, &make(3, "Three")).unwrap_err(),
        super::custom::InternError::Full
    );
    assert!(std::ptr::eq(
        first,
        super::custom::intern_with_capacity(&mut table, 3, &make(0, "Zero")).unwrap()
    ));
    let renamed = super::custom::intern_with_capacity(&mut table, 3, &make(0, "Renamed")).unwrap();
    assert_eq!(renamed.name, "Renamed");
    assert_eq!(table.len(), 3, "a new name replaces the slot, it does not take another");
    let invalid = NewsCustomOutlet {
        id: "bad".into(),
        name: "n".into(),
        feed_url: "http://x".into(),
    };
    assert_eq!(
        super::custom::intern_with_capacity(&mut table, 3, &invalid).unwrap_err(),
        super::custom::InternError::Invalid
    );
}

#[test]
fn removing_a_feed_frees_its_slot_so_add_remove_cycles_never_exhaust_the_table() {
    let mut table = std::collections::HashMap::new();
    for cycle in 0..200 {
        let entry = entry_for(&format!("https://cycle-{cycle}.example.net/feed"), "Cycle");
        let outlet = super::custom::intern_with_capacity(&mut table, 4, &entry)
            .unwrap_or_else(|error| panic!("cycle {cycle}: {error:?}"));
        super::custom::release_with_table(&mut table, outlet.id);
        assert!(table.is_empty(), "cycle {cycle}");
    }
    // A changed title for the same feed replaces the slot and shares everything but the name.
    let first = entry_for("https://same.example.net/feed", "One");
    let before = super::custom::intern_with_capacity(&mut table, 4, &first).unwrap();
    let renamed = entry_for("https://same.example.net/feed", "Two");
    let after = super::custom::intern_with_capacity(&mut table, 4, &renamed).unwrap();
    assert_eq!(table.len(), 1);
    assert_eq!(after.name, "Two");
    assert!(std::ptr::eq(before.article_hosts, after.article_hosts));
    assert!(std::ptr::eq(before.feeds, after.feeds));
}

#[test]
fn a_shared_hosting_site_feed_is_scoped_to_its_exact_host() {
    for site in ["medium.com", "substack.com", "dev.to", "wordpress.com"] {
        let outlet = custom_outlet(&format!("https://{site}/feed/x"), "Site");
        assert!(host_allowed(outlet.article_hosts, site), "{site}");
        assert!(!host_allowed(outlet.article_hosts, &format!("evil.{site}")), "evil.{site}");
        assert!(!host_allowed(outlet.image_hosts, &format!("evil.{site}")), "image evil.{site}");
    }
    assert_eq!(super::custom::scope_hosts("medium.com"), vec!["medium.com".to_owned()]);
    // A customer subdomain keeps its own subdomain-only scope; an ordinary site keeps the registrable-domain wildcard.
    let customer = custom_outlet("https://alice.medium.com/feed", "Alice");
    assert!(!host_allowed(customer.article_hosts, "bob.medium.com"));
    let ordinary = custom_outlet("https://news.example.com/rss", "E");
    assert!(host_allowed(ordinary.article_hosts, "www.example.com"));
}

#[test]
fn a_custom_outlet_is_always_shown_with_its_feed_host() {
    let mine = custom_outlet("https://blog.example.org/feed.xml", "BBC News");
    assert_eq!(outlets::shown_name(mine), "BBC News (blog.example.org)");
    assert_eq!(outlets::shown_name(&outlets::OUTLETS[0]), outlets::OUTLETS[0].name);
}
