//! Island News backend: feed parsing and sanitising, link and redirect rules, clustering, topic tagging, the feed build,
//! cache decisions, region mapping, the image checks, article extraction, error messages and the glance payload size.
//! No test touches the network; the live fetch paths are covered by the wiring contracts and manual smoke.

use super::cluster::{self, Item};
use super::feed::{self, parse_feed, parse_time, validate_url};
use super::outlets::{self, NewsTopic};
use super::*;
use std::collections::HashMap;

const NOW: i64 = 1_796_731_200_000; // 2026-12-08T12:00:00Z
const HOUR: i64 = 3_600_000;

fn outlet(id: &str) -> &'static Outlet {
    outlets::outlet(id).expect("known outlet")
}

fn rfc2822_hours_ago(hours: i64) -> String {
    // Built from epoch math, so the fixtures never depend on a calendar library.
    let seconds = (NOW - hours * HOUR) / 1000;
    let days = seconds.div_euclid(86_400);
    let rest = seconds.rem_euclid(86_400);
    // civil_from_days (Hinnant)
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

fn rss(items: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><rss version=\"2.0\" xmlns:media=\"http://search.yahoo.com/mrss/\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\"><channel><title>Feed</title><link>https://www.bbc.com/</link>{items}</channel></rss>"
    )
}

fn rss_item(title: &str, link: &str, hours_ago: i64, extra: &str) -> String {
    format!(
        "<item><title>{title}</title><link>{link}</link><pubDate>{}</pubDate>{extra}</item>",
        rfc2822_hours_ago(hours_ago)
    )
}

// ---- time ---------------------------------------------------------------------------------------

#[test]
fn times_parse_from_rfc_2822_and_iso_8601() {
    assert_eq!(parse_time("2026-12-08T12:00:00Z"), Some(NOW));
    assert_eq!(parse_time("Tue, 08 Dec 2026 12:00:00 GMT"), Some(NOW));
    assert_eq!(parse_time("08 Dec 2026 12:00 +0000"), Some(NOW));
    assert_eq!(parse_time("Tue, 08 Dec 2026 07:00:00 EST"), Some(NOW));
    assert_eq!(parse_time("2026-12-08T13:00:00+01:00"), Some(NOW));
    assert_eq!(parse_time("2026-12-08T12:00:00.250Z"), Some(NOW));
    assert_eq!(parse_time("2026-12-08T12:00:00"), Some(NOW));
    assert_eq!(parse_time("2026-12-08"), Some(NOW - 12 * HOUR));
}

#[test]
fn unreadable_times_are_none() {
    for bad in [
        "",
        "yesterday",
        "2026-13-01T00:00:00Z",
        "2026-12-08T25:00:00Z",
        "Tue, 08 Foo 2026 12:00:00 GMT",
        "1960-01-01T00:00:00Z",
        &"9".repeat(80),
    ] {
        assert_eq!(parse_time(bad), None, "{bad:?}");
    }
}

// ---- text ---------------------------------------------------------------------------------------

#[test]
fn text_is_stripped_decoded_and_capped() {
    assert_eq!(
        feed::clean_text("<p>Fish &amp; <b>chips</b></p><script>alert(1)</script><p>&#8217;tis&nbsp;fine &#x41;</p>", 100),
        "Fish & chips \u{2019}tis fine A"
    );
    assert_eq!(feed::clean_text("  a \n\t b\u{0}c\u{7} ", 100), "a bc");
    assert_eq!(feed::clean_text("a < b and c > d", 100), "a < b and c > d");
    assert_eq!(feed::clean_text("<p>unterminated <b", 100), "unterminated");
    assert_eq!(
        feed::clean_text("x &bogus; y &#xFFFFFFFF; z", 100),
        "x &bogus; y &#xFFFFFFFF; z"
    );
    assert_eq!(feed::clean_text(&"w".repeat(500), 200).chars().count(), 200);
    let long = format!("{} tail", "ab ".repeat(300));
    assert!(feed::clean_text(&long, 600).chars().count() <= 600);
    // A cut never lands inside a multi-byte character.
    assert_eq!(
        feed::clean_text(&"\u{e9}".repeat(300), 200).chars().count(),
        200
    );
    assert_eq!(feed::clean_text("<<>><b", 10), "<<>>");
}

// ---- links --------------------------------------------------------------------------------------

#[test]
fn links_must_be_https_on_an_allowed_host_without_credentials() {
    let hosts = outlet("bbc").article_hosts;
    let ok = validate_url("https://www.bbc.com/news/a-1?at_medium=RSS#top", hosts).unwrap();
    assert_eq!(ok.link, "https://www.bbc.com/news/a-1?at_medium=RSS");
    assert_eq!(ok.canonical, "https://www.bbc.com/news/a-1");
    assert_eq!(ok.host, "www.bbc.com");
    // http is upgraded; the port 443 is dropped; host case is folded.
    assert_eq!(
        validate_url("HTTP://WWW.BBC.COM:443/news/a-1/", hosts)
            .unwrap()
            .canonical,
        "https://www.bbc.com/news/a-1"
    );
    for bad in [
        "https://evil.example.com/news/a-1",
        "https://www.bbc.com.evil.example.com/a",
        "https://evil.example.com/@www.bbc.com/",
        "https://user:pw@www.bbc.com/a",
        "https://www.bbc.com@evil.example.com/a",
        "https://www.bbc.com:8443/a",
        "ftp://www.bbc.com/a",
        "//www.bbc.com/a",
        "javascript:alert(1)",
        "https://www.bbc.com/a b",
        "https://www.bbc.com/a\"b",
        "https://www.bbc.com/a\\b",
        "https://www.bbc.com/<script>",
        "https://www.bbc.com/\u{e9}",
        "https://sub.www.bbc.com/a",
        "https://127.0.0.1/a",
        "",
    ] {
        assert!(validate_url(bad, hosts).is_none(), "{bad:?}");
    }
    let long = format!("https://www.bbc.com/{}", "a".repeat(2100));
    assert!(validate_url(&long, hosts).is_none());
}

#[test]
fn story_ids_are_sixteen_lowercase_hex_and_stable() {
    let id = feed::story_id("bbc", "https://www.bbc.com/news/a-1");
    assert!(feed::is_story_id(&id));
    assert_eq!(id, feed::story_id("bbc", "https://www.bbc.com/news/a-1"));
    assert_ne!(id, feed::story_id("npr", "https://www.bbc.com/news/a-1"));
    for bad in [
        "",
        "ABCDEF0123456789",
        "0123456789abcde",
        "0123456789abcdeg",
        "0123456789abcdef0",
    ] {
        assert!(!feed::is_story_id(bad), "{bad:?}");
    }
}

// ---- RSS and Atom -------------------------------------------------------------------------------

#[test]
fn an_rss_feed_yields_clean_stories_and_drops_the_bad_items() {
    let items = [
        rss_item(
            "Fish &amp; chips &lt;b&gt;win&lt;/b&gt;",
            "http://www.bbc.com/news/a-1?at_medium=RSS",
            2,
            "<description><![CDATA[<p>Tasty <b>news</b> &amp; more</p><img src=\"x\">]]></description><media:thumbnail url=\"https://ichef.bbci.co.uk/ace/standard/240/a.jpg\"/>",
        ),
        // Off host link.
        rss_item("Off host", "https://evil.example.com/a", 1, ""),
        // No title.
        rss_item("   ", "https://www.bbc.com/news/a-2", 1, ""),
        // No link.
        format!("<item><title>No link</title><pubDate>{}</pubDate></item>", rfc2822_hours_ago(1)),
        // No date.
        "<item><title>No date</title><link>https://www.bbc.com/news/a-3</link></item>".to_owned(),
        // Too old and too far in the future.
        rss_item("Old", "https://www.bbc.com/news/a-4", 49, ""),
        rss_item("Future", "https://www.bbc.com/news/a-5", -2, ""),
        // Image on a foreign host is ignored; the story stays.
        rss_item(
            "Image off host",
            "https://www.bbc.com/news/a-6",
            3,
            "<media:thumbnail url=\"https://tracker.example.com/p.jpg\"/>",
        ),
        // Duplicate link (different query) keeps one story.
        rss_item("Fish and chips again", "https://www.bbc.com/news/a-1?x=1", 2, ""),
        rss_item("Control\u{1}chars\u{7} stripped", "https://www.bbc.com/news/a-7", 4, ""),
    ]
    .concat();
    let stories = parse_feed(rss(&items).as_bytes(), outlet("bbc"), NOW).unwrap();
    let titles: Vec<&str> = stories.iter().map(|s| s.title.as_str()).collect();
    assert_eq!(
        titles,
        [
            "Fish & chips win",
            "Image off host",
            "Controlchars stripped"
        ],
        "newest first; bad items dropped"
    );
    let first = &stories[0];
    assert_eq!(first.link, "https://www.bbc.com/news/a-1?at_medium=RSS");
    assert_eq!(first.summary, "Tasty news & more");
    assert_eq!(
        first.image_url.as_deref(),
        Some("https://ichef.bbci.co.uk/ace/standard/240/a.jpg")
    );
    assert_eq!(first.published_ms, NOW - 2 * HOUR);
    assert!(stories[1].image_url.is_none());
    assert!(first.id.len() == 16);
}

#[test]
fn an_atom_feed_is_parsed_with_its_link_href_and_updated_time() {
    let atom = String::from(
        "<?xml version=\"1.0\"?><feed xmlns=\"http://www.w3.org/2005/Atom\" xmlns:media=\"http://search.yahoo.com/mrss/\"><title>Verge</title><entry><title type=\"html\">Phone &amp;amp; laptop</title><link rel=\"self\" href=\"https://www.theverge.com/self\"/><link rel=\"alternate\" type=\"text/html\" href=\"https://www.theverge.com/2026/12/8/phone\"/><updated>2026-12-08T10:30:00+00:00</updated><summary type=\"html\">&lt;p&gt;A &lt;em&gt;summary&lt;/em&gt;&lt;/p&gt;</summary><media:thumbnail url=\"https://platform.theverge.com/wp/a.jpg\"/></entry><entry><title>Elsewhere</title><link href=\"https://evil.example.com/x\"/><updated>2026-12-08T10:00:00Z</updated></entry></feed>"
    );
    let stories = parse_feed(atom.as_bytes(), outlet("verge"), NOW).unwrap();
    assert_eq!(stories.len(), 1);
    assert_eq!(stories[0].title, "Phone & laptop");
    assert_eq!(stories[0].link, "https://www.theverge.com/2026/12/8/phone");
    assert_eq!(stories[0].summary, "A summary");
    assert_eq!(stories[0].published_ms, NOW - 90 * 60_000);
    assert_eq!(
        stories[0].image_url.as_deref(),
        Some("https://platform.theverge.com/wp/a.jpg")
    );
}

#[test]
fn an_enclosure_image_counts_only_when_it_is_an_image() {
    let items = rss_item(
        "Enclosed",
        "https://www.npr.org/2026/12/08/a",
        1,
        "<enclosure url=\"https://media.npr.org/a.mp3\" type=\"audio/mpeg\"/><enclosure url=\"https://media.npr.org/a.jpg\" type=\"image/jpeg\"/>",
    );
    let stories = parse_feed(rss(&items).as_bytes(), outlet("npr"), NOW).unwrap();
    assert_eq!(
        stories[0].image_url.as_deref(),
        Some("https://media.npr.org/a.jpg")
    );
}

#[test]
fn a_dtd_garbage_or_a_non_feed_document_is_a_bad_response() {
    let bomb = "<?xml version=\"1.0\"?><!DOCTYPE lolz [<!ENTITY lol \"lol\"><!ENTITY lol2 \"&lol;&lol;&lol;\">]><rss><channel><item><title>&lol2;</title><link>https://www.bbc.com/news/a</link></item></channel></rss>";
    for body in [
        bomb.to_owned(),
        "<!DOCTYPE rss><rss><channel/></rss>".to_owned(),
        "not xml at all".to_owned(),
        String::new(),
        "<html><body>hello</body></html>".to_owned(),
        "<rss><channel><item><title>x".to_owned(),
    ] {
        assert_eq!(
            parse_feed(body.as_bytes(), outlet("bbc"), NOW),
            Err(NewsError::BadResponse),
            "{body:?}"
        );
    }
    // A valid root with no items is an empty feed, not an error.
    assert_eq!(
        parse_feed(b"<rss><channel></channel></rss>", outlet("bbc"), NOW),
        Ok(vec![])
    );
}

#[test]
fn a_feed_is_capped_at_forty_items_newest_first() {
    let items: String = (0..60)
        .map(|n| {
            rss_item(
                &format!("Story {n}"),
                &format!("https://www.bbc.com/news/s-{n}"),
                n % 40,
                "",
            )
        })
        .collect();
    let stories = parse_feed(rss(&items).as_bytes(), outlet("bbc"), NOW).unwrap();
    assert_eq!(stories.len(), 40);
    assert!(stories
        .windows(2)
        .all(|pair| pair[0].published_ms >= pair[1].published_ms));
}

#[test]
fn summaries_are_capped_at_600_characters_and_titles_at_200() {
    let items = rss_item(
        &"t".repeat(500),
        "https://www.bbc.com/news/long",
        1,
        &format!("<description>{}</description>", "d ".repeat(900)),
    );
    let story = &parse_feed(rss(&items).as_bytes(), outlet("bbc"), NOW).unwrap()[0];
    assert_eq!(story.title.chars().count(), 200);
    assert!(story.summary.chars().count() <= 600);
}

// ---- redirects and size caps --------------------------------------------------------------------

#[test]
fn a_redirect_may_only_stay_on_the_first_host_over_https_without_credentials_for_three_hops() {
    let ok = |hops, first, scheme, next, creds| redirect_allowed(hops, first, scheme, next, creds);
    assert!(ok(
        0,
        Some("a.example.com"),
        "https",
        Some("a.example.com"),
        false
    ));
    assert!(ok(
        2,
        Some("a.example.com"),
        "https",
        Some("a.example.com"),
        false
    ));
    assert!(
        !ok(
            3,
            Some("a.example.com"),
            "https",
            Some("a.example.com"),
            false
        ),
        "max 3"
    );
    assert!(
        !ok(
            1,
            Some("a.example.com"),
            "https",
            Some("b.example.com"),
            false
        ),
        "other host"
    );
    assert!(
        !ok(
            0,
            Some("a.example.com"),
            "http",
            Some("a.example.com"),
            false
        ),
        "downgrade"
    );
    assert!(
        !ok(
            0,
            Some("a.example.com"),
            "https",
            Some("a.example.com"),
            true
        ),
        "credentials"
    );
    assert!(!ok(0, None, "https", Some("a.example.com"), false));
    assert!(!ok(0, Some("a.example.com"), "https", None, false));
}

#[test]
fn the_documented_caps_are_the_constants() {
    assert_eq!(MAX_FEED_BYTES, 512 * 1024);
    assert_eq!(reader::MAX_HTML_BYTES, 3 * 1024 * 1024);
    assert_eq!(image::MAX_IMAGE_BYTES, 3 * 1024 * 1024);
    assert_eq!(image::MAX_FAVICON_BYTES, 64 * 1024);
    assert_eq!(MAX_STORIES, 300);
    assert_eq!(cluster::MAX_CLUSTER_MEMBERS, 12);
    assert_eq!(REQUEST_TIMEOUT, Duration::from_secs(8));
    assert_eq!(CONNECT_TIMEOUT, Duration::from_secs(5));
    assert_eq!(MAX_REDIRECTS, 3);
}

// ---- clustering ---------------------------------------------------------------------------------

fn item(id: &str, outlet: &str, hours_ago: f64, title: &str) -> Item {
    Item {
        id: id.to_owned(),
        outlet: outlet.to_owned(),
        published_ms: NOW - (hours_ago * HOUR as f64) as i64,
        tokens: cluster::tokenize(title),
    }
}

#[test]
fn titles_tokenize_folded_stemmed_and_without_stopwords() {
    assert_eq!(
        cluster::tokenize("The Caf\u{e9}'s Rockets: LAUNCH delayed by weather!"),
        ["cafe", "delayed", "launch", "rocket", "weather"]
    );
    assert_eq!(cluster::tokenize("AI is on it"), Vec::<String>::new());
}

#[test]
fn the_same_event_across_outlets_forms_one_cluster_with_the_most_central_lead() {
    let items = vec![
        item("a", "bbc", 3.0, "Rocket launch delayed by weather"),
        item("b", "npr", 2.0, "Weather delays rocket launch again"),
        item(
            "c",
            "guardian",
            1.0,
            "Rocket launch delayed again by weather",
        ),
        item("d", "bbc", 1.0, "Stock market closes higher on earnings"),
    ];
    let groups = cluster::cluster(&items);
    assert_eq!(groups.len(), 2);
    let rocket = groups
        .iter()
        .find(|g| g.members.len() == 3)
        .expect("one cluster of three");
    assert_eq!(rocket.outlet_count, 3);
    // Newest first.
    let times: Vec<i64> = rocket
        .members
        .iter()
        .map(|m| items[*m].published_ms)
        .collect();
    assert!(times.windows(2).all(|p| p[0] >= p[1]));
    assert!(rocket.members.contains(&rocket.lead));
    let single = groups.iter().find(|g| g.members == vec![3]).unwrap();
    assert_eq!(single.outlet_count, 1);
    assert_eq!(single.lead, 3);
}

#[test]
fn near_misses_stay_apart_and_a_36_hour_gap_splits_the_story() {
    // Only one shared token, then identical titles 40 hours apart.
    let apart = vec![
        item("a", "bbc", 1.0, "Rocket launch delayed by weather"),
        item("b", "npr", 1.0, "Rocket company stock falls after earnings"),
    ];
    assert_eq!(cluster::cluster(&apart).len(), 2);
    let late = vec![
        item("a", "bbc", 1.0, "Rocket launch delayed by weather"),
        item("b", "npr", 41.0, "Rocket launch delayed by weather"),
    ];
    assert_eq!(cluster::cluster(&late).len(), 2, "outside 36 h");
    let near = vec![
        item("a", "bbc", 1.0, "Rocket launch delayed by weather"),
        item("b", "npr", 36.0, "Rocket launch delayed by weather"),
    ];
    assert_eq!(cluster::cluster(&near).len(), 1, "inside 36 h");
}

#[test]
fn a_cluster_is_capped_at_twelve_members_and_the_overflow_is_its_own_cluster() {
    let items: Vec<Item> = (0..15)
        .map(|n| {
            item(
                &format!("{n:02}"),
                "bbc",
                n as f64 * 0.1,
                "Rocket launch delayed by weather",
            )
        })
        .collect();
    let mut sizes: Vec<usize> = cluster::cluster(&items)
        .iter()
        .map(|g| g.members.len())
        .collect();
    sizes.sort_unstable();
    assert_eq!(sizes, [3, 12]);
}

#[test]
fn the_lead_is_the_member_most_similar_to_the_rest_with_ties_to_the_newest() {
    // A and C share one token only, so they join through B, which is the most central member.
    let items = vec![
        item("a", "bbc", 1.0, "alpha bravo charlie delta echo"),
        item("b", "npr", 5.0, "alpha bravo charlie foxtrot"),
        item("c", "guardian", 3.0, "charlie foxtrot golf"),
    ];
    let groups = cluster::cluster(&items);
    assert_eq!(groups.len(), 1, "A and C join through B");
    assert_eq!(
        groups[0].lead, 1,
        "B is the most similar to the others, though it is the oldest"
    );
    // Equal centrality: the newest wins, whichever way the input is ordered.
    let tie = vec![
        item("a", "bbc", 4.0, "alpha bravo charlie delta"),
        item("b", "npr", 2.0, "alpha bravo charlie delta"),
    ];
    assert_eq!(cluster::cluster(&tie)[0].lead, 1);
    let swapped = vec![tie[1].clone(), tie[0].clone()];
    assert_eq!(cluster::cluster(&swapped)[0].lead, 0);
}

#[test]
fn clustering_is_deterministic() {
    let items: Vec<Item> = (0..40)
        .map(|n| {
            item(
                &format!("{n:02}"),
                if n % 2 == 0 { "bbc" } else { "npr" },
                (n % 7) as f64,
                &format!("topic{} story shared words here", n % 5),
            )
        })
        .collect();
    assert_eq!(cluster::cluster(&items), cluster::cluster(&items));
}

#[test]
fn general_feed_stories_are_tagged_from_the_keyword_table_and_default_to_world() {
    assert_eq!(
        cluster::tag_topic("NASA rocket reaches orbit", ""),
        NewsTopic::Space
    );
    assert_eq!(
        cluster::tag_topic("OpenAI launches new chatbot", ""),
        NewsTopic::Tech
    );
    assert_eq!(
        cluster::tag_topic("Hospital cancer vaccine trial", ""),
        NewsTopic::Health
    );
    assert_eq!(
        cluster::tag_topic("Heatwave and wildfire warming alert", ""),
        NewsTopic::Climate
    );
    assert_eq!(
        cluster::tag_topic("Premier League match ends in goal feast", ""),
        NewsTopic::Sports
    );
    assert_eq!(
        cluster::tag_topic("Bank raises inflation forecast", ""),
        NewsTopic::Business
    );
    assert_eq!(
        cluster::tag_topic("Talks continue between leaders", ""),
        NewsTopic::World
    );
    assert_eq!(
        cluster::tag_topic("Plain headline", "a vaccine and a doctor"),
        NewsTopic::Health
    );
}

#[test]
fn top_stories_math_matches_the_plan() {
    assert!((cluster::recency(0) - 1.0).abs() < 1e-9);
    assert!((cluster::recency(12 * HOUR) - 0.5).abs() < 1e-9);
    assert!(
        (cluster::recency(-5 * HOUR) - 1.0).abs() < 1e-9,
        "the future is brand new"
    );
    assert_eq!(cluster::popularity(1), 0.0);
    assert!((cluster::popularity(4) - 0.6).abs() < 1e-9);
    assert_eq!(cluster::popularity(20), 1.0);
    // Plan 6.5 story B: 1 h old, 4 outlets: recency 0.944, base 0.944.
    assert!((cluster::base_score(HOUR, 4) - 0.9439).abs() < 1e-3);
    assert!((cluster::top_score(HOUR, 4, 5) - cluster::base_score(HOUR, 4) * 1.6).abs() < 1e-9);
}

// ---- the feed build -----------------------------------------------------------------------------

fn parsed(id: &str, title: &str, hours_ago: i64, link_suffix: &str) -> feed::ParsedStory {
    feed::ParsedStory {
        id: id.to_owned(),
        title: title.to_owned(),
        summary: String::new(),
        published_ms: NOW - hours_ago * HOUR,
        link: format!("https://www.bbc.com/news/{link_suffix}"),
        image_url: None,
        content_html: None,
    }
}

fn entry(stories: Vec<feed::ParsedStory>, fetched_ms: i64) -> SourceEntry {
    SourceEntry {
        stories,
        fetched_ms,
    }
}

#[test]
fn the_build_dedupes_tags_clusters_and_keeps_local_stories_out_of_top_stories() {
    let region = outlets::region("gb-england");
    let plan = sources(region);
    let tech_url = outlet("bbc").feeds[1].url;
    let general_url = outlet("bbc").feeds[0].url;
    let region_url = region.unwrap().url;
    let mut entries: HashMap<&'static str, SourceEntry> = HashMap::new();
    entries.insert(
        tech_url,
        entry(
            vec![parsed(
                "1111111111111111",
                "Chip maker unveils new processor",
                2,
                "t1",
            )],
            NOW,
        ),
    );
    entries.insert(
        general_url,
        entry(
            vec![
                // The same story as the tech feed: the specific feed wins the topic.
                parsed(
                    "1111111111111111",
                    "Chip maker unveils new processor",
                    2,
                    "t1",
                ),
                parsed(
                    "2222222222222222",
                    "Talks continue between leaders",
                    1,
                    "w1",
                ),
            ],
            NOW,
        ),
    );
    entries.insert(
        region_url,
        entry(
            vec![
                parsed("3333333333333333", "Council approves new bus lane", 1, "l1"),
                parsed(
                    "2222222222222222",
                    "Talks continue between leaders",
                    1,
                    "w1",
                ),
            ],
            NOW,
        ),
    );
    let built = build_feed(
        &plan,
        &entries,
        &["npr".to_owned(), "npr".to_owned()],
        region,
        NOW,
    );
    let feed = &built.feed;
    assert_eq!(feed.stories.len(), 3);
    assert!(feed
        .stories
        .windows(2)
        .all(|p| p[0].published_ms >= p[1].published_ms));
    let by_id = |id: &str| feed.stories.iter().find(|s| s.id == id).unwrap();
    assert_eq!(by_id("1111111111111111").topic, NewsTopic::Tech);
    assert_eq!(by_id("2222222222222222").topic, NewsTopic::World);
    assert!(
        !by_id("2222222222222222").local,
        "the national feed wins the duplicate"
    );
    assert!(by_id("3333333333333333").local);
    assert_eq!(feed.local_region.as_deref(), Some("England"));
    assert_eq!(feed.failed_outlets, ["npr"]);
    assert!(!feed.stale);
    assert_eq!(feed.fetched_at_ms, NOW);
    assert_eq!(feed.outlets.len(), outlets::OUTLETS.len());
    assert!(feed
        .outlets
        .iter()
        .all(|o| o.icon_id.as_deref().is_some_and(feed::is_story_id)));
    // Every story belongs to exactly one cluster that lists it.
    for story in &feed.stories {
        let cluster = feed
            .clusters
            .iter()
            .find(|c| c.id == story.cluster_id)
            .unwrap();
        assert!(cluster.member_ids.contains(&story.id));
    }
    let local_cluster = feed.clusters.iter().find(|c| c.local).unwrap();
    assert_eq!(local_cluster.lead_id, "3333333333333333");
    // The glance candidates never include a local story.
    assert!(built
        .glance
        .iter()
        .all(|c| c.headline != "Council approves new bus lane"));
    assert_eq!(built.glance.len(), 2);
    assert_eq!(built.region, Some("gb-england"));
}

#[test]
fn a_source_older_than_an_hour_and_a_story_older_than_48_hours_are_dropped() {
    let plan = sources(None);
    let url = outlet("bbc").feeds[0].url;
    let mut entries: HashMap<&'static str, SourceEntry> = HashMap::new();
    entries.insert(
        url,
        entry(
            vec![parsed("1111111111111111", "Kept story here", 1, "k")],
            NOW - RETAIN_MS,
        ),
    );
    let kept = build_feed(&plan, &entries, &[], None, NOW);
    assert_eq!(
        kept.feed.stories.len(),
        1,
        "exactly an hour old is still kept"
    );
    assert!(kept.feed.local_region.is_none());
    entries.insert(
        url,
        entry(
            vec![parsed("1111111111111111", "Kept story here", 1, "k")],
            NOW - RETAIN_MS - 1,
        ),
    );
    assert!(build_feed(&plan, &entries, &[], None, NOW)
        .feed
        .stories
        .is_empty());
    entries.insert(
        url,
        entry(
            vec![parsed("1111111111111111", "Too old story", 49, "o")],
            NOW,
        ),
    );
    assert!(build_feed(&plan, &entries, &[], None, NOW)
        .feed
        .stories
        .is_empty());
}

#[test]
fn the_build_keeps_the_newest_300_stories() {
    let plan = sources(None);
    let url = outlet("bbc").feeds[0].url;
    let stories: Vec<feed::ParsedStory> = (0..350)
        .map(|n| {
            parsed(
                &format!("{n:016x}"),
                &format!("unique{n} headline{n} words{n}"),
                1 + (n as i64 % 40),
                &format!("s{n}"),
            )
        })
        .collect();
    let mut entries: HashMap<&'static str, SourceEntry> = HashMap::new();
    entries.insert(url, entry(stories, NOW));
    let built = build_feed(&plan, &entries, &[], None, NOW);
    assert_eq!(built.feed.stories.len(), 300);
    // 350 stories aged 1 to 40 hours: the 50 oldest (40 h down to part of 34 h) are cut.
    assert!(built
        .feed
        .stories
        .iter()
        .all(|s| s.published_ms >= NOW - 34 * HOUR));
    assert!(built
        .feed
        .stories
        .iter()
        .any(|s| s.published_ms == NOW - HOUR));
}

#[test]
fn sources_cover_every_feed_and_add_one_region_feed_last() {
    let without = sources(None);
    let total: usize = outlets::OUTLETS.iter().map(|o| o.feeds.len()).sum();
    assert_eq!(without.len(), total);
    let region = outlets::region("us");
    let with = sources(region);
    assert_eq!(with.len(), total + 1);
    let last = with.last().unwrap();
    assert!(last.local && last.url == region.unwrap().url && last.topic.is_none());
    assert!(with.iter().filter(|s| s.local).count() == 1);
    let positions: Vec<u8> = without.iter().map(|s| s.order).collect();
    assert!(
        positions.windows(2).all(|p| p[0] <= p[1]),
        "specific feeds before general ones"
    );
}

// ---- cache decisions ----------------------------------------------------------------------------

#[test]
fn the_cache_decision_follows_freshness_region_and_the_force_throttle() {
    use Decision::{Fetch, Serve};
    assert_eq!(decide(None, 0, false, i64::MAX), Fetch, "nothing built");
    assert_eq!(
        decide(None, 0, true, 0),
        Fetch,
        "nothing built, even throttled"
    );
    assert_eq!(
        decide(Some(false), 0, false, i64::MAX),
        Fetch,
        "another region"
    );
    assert_eq!(decide(Some(true), FRESH_MS - 1, false, i64::MAX), Serve);
    assert_eq!(decide(Some(true), FRESH_MS, false, i64::MAX), Fetch);
    assert_eq!(
        decide(Some(true), 1, true, FORCE_MIN_GAP_MS - 1),
        Serve,
        "forced too soon"
    );
    assert_eq!(decide(Some(true), 1, true, FORCE_MIN_GAP_MS), Fetch);
}

// ---- regions ------------------------------------------------------------------------------------

#[test]
fn a_saved_city_maps_to_a_region_or_to_none() {
    assert_eq!(
        outlets::region_for("GB", Some("England")).unwrap().id,
        "gb-england"
    );
    assert_eq!(
        outlets::region_for("gb", Some("scotland")).unwrap().id,
        "gb-scotland"
    );
    assert_eq!(
        outlets::region_for("GB", Some("Isle of Man")).unwrap().id,
        "gb"
    );
    assert_eq!(outlets::region_for("GB", None).unwrap().id, "gb");
    assert_eq!(outlets::region_for("US", Some("Ohio")).unwrap().id, "us");
    assert!(outlets::region_for("FR", Some("Paris")).is_none());
    assert!(outlets::region_for("", None).is_none());
    // P3-C1: the extra regions map by country code (any admin area), each to its own regional outlet and feed.
    for (country, admin1, id, outlet) in [
        ("CA", Some("Ontario"), "ca", "cbc"),
        ("au", None, "au", "abcau"),
        ("IE", Some("Leinster"), "ie", "rte"),
        ("IN", Some("Maharashtra"), "in", "hindu"),
        ("DE", Some("Berlin"), "de", "dw"),
    ] {
        let region = outlets::region_for(country, admin1).expect(id);
        assert_eq!(region.id, id);
        assert_eq!(region.outlet, outlet);
        assert!(outlets::REGION_OUTLETS.iter().any(|o| o.id == outlet));
    }
}

fn weather_city(id: &str, country: &str, admin1: Option<&str>) -> crate::weather::WeatherCity {
    crate::weather::WeatherCity {
        id: id.to_owned(),
        name: format!("City {id}"),
        admin1: admin1.map(str::to_owned),
        country: "Country".to_owned(),
        country_code: country.to_owned(),
        latitude: 1.0,
        longitude: 2.0,
        timezone: "UTC".to_owned(),
    }
}

#[test]
fn local_follows_the_weather_default_city_then_the_first_city_and_hides_without_either() {
    let mut state = crate::weather::WeatherState::default();
    assert!(region_for_weather(&state).is_none(), "no city");
    state.cities = vec![
        weather_city("om:1", "FR", None),
        weather_city("om:2", "US", Some("Ohio")),
    ];
    assert!(
        region_for_weather(&state).is_none(),
        "first city has no feed"
    );
    state.default_city_id = Some("om:2".to_owned());
    assert_eq!(region_for_weather(&state).unwrap().id, "us");
}

// ---- outlets table ------------------------------------------------------------------------------

#[test]
fn the_allowlist_is_well_formed() {
    let mut ids = std::collections::HashSet::new();
    for outlet in outlets::OUTLETS {
        assert!(ids.insert(outlet.id), "duplicate outlet id");
        assert!(
            !outlet.feeds.is_empty() && !outlet.article_hosts.is_empty() && !outlet.name.is_empty()
        );
        assert!(outlet.icon_url.starts_with("https://"));
        for host in outlet.article_hosts.iter().chain(outlet.image_hosts) {
            assert!(
                !host.contains("://") && !host.contains('/') && host == &host.to_ascii_lowercase(),
                "{host}"
            );
        }
        for feed in outlet.feeds {
            assert!(feed.url.starts_with("https://"), "{}", feed.url);
        }
        assert!(!outlets::host_allowed(
            outlet.article_hosts,
            "WWW.example.test"
        ));
    }
    for region in outlets::REGIONS {
        let owner = outlets::outlet(region.outlet).expect("region outlet exists");
        assert!(region.url.starts_with("https://"));
        assert_eq!(region.country, region.country.to_ascii_uppercase());
        assert!(!owner.feeds.is_empty());
    }
    for topic in NewsTopic::ALL {
        assert_eq!(NewsTopic::from_id(topic.id()), Some(topic));
    }
    assert!(NewsTopic::from_id("local").is_none());
    assert!(!outlets::host_allowed(
        &["a.example.com"],
        "evil-a.example.com"
    ));
    assert!(outlets::host_allowed(&["a.example.com"], "A.EXAMPLE.COM"));
}

// ---- errors -------------------------------------------------------------------------------------

#[test]
fn error_kinds_codes_and_messages_match_the_plan_and_never_carry_a_url() {
    let table = [
        (
            NewsError::Offline,
            IpcErrorCode::Unavailable,
            "offline",
            "The news sources could not be reached",
        ),
        (
            NewsError::Timeout,
            IpcErrorCode::Timeout,
            "timeout",
            "The news sources took too long",
        ),
        (
            NewsError::BadResponse,
            IpcErrorCode::Unavailable,
            "badResponse",
            "A news source sent an unusable answer",
        ),
        (
            NewsError::NotFound,
            IpcErrorCode::NotFound,
            "notFound",
            "That story is no longer available",
        ),
        (
            NewsError::InvalidInput,
            IpcErrorCode::Invalid,
            "invalidInput",
            "That news request is not valid",
        ),
        (
            NewsError::ShuttingDown,
            IpcErrorCode::Cancelled,
            "shuttingDown",
            "The shell is closing",
        ),
    ];
    for (error, code, kind, message) in table {
        let ipc = error.to_ipc();
        assert_eq!(ipc.code, code);
        assert_eq!(ipc.message, message);
        assert_eq!(error.kind(), kind);
        assert!(!ipc.message.contains("http") && !ipc.message.contains('/'));
        assert_eq!(
            ipc.details
                .as_ref()
                .and_then(|d| d.get("kind"))
                .map(String::as_str),
            Some(kind)
        );
    }
}

// ---- images -------------------------------------------------------------------------------------

fn png(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13];
    bytes.extend_from_slice(b"IHDR");
    bytes.extend_from_slice(&width.to_be_bytes());
    bytes.extend_from_slice(&height.to_be_bytes());
    bytes.extend_from_slice(&[8, 6, 0, 0, 0, 0, 0, 0, 0]);
    bytes
}

fn jpeg(width: u16, height: u16) -> Vec<u8> {
    let mut bytes = vec![0xff, 0xd8, 0xff, 0xe0, 0, 4, 0, 0]; // SOI, a 4-byte APP0
    bytes.extend_from_slice(&[0xff, 0xc0, 0, 11, 8]);
    bytes.extend_from_slice(&height.to_be_bytes());
    bytes.extend_from_slice(&width.to_be_bytes());
    bytes.extend_from_slice(&[1, 1, 0x11, 0]);
    bytes
}

fn gif(width: u16, height: u16) -> Vec<u8> {
    let mut bytes = b"GIF89a".to_vec();
    bytes.extend_from_slice(&width.to_le_bytes());
    bytes.extend_from_slice(&height.to_le_bytes());
    bytes
}

fn webp_vp8x(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = b"RIFF\0\0\0\0WEBPVP8X\x0a\0\0\0\0\0\0\0".to_vec();
    bytes.extend_from_slice(&(width - 1).to_le_bytes()[..3]);
    bytes.extend_from_slice(&(height - 1).to_le_bytes()[..3]);
    bytes
}

fn webp_vp8l(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = b"RIFF\0\0\0\0WEBPVP8L\0\0\0\0\x2f".to_vec();
    let bits = (width - 1) | ((height - 1) << 14);
    bytes.extend_from_slice(&bits.to_le_bytes());
    bytes
}

fn webp_vp8(width: u16, height: u16) -> Vec<u8> {
    let mut bytes = b"RIFF\0\0\0\0WEBPVP8 \0\0\0\0\0\0\0".to_vec();
    bytes.extend_from_slice(&[0x9d, 0x01, 0x2a]);
    bytes.extend_from_slice(&width.to_le_bytes());
    bytes.extend_from_slice(&height.to_le_bytes());
    bytes
}

#[test]
fn image_headers_are_sniffed_and_sized_without_decoding() {
    use image::Kind;
    assert_eq!(
        image::dimensions(&png(640, 360), Kind::Png),
        Some((640, 360))
    );
    assert_eq!(
        image::dimensions(&jpeg(1200, 800), Kind::Jpeg),
        Some((1200, 800))
    );
    assert_eq!(image::dimensions(&gif(32, 16), Kind::Gif), Some((32, 16)));
    assert_eq!(
        image::dimensions(&webp_vp8x(1920, 1080), Kind::Webp),
        Some((1920, 1080))
    );
    assert_eq!(
        image::dimensions(&webp_vp8l(300, 200), Kind::Webp),
        Some((300, 200))
    );
    assert_eq!(
        image::dimensions(&webp_vp8(640, 480), Kind::Webp),
        Some((640, 480))
    );
    assert_eq!(image::sniff(&png(1, 1)), Some(Kind::Png));
    assert_eq!(image::sniff(&jpeg(1, 1)), Some(Kind::Jpeg));
    assert_eq!(image::sniff(b"<html>"), None);
    assert_eq!(image::sniff(&[]), None);
    // Truncated headers never panic.
    for bytes in [png(5, 5), jpeg(5, 5), gif(5, 5), webp_vp8x(5, 5)] {
        for cut in 0..bytes.len() {
            let head = &bytes[..cut];
            if let Some(kind) = image::sniff(head) {
                let _ = image::dimensions(head, kind);
            }
        }
    }
}

#[test]
fn images_over_4096_or_16_megapixels_or_of_another_type_are_rejected() {
    assert!(
        image::validate(&png(4096, 3000), false).is_ok(),
        "12.3 MP inside both limits"
    );
    assert!(image::validate(&png(4097, 10), false).is_err());
    assert!(image::validate(&png(10, 4097), false).is_err());
    assert!(image::validate(&png(4096, 4096), false).is_err(), "16.7 MP");
    assert!(image::validate(&png(0, 10), false).is_err());
    assert!(
        image::validate(&jpeg(4000, 4000), false).is_ok(),
        "exactly 16 MP"
    );
    assert!(image::validate(&gif(100, 100), false).is_ok());
    assert!(image::validate(b"<svg xmlns='http://www.w3.org/2000/svg'/>", false).is_err());
    assert!(
        image::validate(b"GIF89a", false).is_err(),
        "unreadable header"
    );
    let ico = [0, 0, 1, 0, 1, 0];
    assert!(
        image::validate(&ico, true).is_ok(),
        "an icon only as a favicon"
    );
    assert!(image::validate(&ico, false).is_err());
}

#[test]
fn only_an_outlets_own_image_hosts_can_be_registered_and_unknown_ids_are_not_found() {
    let bbc = outlet("bbc");
    let ok = image::register(bbc, "https://ichef.bbci.co.uk/a.jpg", false).unwrap();
    assert!(feed::is_story_id(&ok));
    assert_eq!(
        ok,
        image::register(bbc, "https://ichef.bbci.co.uk/a.jpg", false).unwrap(),
        "stable id"
    );
    assert_ne!(
        ok,
        image::register(bbc, "https://ichef.bbci.co.uk/b.jpg", false).unwrap()
    );
    assert!(image::register(bbc, "https://evil.example.com/a.jpg", false).is_none());
    assert!(
        image::register(bbc, "https://www.bbc.com/a.jpg", false).is_none(),
        "an article host is not an image host"
    );
    assert!(
        image::register(bbc, "https://www.bbc.com/favicon.ico", true).is_some(),
        "a favicon may sit on an article host"
    );
    assert!(
        image::register(bbc, "http://ichef.bbci.co.uk/a.jpg", false).is_some(),
        "upgraded to https"
    );
    assert!(
        image::register(outlet("npr"), "https://ichef.bbci.co.uk/a.jpg", false).is_none(),
        "another outlet's host"
    );
    let missing = tauri::async_runtime::block_on(image::load("0000000000000000"));
    assert_eq!(missing.unwrap_err(), NewsError::NotFound);
}

// ---- reader -------------------------------------------------------------------------------------

fn paragraph(seed: &str) -> String {
    format!(
        "<p>{seed} is the opening of a long sentence that keeps going for a while to be useful. {}</p>",
        "More words follow so the paragraph carries real weight in the density check. ".repeat(2)
    )
}

fn article_page(extra_head: &str, body: &str) -> String {
    format!(
        "<html><head><title>Fallback title</title>{extra_head}<script>var secret = 'script text';</script><style>.x{{}}</style></head><body><nav><a href=\"https://www.nasa.gov/\">Home</a></nav>{body}<footer><p>Footer text that must not appear anywhere at all.</p></footer></body></html>"
    )
}

fn texts(article: &NewsArticle) -> String {
    serde_json::to_string(&article.blocks).unwrap()
}

#[test]
fn an_article_becomes_typed_blocks_with_no_html_scripts_ads_or_foreign_images() {
    let head = "<meta property=\"og:title\" content=\"Rocket reaches orbit\"><meta property=\"og:description\" content=\"A new rocket reached orbit on its first attempt after a long delay.\"><meta name=\"author\" content=\"Jo Writer\"><meta property=\"article:published_time\" content=\"2026-12-08T10:00:00Z\"><meta property=\"og:image\" content=\"https://www.nasa.gov/img/hero.jpg\">";
    let body = format!(
        "<article><h1>Rocket reaches orbit</h1><div class=\"share-bar\"><p>Share on social networks right now, please do it today.</p></div>\
         <p>Lead with <strong>bold</strong>, <em>italic</em> and <a href=\"https://example.org/path?q=1\">a link</a> then <a href=\"javascript:alert(1)\">bad link</a> text that continues beyond forty characters. Second sentence here.</p>\
         <script>alert('x')</script><iframe src=\"https://evil.example.com\"></iframe><form><p>Form paragraph must be dropped completely from output text.</p></form>\
         <h2>Second part</h2>{}{}<h4>Deep heading</h4>\
         <blockquote>A quoted line that stays in the article.</blockquote><ul><li>One</li><li>Two</li></ul><ol><li>First</li></ol>\
         <figure><img src=\"https://www.nasa.gov/img/a.jpg\" alt=\"A rocket\"><figcaption>Caption text</figcaption></figure>\
         <figure><img src=\"https://tracker.example.com/p.jpg\" alt=\"Tracker\"></figure><div class=\"promo\"><p>Buy our newsletter now and save lots of money today.</p></div></article>",
        paragraph("Second paragraph"),
        paragraph("Third paragraph")
    );
    let article = reader::extract(&article_page(head, &body), outlet("nasa"), "Fallback", NOW);
    assert_eq!(article.status, NewsArticleStatus::Ok);
    assert_eq!(article.title, "Rocket reaches orbit");
    assert_eq!(article.byline.as_deref(), Some("Jo Writer"));
    assert_eq!(article.published_ms, Some(NOW - 2 * HOUR));
    assert!(article
        .hero_image_id
        .as_deref()
        .is_some_and(feed::is_story_id));
    assert!(article.read_minutes >= 1);
    let json = texts(&article);
    for banned in [
        "secret",
        "script text",
        "alert",
        "Footer text",
        "Share on social",
        "Form paragraph",
        "Buy our newsletter",
        "evil.example.com",
        "tracker.example.com",
        "javascript",
        "<",
        "https://",
        "/path",
    ] {
        assert!(!json.contains(banned), "{banned} leaked: {json}");
    }
    let mut kinds = Vec::new();
    for block in &article.blocks {
        kinds.push(match block {
            NewsBlock::Paragraph { .. } => "p",
            NewsBlock::Heading { level, .. } => {
                if *level == 2 {
                    "h2"
                } else {
                    "h3"
                }
            }
            NewsBlock::Quote { .. } => "q",
            NewsBlock::List { ordered, .. } => {
                if *ordered {
                    "ol"
                } else {
                    "ul"
                }
            }
            NewsBlock::Image { .. } => "img",
        });
    }
    assert_eq!(kinds, ["p", "h2", "p", "p", "h3", "q", "ul", "ol", "img"]);
    let NewsBlock::Paragraph { spans } = &article.blocks[0] else {
        panic!("first block")
    };
    assert!(spans
        .iter()
        .any(|s| matches!(s, NewsSpan::Strong { text } if text == "bold")));
    assert!(spans
        .iter()
        .any(|s| matches!(s, NewsSpan::Em { text } if text == "italic")));
    assert!(spans.iter().any(
        |s| matches!(s, NewsSpan::Link { text, host } if text == "a link" && host == "example.org")
    ));
    assert!(!spans
        .iter()
        .any(|s| matches!(s, NewsSpan::Link { text, .. } if text == "bad link")));
    let image = article.blocks.iter().find_map(|b| match b {
        NewsBlock::Image {
            image_id,
            alt,
            caption,
        } => Some((image_id, alt, caption)),
        _ => None,
    });
    let (id, alt, caption) = image.expect("one allowed image");
    assert!(feed::is_story_id(id));
    assert_eq!(alt, "A rocket");
    assert_eq!(caption.as_deref(), Some("Caption text"));
    // "In short": the description, then the first paragraph's first sentence, distinct, at most three.
    assert!(!article.summary.is_empty() && article.summary.len() <= 3);
    assert_eq!(
        article.summary[0],
        "A new rocket reached orbit on its first attempt after a long delay."
    );
    let unique: std::collections::HashSet<&String> = article.summary.iter().collect();
    assert_eq!(unique.len(), article.summary.len());
}

#[test]
fn an_article_without_an_article_element_falls_back_to_the_densest_container() {
    let links = "<a href=\"https://www.nasa.gov/a\">related link text here</a> ".repeat(20);
    let body = format!(
        "<div id=\"menu\"><p>{links}</p><p>{links}</p><p>{links}</p></div><div id=\"story\">{}{}{}</div>",
        paragraph("Alpha"),
        paragraph("Beta"),
        paragraph("Gamma")
    );
    let article = reader::extract(&article_page("", &body), outlet("nasa"), "Fallback", NOW);
    assert_eq!(article.status, NewsArticleStatus::Ok);
    assert_eq!(article.title, "Fallback");
    let json = texts(&article);
    assert!(json.contains("Alpha") && json.contains("Gamma"));
    assert!(!json.contains("related link text"));
}

#[test]
fn a_thin_page_is_unsupported_and_a_non_page_has_no_blocks() {
    let body = "<article><p>Too short to be a story at all, really not enough here.</p></article>";
    let article = reader::extract(&article_page("", body), outlet("nasa"), "Fallback", NOW);
    assert_eq!(article.status, NewsArticleStatus::Unsupported);
    assert!(article.blocks.is_empty() && article.summary.is_empty());
    let empty = reader::extract("", outlet("nasa"), "Fallback", NOW);
    assert_eq!(empty.status, NewsArticleStatus::Unsupported);
    assert_eq!(empty.title, "Fallback");
    let bare = reader::bare(NewsArticleStatus::Paywall, "Headline", Some(5));
    assert_eq!(
        (bare.status, bare.title.as_str(), bare.published_ms),
        (NewsArticleStatus::Paywall, "Headline", Some(5))
    );
}

#[test]
fn paywall_signals_return_the_head_and_at_most_the_first_paragraph() {
    let text = format!(
        "{}{}{}",
        paragraph("First"),
        paragraph("Second"),
        paragraph("Third")
    );
    let ld = "<script type=\"application/ld+json\">{\"@type\":\"NewsArticle\",\"isAccessibleForFree\":false}</script>";
    let body = format!("<article>{text}</article>");
    let paywalled = reader::extract(&article_page(ld, &body), outlet("nasa"), "Fallback", NOW);
    assert_eq!(paywalled.status, NewsArticleStatus::Paywall);
    assert_eq!(paywalled.blocks.len(), 1);
    assert!(paywalled.summary.is_empty());
    let nested = "<script type=\"application/ld+json\">{\"@graph\":[{\"isAccessibleForFree\":\"False\"}]}</script>";
    assert_eq!(
        reader::extract(&article_page(nested, &body), outlet("nasa"), "F", NOW).status,
        NewsArticleStatus::Paywall
    );
    let free = "<script type=\"application/ld+json\">{\"isAccessibleForFree\":true}</script>";
    assert_eq!(
        reader::extract(&article_page(free, &body), outlet("nasa"), "F", NOW).status,
        NewsArticleStatus::Ok
    );
    let broken = "<script type=\"application/ld+json\">{not json</script>";
    assert_eq!(
        reader::extract(&article_page(broken, &body), outlet("nasa"), "F", NOW).status,
        NewsArticleStatus::Ok
    );
    let marker = format!("<div class=\"piano-paywall\"></div><article>{text}</article>");
    assert_eq!(
        reader::extract(&article_page("", &marker), outlet("espn"), "F", NOW).status,
        NewsArticleStatus::Paywall,
        "a per-outlet marker selector"
    );
}

#[test]
fn caps_hold_for_blocks_images_and_paragraph_length() {
    let many: String = (0..450).map(|n| format!("<h2>Heading {n}</h2>")).collect();
    let images: String = (0..30)
        .map(|n| format!("<img src=\"https://www.nasa.gov/img/{n}.jpg\" alt=\"i\">"))
        .collect();
    let giant = format!("<p>{}</p>", "word ".repeat(2000));
    let body = format!("<article>{giant}{giant}{giant}{images}{many}</article>");
    let article = reader::extract(&article_page("", &body), outlet("nasa"), "F", NOW);
    assert_eq!(article.status, NewsArticleStatus::Ok);
    assert!(article.blocks.len() <= reader::MAX_BLOCKS);
    let image_count = article
        .blocks
        .iter()
        .filter(|b| matches!(b, NewsBlock::Image { .. }))
        .count();
    assert!(image_count <= reader::MAX_IMAGES);
    for block in &article.blocks {
        if let NewsBlock::Paragraph { spans } = block {
            let length: usize = spans
                .iter()
                .map(|s| match s {
                    NewsSpan::Text { text }
                    | NewsSpan::Em { text }
                    | NewsSpan::Strong { text }
                    | NewsSpan::Link { text, .. } => text.chars().count(),
                })
                .sum();
            assert!(length <= reader::MAX_PARAGRAPH_CHARS);
        }
    }
}

#[test]
fn sentences_split_after_real_stops_only_and_summaries_follow_the_rules() {
    assert_eq!(
        reader::first_sentence("Dr. Smith met Mr. Jones. They talked."),
        "Dr. Smith met Mr. Jones."
    );
    assert_eq!(
        reader::first_sentence("The U.S. economy grew. More later."),
        "The U.S. economy grew."
    );
    assert_eq!(
        reader::first_sentence("He said \"Stop!\" Then left."),
        "He said \"Stop!\""
    );
    assert_eq!(
        reader::first_sentence("Version 2.5 is out. Next."),
        "Version 2.5 is out."
    );
    assert_eq!(reader::first_sentence("no stop at all"), "no stop at all");
    assert_eq!(
        reader::first_sentence("A. Lincoln spoke at length today. Other."),
        "A. Lincoln spoke at length today."
    );
    let para = |text: &str| NewsBlock::Paragraph {
        spans: vec![NewsSpan::Text {
            text: text.to_owned(),
        }],
    };
    let heading = |text: &str| NewsBlock::Heading {
        level: 2,
        text: text.to_owned(),
    };
    let first = "The first paragraph opens with a sentence that is long enough. It continues.";
    let blocks = vec![
        para(first),
        heading("One"),
        para("After the first heading comes a fine sentence of enough length. Tail."),
        heading("Two"),
        para("Too short."),
        heading("Three"),
        para("After the third heading is not considered by the rules at all. Tail."),
    ];
    let summary = reader::summarize(None, &blocks);
    assert_eq!(
        summary,
        [
            "The first paragraph opens with a sentence that is long enough.",
            "After the first heading comes a fine sentence of enough length."
        ]
    );
    // A description that repeats the first sentence is deduplicated; a too-long one falls back to its first sentence.
    let described = reader::summarize(
        Some("The first paragraph opens with a sentence that is long enough."),
        &blocks,
    );
    assert_eq!(described.len(), 2);
    let long = format!(
        "{}. Another sentence follows it.",
        "word ".repeat(60).trim()
    );
    assert!(
        reader::summarize(Some(&long), &[]).is_empty(),
        "a 300-character first sentence is out of range"
    );
    assert!(reader::summarize(None, &[]).is_empty());
    assert_eq!(reader::read_minutes(0), 1);
    assert_eq!(reader::read_minutes(230), 1);
    assert_eq!(reader::read_minutes(231), 2);
    assert_eq!(reader::read_minutes(2300), 10);
}

// ---- state write --------------------------------------------------------------------------------

fn valid_news_state() -> NewsState {
    NewsState {
        version: 1,
        learning: true,
        topics: BTreeMap::from([("tech".to_owned(), NewsWeight { w: 0.45, at: NOW })]),
        outlets: BTreeMap::from([("bbc".to_owned(), NewsWeight { w: -0.3, at: NOW })]),
        followed: vec![NewsTopic::Tech],
        muted: vec![NewsTopic::Sports],
        hidden_outlets: vec!["npr".to_owned()],
        dismissed: vec![NewsDismissed {
            topic: NewsTopic::Space,
            at: NOW,
        }],
        read: vec![NewsReadEntry {
            id: "9f1c2a7b3d4e5f60".to_owned(),
            at: NOW,
        }],
        reader: NewsReaderPrefs {
            size: NewsTextSize::M,
            width: NewsLineWidth::Normal,
        },
        custom_outlets: Vec::new(),
    }
}

#[test]
fn the_wire_state_serializes_to_the_documented_section_shape_and_validates() {
    let value = serde_json::to_value(valid_news_state()).unwrap();
    let object = value.as_object().unwrap();
    for key in [
        "version",
        "learning",
        "topics",
        "outlets",
        "followed",
        "muted",
        "hiddenOutlets",
        "dismissed",
        "read",
        "reader",
        "customOutlets",
    ] {
        assert!(object.contains_key(key), "{key}");
    }
    assert_eq!(object.len(), 11);
    assert_eq!(
        value["reader"],
        serde_json::json!({ "size": "m", "width": "normal" })
    );
    assert_eq!(value["followed"], serde_json::json!(["tech"]));
    // The stored form round-trips through the wire type, so the renderer's payload and the section agree.
    let back: NewsState = serde_json::from_value(value).unwrap();
    assert_eq!(back, valid_news_state());
    assert!(serde_json::from_value::<NewsState>(
        serde_json::json!({ "version": 1, "extra": true })
    )
    .is_err());
}

#[test]
fn apply_news_state_writes_only_the_news_section_with_compare_and_swap() {
    let dir = std::env::temp_dir().join(format!(
        "jasonshell-news-apply-{}-{}",
        std::process::id(),
        now_ms()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let store = crate::ui_state::UiStateStore::new(dir.join("ui.json"));
    let value = serde_json::to_value(valid_news_state()).unwrap();
    assert_eq!(apply_news_state(&store, value.clone(), Some(0)).unwrap(), 1);
    let stale = apply_news_state(&store, value.clone(), Some(0)).unwrap_err();
    assert_eq!(stale.code, IpcErrorCode::Stale);
    let mut next = valid_news_state();
    next.learning = false;
    let next = serde_json::to_value(next).unwrap();
    assert_eq!(
        apply_news_state(&store, next, None).unwrap(),
        2,
        "overwrite retries a lost race"
    );
    let snapshot = store.snapshot().unwrap();
    assert_eq!(snapshot.news.revision, 2);
    assert_eq!(snapshot.weather.revision, 0);
    assert_eq!(snapshot.preferences.revision, 0);
    let mut bad = valid_news_state();
    bad.hidden_outlets = vec!["unknown-outlet".to_owned()];
    let rejected = apply_news_state(&store, serde_json::to_value(bad).unwrap(), None).unwrap_err();
    assert_eq!(rejected.code, IpcErrorCode::Invalid);
    assert_eq!(
        store.snapshot().unwrap().news.revision,
        2,
        "a rejected write changes nothing"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

// ---- glance payload -----------------------------------------------------------------------------

#[test]
fn the_worst_case_glance_payload_stays_inside_the_two_kib_topic_cap() {
    use crate::island_glance::{IslandGlance, IslandGlanceNews, IslandGlanceWeather};
    use crate::weather::{WeatherTab, WeatherUnits};
    let glance = IslandGlance {
        page: WeatherTab::News,
        units: WeatherUnits::Imperial,
        has_city: true,
        weather: Some(IslandGlanceWeather {
            city_name: "\u{1f600}".repeat(100),
            temp_c: -123.456789,
            weather_code: 99,
            is_day: true,
            fetched_at_ms: i64::MAX,
        }),
        news: Some(IslandGlanceNews {
            headline: "\u{1f600}".repeat(120),
            outlet: "\u{1f600}".repeat(40),
        }),
    };
    let size = serde_json::to_vec(&glance).unwrap().len();
    assert!(size < 2048, "{size} bytes");
    let json = serde_json::to_value(&glance).unwrap();
    assert!(json["news"]["headline"].is_string() && json["news"]["outlet"].is_string());
    let none = serde_json::to_value(IslandGlance {
        page: WeatherTab::Media,
        units: WeatherUnits::Auto,
        has_city: false,
        weather: None,
        news: None,
    })
    .unwrap();
    assert!(none["news"].is_null());
}

#[test]
fn the_news_page_is_a_weather_tab_value_on_the_wire() {
    use crate::weather::WeatherTab;
    assert_eq!(serde_json::to_value(WeatherTab::News).unwrap(), "news");
    assert_eq!(
        serde_json::from_value::<WeatherTab>(serde_json::json!("news")).unwrap(),
        WeatherTab::News
    );
    assert!(serde_json::from_value::<WeatherTab>(serde_json::json!("News")).is_err());
}

#[test]
fn without_a_cached_feed_the_glance_has_no_candidates() {
    clear_cache();
    assert!(glance_candidates().is_empty());
    clear_cache();
}

#[test]
fn an_all_failed_fetch_marks_the_built_feed_stale_and_keeps_the_mark_for_a_forced_retry() {
    let plan = sources(None);
    let url = outlet("bbc").feeds[0].url;
    let mut entries: HashMap<&'static str, SourceEntry> = HashMap::new();
    entries.insert(
        url,
        entry(
            vec![parsed("1111111111111111", "Kept story here", 1, "k")],
            NOW,
        ),
    );
    let mut cache = Cache {
        built: Some(build_feed(&plan, &entries, &[], None, NOW)),
        ..Cache::default()
    };
    assert!(!cache.built.as_ref().unwrap().feed.stale);
    assert!(mark_stale(&mut cache).unwrap().stale);
    // A forced Retry within the minute is served from the build (`decide`): it must still say stale.
    assert_eq!(decide(Some(true), 5_000, true, 5_000), Decision::Serve);
    assert!(cache.built.as_ref().unwrap().feed.stale);
    // With nothing built there is nothing to mark.
    assert!(mark_stale(&mut Cache::default()).is_none());
}

// ---- P3: real outlet layouts, embedded text and the reader ladder (plan 15) ---------------------------
//
// The fixtures in `news_fixtures/` are trimmed skeletons of the real pages fetched when P3 landed (BBC, NPR, Guardian,
// Ars Technica, The Verge, NASA, ESPN): the same containers, class names, share bars, ads and credits around invented
// text. They prove extraction per layout without copying anyone's story.

const FIX_BBC: &str = include_str!("news_fixtures/bbc.html");
const FIX_NPR: &str = include_str!("news_fixtures/npr.html");
const FIX_GUARDIAN: &str = include_str!("news_fixtures/guardian.html");
const FIX_ARS: &str = include_str!("news_fixtures/ars.html");
const FIX_VERGE_PAYWALL: &str = include_str!("news_fixtures/verge_paywall.html");
const FIX_VERGE_SHELL: &str = include_str!("news_fixtures/verge_shell.html");
const FIX_NASA: &str = include_str!("news_fixtures/nasa.html");
const FIX_ESPN: &str = include_str!("news_fixtures/espn.html");

fn span_string(spans: &[NewsSpan]) -> String {
    spans
        .iter()
        .map(|span| match span {
            NewsSpan::Text { text }
            | NewsSpan::Em { text }
            | NewsSpan::Strong { text }
            | NewsSpan::Link { text, .. } => text.as_str(),
        })
        .collect()
}

fn paragraphs_of(article: &NewsArticle) -> Vec<String> {
    article
        .blocks
        .iter()
        .filter_map(|block| match block {
            NewsBlock::Paragraph { spans } => Some(span_string(spans)),
            _ => None,
        })
        .collect()
}

fn images_of(article: &NewsArticle) -> Vec<Option<String>> {
    article
        .blocks
        .iter()
        .filter_map(|block| match block {
            NewsBlock::Image { caption, .. } => Some(caption.clone()),
            _ => None,
        })
        .collect()
}

fn page(outlet_id: &str, html: &str) -> NewsArticle {
    reader::extract(html, outlet(outlet_id), "Fallback title", NOW)
}

#[test]
fn every_outlet_has_extraction_on_and_its_real_hosts_allowed() {
    for outlet in outlets::OUTLETS {
        assert!(
            outlet.extract,
            "{} must have extract: true (plan 15)",
            outlet.id
        );
    }
    // Hosts seen on the real pages and feeds when P3 landed.
    for (id, url) in [
        (
            "bbc",
            "https://ichef.bbci.co.uk/ace/branded_news/1200/cpsprodpb/a/live/b.jpg",
        ),
        (
            "npr",
            "https://npr.brightspotcdn.com/dims3/default/strip/false/a.jpg",
        ),
        ("npr", "https://media.npr.org/assets/img/a.jpg"),
        ("guardian", "https://i.guim.co.uk/img/media/a/master/b.jpg"),
        (
            "ars",
            "https://cdn.arstechnica.net/wp-content/uploads/a.jpg",
        ),
        (
            "verge",
            "https://platform.theverge.com/wp-content/uploads/a.jpg",
        ),
        (
            "nasa",
            "https://assets.science.nasa.gov/dynamicimage/assets/a.jpg",
        ),
        ("nasa", "https://www.nasa.gov/wp-content/uploads/a.jpg"),
        (
            "espn",
            "https://a3.espncdn.com/combiner/i?img=%2Fphoto%2Fa.jpg",
        ),
        ("espn", "https://a.espncdn.com/i/a.png"),
    ] {
        assert!(
            validate_url(url, outlet(id).image_hosts).is_some(),
            "{id} image host for {url}"
        );
    }
    for (id, url) in [
        ("bbc", "https://www.bbc.co.uk/news/articles/c1"),
        ("bbc", "https://www.bbc.co.uk/sport/football/articles/c1"),
        ("npr", "https://www.npr.org/2026/12/09/1/story"),
        (
            "guardian",
            "https://www.theguardian.com/science/2026/dec/09/a",
        ),
        ("ars", "https://arstechnica.com/science/2026/12/a/"),
        ("verge", "https://www.theverge.com/games/1/a"),
        ("nasa", "https://science.nasa.gov/missions/a/"),
        ("nasa", "https://www.nasa.gov/news-release/a/"),
        ("espn", "https://www.espn.com/nfl/story/_/id/1/a"),
    ] {
        assert!(
            validate_url(url, outlet(id).article_hosts).is_some(),
            "{id} article host for {url}"
        );
    }
}

#[test]
fn bbc_layout_keeps_the_story_and_drops_byline_related_tags_and_credits() {
    let article = page("bbc", FIX_BBC);
    assert_eq!(article.status, NewsArticleStatus::Ok);
    assert!(!article.partial);
    assert_eq!(article.byline.as_deref(), Some("Ada Reporter"));
    assert_eq!(
        article.title,
        "Harbour tunnel plan approved after long debate"
    );
    assert!(
        article.hero_image_id.is_some(),
        "og:image on ichef.bbci.co.uk"
    );
    let paragraphs = paragraphs_of(&article);
    assert_eq!(paragraphs.len(), 4, "{paragraphs:?}");
    assert!(paragraphs[0].starts_with("Councillors have approved the harbour tunnel plan"));
    assert!(matches!(
        &article.blocks[0],
        NewsBlock::Paragraph { spans } if matches!(spans[0], NewsSpan::Strong { .. })
    ));
    assert!(article
        .blocks
        .iter()
        .any(|block| matches!(block, NewsBlock::Heading { level: 2, text } if text == "What happens next")));
    let json = texts(&article);
    for gone in [
        "Local democracy reporter",
        "Another story about trams",
        "Transport",
        "Lead image",
        "Copyright",
        "Related",
    ] {
        assert!(!json.contains(gone), "{gone} must be dropped: {json}");
    }
    // The inline link keeps its label and host, never its address.
    assert!(json.contains("\"host\":\"www.bbc.co.uk\"") && !json.contains("c0000"));
    assert!(article.read_minutes >= 1 && !article.summary.is_empty());
}

#[test]
fn a_leading_image_is_kept_without_a_hero_and_its_caption_loses_the_screen_reader_prefix() {
    let without_hero = FIX_BBC.replace(
        "<meta property=\"og:image\" content=\"https://ichef.bbci.co.uk/ace/branded_news/1200/cpsprodpb/aaaa/live/hero.jpg\">",
        "",
    );
    assert!(!without_hero.contains("og:image"));
    let article = page("bbc", &without_hero);
    assert!(article.hero_image_id.is_none());
    assert_eq!(
        images_of(&article),
        vec![Some(
            "Councillors voted after a long evening session".to_owned()
        )]
    );
    // With a hero the lede image duplicates it and is dropped.
    assert!(images_of(&page("bbc", FIX_BBC)).is_empty());
}

#[test]
fn npr_layout_drops_topic_byline_caption_promo_sidebar_and_anti_fraud_note() {
    let article = page("npr", FIX_NPR);
    assert_eq!(article.status, NewsArticleStatus::Ok);
    assert_eq!(article.byline.as_deref(), Some("Pat Brown"));
    let paragraphs = paragraphs_of(&article);
    assert_eq!(paragraphs.len(), 4, "{paragraphs:?}");
    assert!(paragraphs[0].starts_with("The House of Representatives passed legislation"));
    let json = texts(&article);
    for gone in [
        "Sign up for",
        "Sidebar text",
        "NPR does not offer",
        "hide caption",
        "Congress\"",
        "\"text\":\"By\"",
    ] {
        assert!(!json.contains(gone), "{gone} must be dropped: {json}");
    }
    assert!(article.hero_image_id.is_some());
}

#[test]
fn guardian_layout_is_free_drops_the_standfirst_duplicate_ads_and_most_viewed() {
    let article = page("guardian", FIX_GUARDIAN);
    // JSON-LD says isAccessibleForFree: true, so this is not a paywall.
    assert_eq!(article.status, NewsArticleStatus::Ok);
    assert_eq!(article.byline.as_deref(), Some("Nic Writer"));
    let paragraphs = paragraphs_of(&article);
    assert_eq!(paragraphs.len(), 4, "{paragraphs:?}");
    assert!(
        paragraphs[0].starts_with("A ten-tonne elephant"),
        "the standfirst equals the description and is shown once: {paragraphs:?}"
    );
    assert_eq!(
        images_of(&article),
        vec![Some("Excavated bones at the site".to_owned())]
    );
    let json = texts(&article);
    for gone in ["Advertisement slot", "Most viewed", "A most viewed link"] {
        assert!(!json.contains(gone), "{gone}: {json}");
    }
    assert!(paragraphs.iter().any(|text| text.starts_with('\u{201c}')));
}

#[test]
fn ars_layout_reads_nested_post_content_with_transcript_spans_and_skips_comments() {
    let article = page("ars", FIX_ARS);
    assert_eq!(article.status, NewsArticleStatus::Ok);
    assert_eq!(article.byline.as_deref(), Some("Stephen Writer"));
    let paragraphs = paragraphs_of(&article);
    assert_eq!(paragraphs.len(), 4, "{paragraphs:?}");
    assert_eq!(
        paragraphs[1],
        "\"Odyssey has been a wonderful mission,\" said the head of the exploration program."
    );
    assert_eq!(images_of(&article).len(), 1);
    let json = texts(&article);
    for gone in [
        "Comment text",
        "quote from the header",
        "separating the signal",
    ] {
        assert!(!json.contains(gone), "{gone}: {json}");
    }
    assert!(article.hero_image_id.is_some());
}

#[test]
fn verge_not_free_json_ld_is_ignored_and_the_full_body_extracts() {
    // The user's decision: only The Verge's JSON-LD isAccessibleForFree:false is not decisive.
    let article = page("verge", FIX_VERGE_PAYWALL);
    assert_eq!(article.status, NewsArticleStatus::Ok);
    let paragraphs = paragraphs_of(&article);
    assert_eq!(paragraphs.len(), 2, "{paragraphs:?}");
    assert!(paragraphs[0].starts_with("The developer behind the game"));
    assert!(texts(&article).contains("second paragraph"));
    assert!(
        article.hero_image_id.is_some(),
        "platform.theverge.com is an image host"
    );
}

#[test]
fn the_same_not_free_json_ld_on_another_outlet_still_gives_the_paywall_card() {
    let article = page("bbc", FIX_VERGE_PAYWALL);
    assert_eq!(article.status, NewsArticleStatus::Paywall);
    assert_eq!(paragraphs_of(&article).len(), 1);
    assert!(!texts(&article).contains("second paragraph"));
    for outlet in outlets::OUTLETS.iter().chain(outlets::REGION_OUTLETS) {
        assert_eq!(
            outlet.ignore_jsonld_paywall,
            outlet.id == "verge",
            "{}",
            outlet.id
        );
    }
}

#[test]
fn verge_keeps_its_own_selector_markers_and_http_403_paywall() {
    let walled = FIX_VERGE_PAYWALL.replace(
        "</body>",
        "<div class=\"piano-paywall\">Subscribe</div></body>",
    );
    // The flag skips only the JSON-LD check: a flagged outlet that also lists selector markers still gets the card.
    static FLAGGED: Outlet = Outlet {
        id: "flagged",
        name: "Flagged",
        feeds: &[],
        article_hosts: &["www.theverge.com"],
        image_hosts: &["platform.theverge.com"],
        icon_url: "https://www.theverge.com/favicon.ico",
        extract: true,
        paywall_markers: &[".piano-paywall"],
        ignore_jsonld_paywall: true,
    };
    let document = scraper::Html::parse_document(&walled);
    assert!(reader::is_paywalled(&document, &FLAGGED));
    let document = scraper::Html::parse_document(FIX_VERGE_PAYWALL);
    assert!(!reader::is_paywalled(&document, &FLAGGED));
    // HTTP 403 stays the paywall card for the Verge.
    let blocked = resolve_article(
        &story_ref(
            "verge",
            "Summary of the story from the feed.",
            None,
            Some(&paras(16)),
        ),
        PageResult::Paywall,
    )
    .unwrap();
    assert_eq!(blocked.status, NewsArticleStatus::Paywall);
    assert!(blocked.blocks.is_empty());
}

#[test]
fn verge_page_with_the_marker_and_only_a_teaser_falls_down_the_ladder() {
    let teaser = FIX_VERGE_PAYWALL.replace(
        "<p class=\"duet--article--dangerously-set-cms-markup\">A second paragraph that a paywall card must never include, because only the first paragraph may be shown, even when the whole page is present in the HTML we receive.</p>",
        "",
    );
    assert_eq!(
        page("verge", &teaser).status,
        NewsArticleStatus::Unsupported
    );
    let story = story_ref(
        "verge",
        "Summary of the story from the feed.",
        None,
        Some(&paras(16)),
    );
    let from_feed = resolve_article(&story, PageResult::Html(teaser.as_bytes().to_vec())).unwrap();
    assert_eq!(from_feed.status, NewsArticleStatus::Ok);
    assert!(texts(&from_feed).contains("Paragraph 0 of the story"));
    let no_content = story_ref("verge", "Summary of the story from the feed.", None, None);
    let summary =
        resolve_article(&no_content, PageResult::Html(teaser.as_bytes().to_vec())).unwrap();
    assert_ne!(summary.status, NewsArticleStatus::Paywall);
    assert!(summary.partial);
}

#[test]
fn a_page_with_no_dom_text_is_read_from_next_data_html_leaves() {
    let article = page("verge", FIX_VERGE_SHELL);
    assert_eq!(article.status, NewsArticleStatus::Ok);
    let paragraphs = paragraphs_of(&article);
    assert_eq!(paragraphs.len(), 3, "{paragraphs:?}");
    assert!(paragraphs[0].starts_with("The event started on time"));
    assert!(matches!(
        &article.blocks[0],
        NewsBlock::Paragraph { spans } if matches!(&spans[0], NewsSpan::Em { text } if text == "The event")
    ));
}

#[test]
fn nasa_layout_drops_read_time_credit_location_and_the_share_tail() {
    let article = page("nasa", FIX_NASA);
    assert_eq!(article.status, NewsArticleStatus::Ok);
    let paragraphs = paragraphs_of(&article);
    assert_eq!(paragraphs.len(), 5, "{paragraphs:?}");
    assert!(paragraphs[0].starts_with("NASA has selected a company"));
    let json = texts(&article);
    for gone in [
        "1 min read",
        "Press Writer",
        "NASA Headquarters",
        "Share on a social",
    ] {
        assert!(!json.contains(gone), "{gone}: {json}");
    }
    assert!(
        !article
            .blocks
            .iter()
            .any(|block| matches!(block, NewsBlock::Heading { .. })),
        "trailing Details and Share headings are dropped: {json}"
    );
    assert!(
        article.hero_image_id.is_some(),
        "assets.science.nasa.gov is an image host"
    );
}

#[test]
fn espn_layout_drops_the_author_box_and_related_and_reads_the_combiner_hero() {
    let article = page("espn", FIX_ESPN);
    assert_eq!(article.status, NewsArticleStatus::Ok);
    assert_eq!(article.byline.as_deref(), Some("Pat Hale"));
    let paragraphs = paragraphs_of(&article);
    assert_eq!(paragraphs.len(), 3, "{paragraphs:?}");
    assert!(!texts(&article).contains("Close College football reporter"));
    assert!(!texts(&article).contains("Related story placeholder"));
    assert!(
        article.hero_image_id.is_some(),
        "a3.espncdn.com is an image host"
    );
    // ESPN's own paywall marker still gives the card.
    let walled = FIX_ESPN.replace(
        "<footer>",
        "<div class=\"piano-paywall\">Subscribe</div><footer>",
    );
    assert_eq!(page("espn", &walled).status, NewsArticleStatus::Paywall);
}

fn long_text() -> String {
    [
        "The harbour authority confirmed on Monday that the new crossing would open to traffic in stages over the following year.",
        "Engineers said the first section had passed its load tests, and that the remaining sections would be tested during the winter months.",
        "Residents near the site will receive a schedule of closures by post, and a help line will stay open throughout the works.",
    ]
    .join("\n")
}

#[test]
fn json_ld_article_body_is_used_when_the_dom_has_no_story() {
    let ld = format!(
        "<script type=\"application/ld+json\">{}</script>",
        serde_json::json!({
            "@context": "https://schema.org",
            "@type": "NewsArticle",
            "articleBody": long_text(),
            "author": {"@type": "Person", "name": "LD Writer"},
            "datePublished": "2026-12-08T10:00:00Z",
            "image": {"@type": "ImageObject", "url": "https://www.nasa.gov/wp-content/uploads/a.jpg"}
        })
    );
    let html = format!("<html><head>{ld}</head><body><div id=\"app\"></div></body></html>");
    let article = page("nasa", &html);
    assert_eq!(article.status, NewsArticleStatus::Ok);
    assert_eq!(paragraphs_of(&article).len(), 3);
    assert_eq!(article.byline.as_deref(), Some("LD Writer"));
    assert!(
        article.hero_image_id.is_some(),
        "JSON-LD image is the last hero source"
    );
    assert_eq!(article.published_ms, Some(1_796_724_000_000));
}

#[test]
fn a_json_ld_body_without_line_breaks_is_cut_into_paragraphs_at_sentence_ends() {
    let blob = long_text().replace('\n', " ").repeat(3);
    let ld = format!(
        "<script type=\"application/ld+json\">{}</script>",
        serde_json::json!({"@type": "NewsArticle", "articleBody": blob})
    );
    let article = page(
        "nasa",
        &format!("<html><head>{ld}</head><body></body></html>"),
    );
    assert_eq!(article.status, NewsArticleStatus::Ok);
    let paragraphs = paragraphs_of(&article);
    assert!(paragraphs.len() >= 2, "{}", paragraphs.len());
    assert!(paragraphs.iter().all(|text| text.chars().count() <= 800));
    assert!(paragraphs.iter().all(|text| text.ends_with('.')));
}

#[test]
fn a_paywall_flag_wins_over_embedded_text_and_a_js_shell_without_text_is_unsupported() {
    let ld = format!(
        "<script type=\"application/ld+json\">{}</script>",
        serde_json::json!({"@type": "NewsArticle", "isAccessibleForFree": false, "articleBody": long_text()})
    );
    let walled = page(
        "nasa",
        &format!("<html><head>{ld}</head><body></body></html>"),
    );
    assert_eq!(walled.status, NewsArticleStatus::Paywall);
    assert!(walled.blocks.len() <= 1);
    let shell = page(
        "nasa",
        "<html><head><script>window.__DATA__={}</script></head><body><div id=\"root\"></div></body></html>",
    );
    assert_eq!(shell.status, NewsArticleStatus::Unsupported);
}

#[test]
fn boilerplate_lists_headings_and_hidden_nodes_are_not_story() {
    let body = format!(
        "<article>{}{}{}<ul><li><a href=\"https://www.nasa.gov/a\">First related link</a></li><li><a href=\"https://www.nasa.gov/b\">Second related link</a></li></ul>\
<ul><li>A plain item that stays in the story</li><li>Another plain item that also stays</li></ul>\
<p hidden>Hidden paragraph text that never shows in a reader at all, not even once.</p>\
<p>Read more: another story from the same outlet about something else</p>\
<h2>Related coverage</h2><p>Text after the related heading that must not be shown in the reader.</p></article>",
        paragraph("Alpha"),
        paragraph("Beta"),
        paragraph("Gamma")
    );
    let article = page("nasa", &article_page("", &body));
    let json = texts(&article);
    assert!(json.contains("Alpha") && json.contains("Gamma"));
    assert!(!json.contains("related link"));
    assert!(json.contains("A plain item"));
    for gone in [
        "Hidden paragraph",
        "Read more:",
        "after the related heading",
    ] {
        assert!(!json.contains(gone), "{gone}: {json}");
    }
}

#[test]
fn tracking_pixels_and_foreign_images_never_become_image_blocks() {
    let body = format!(
        "<article><img src=\"https://www.nasa.gov/wp-content/uploads/pixel.png\" alt=\"\"><img src=\"https://www.nasa.gov/wp-content/uploads/a.jpg\" width=\"1\" height=\"1\">\
<img src=\"https://tracker.example.test/a.jpg\" alt=\"x\"><figure><img src=\"data:image/gif;base64,AAAA\" srcset=\"https://www.nasa.gov/wp-content/uploads/real.jpg 480w\" alt=\"A real image\"></figure>{}{}{}</article>",
        paragraph("Alpha"),
        paragraph("Beta"),
        paragraph("Gamma")
    );
    let article = page("nasa", &article_page("", &body));
    assert_eq!(
        images_of(&article).len(),
        1,
        "only the srcset figure: {}",
        texts(&article)
    );
}

fn image_ids_of(article: &NewsArticle) -> Vec<String> {
    article
        .blocks
        .iter()
        .filter_map(|block| match block {
            NewsBlock::Image { image_id, .. } => Some(image_id.clone()),
            _ => None,
        })
        .collect()
}

fn one_image_page(img: &str) -> NewsArticle {
    let body = format!(
        "<article>{img}{}{}{}</article>",
        paragraph("Alpha"),
        paragraph("Beta"),
        paragraph("Gamma")
    );
    page("bbc", &article_page("", &body))
}

#[test]
fn srcset_picks_the_largest_valid_candidate_by_width_or_density() {
    let bbc = outlet("bbc");
    let big = image::register(bbc, "https://ichef.bbci.co.uk/img/big.jpg", false).unwrap();
    let by_width = one_image_page(
        "<img src=\"https://ichef.bbci.co.uk/img/tiny.jpg\" srcset=\"https://ichef.bbci.co.uk/img/small.jpg 320w, https://ichef.bbci.co.uk/img/big.jpg 1280w, https://ichef.bbci.co.uk/img/mid.jpg 640w\" alt=\"x\">",
    );
    assert_eq!(image_ids_of(&by_width), vec![big.clone()]);
    let by_density = one_image_page(
        "<img src=\"https://ichef.bbci.co.uk/img/tiny.jpg\" srcset=\"https://ichef.bbci.co.uk/img/small.jpg 1x, https://ichef.bbci.co.uk/img/big.jpg 2x\" alt=\"x\">",
    );
    assert_eq!(image_ids_of(&by_density), vec![big.clone()]);
    // The largest entry is off the outlet's hosts: the largest VALID one wins.
    let foreign_largest = one_image_page(
        "<img srcset=\"https://evil.example.com/huge.jpg 4000w, https://ichef.bbci.co.uk/img/big.jpg 1280w, https://ichef.bbci.co.uk/img/small.jpg 320w\" alt=\"x\">",
    );
    assert_eq!(image_ids_of(&foreign_largest), vec![big]);
    // No srcset: src.
    let plain = image::register(bbc, "https://ichef.bbci.co.uk/img/plain.jpg", false).unwrap();
    let only_src = one_image_page("<img src=\"https://ichef.bbci.co.uk/img/plain.jpg\" alt=\"x\">");
    assert_eq!(image_ids_of(&only_src), vec![plain]);
}

#[test]
fn srcset_prefers_the_largest_within_the_ceiling_and_handles_odd_descriptors() {
    let bbc = outlet("bbc");
    let id = |name: &str| {
        image::register(
            bbc,
            &format!("https://ichef.bbci.co.uk/img/{name}.jpg"),
            false,
        )
        .unwrap()
    };
    let pick = |set: &str| {
        image_ids_of(&one_image_page(&format!(
            "<img srcset=\"{set}\" alt=\"x\">"
        )))
    };
    let u = |name: &str| format!("https://ichef.bbci.co.uk/img/{name}.jpg");
    // 4000w loses to 1280w (ceiling 1600w).
    assert_eq!(
        pick(&format!(
            "{} 4000w, {} 1280w, {} 320w",
            u("huge"),
            u("big"),
            u("small")
        )),
        vec![id("big")]
    );
    // Only oversize entries: the smallest of them.
    assert_eq!(
        pick(&format!("{} 5000w, {} 3000w", u("huger"), u("huge"))),
        vec![id("huge")]
    );
    // Density: 3x is over the ceiling, 2x wins.
    assert_eq!(
        pick(&format!("{} 1x, {} 2x, {} 3x", u("a"), u("b"), u("c"))),
        vec![id("b")]
    );
    // Unreadable descriptors rank last; a missing descriptor is 1x; a trailing comma is harmless.
    assert_eq!(
        pick(&format!(
            "{} 100h, {} inf, {} NaN, {} 200w,",
            u("h"),
            u("i"),
            u("n"),
            u("w")
        )),
        vec![id("w")]
    );
    assert_eq!(
        pick(&format!("{} 100h, {},", u("h"), u("none"))),
        vec![id("none")]
    );
    // Equal ranks keep document order.
    assert_eq!(
        pick(&format!("{} 640w, {} 640w", u("first"), u("second"))),
        vec![id("first")]
    );
}

#[test]
fn http_and_mixed_case_urls_normalise_before_upgrade_and_feed_and_reader_share_one_id() {
    use image::upgrade_image_url as up;
    let bbc = outlet("bbc");
    let feed_id = image::register(bbc, "http://ichef.bbci.co.uk/news/240/a/b.jpg", false).unwrap();
    let mixed = image::register(bbc, "HTTPS://ICHEF.bbci.co.uk/news/240/a/b.jpg", false).unwrap();
    let upgraded =
        image::register(bbc, "https://ichef.bbci.co.uk/news/976/a/b.jpg", false).unwrap();
    assert_eq!(feed_id, upgraded);
    assert_eq!(mixed, upgraded);
    let reader_id = image_ids_of(&one_image_page(
        "<img src=\"https://ichef.bbci.co.uk/news/240/a/b.jpg\" alt=\"x\">",
    ));
    assert_eq!(reader_id, vec![upgraded]);
    // Query and fragment after the BBC size path survive.
    assert_eq!(
        up("https://ichef.bbci.co.uk/news/240/a/b.jpg?x=1#f"),
        "https://ichef.bbci.co.uk/news/976/a/b.jpg?x=1#f"
    );
    // Guardian: width as the last param, with a fragment.
    assert_eq!(
        up("https://i.guim.co.uk/img/a.jpg?quality=85&width=140#top"),
        "https://i.guim.co.uk/img/a.jpg?quality=85&width=1200#top"
    );
}

#[test]
fn a_failed_upgraded_image_falls_back_once_to_the_validated_original() {
    let bbc = outlet("bbc");
    let up = "https://ichef.bbci.co.uk/news/976/a.jpg";
    let orig = "https://ichef.bbci.co.uk/news/240/a.jpg";
    for error in [NewsError::NotFound, NewsError::BadResponse] {
        assert_eq!(
            image::fallback_url(up, orig, bbc, false, &error).as_deref(),
            Some(orig)
        );
    }
    for error in [
        NewsError::Offline,
        NewsError::Timeout,
        NewsError::ShuttingDown,
    ] {
        assert_eq!(image::fallback_url(up, orig, bbc, false, &error), None);
    }
    assert_eq!(
        image::fallback_url(orig, orig, bbc, false, &NewsError::NotFound),
        None,
        "no change, no retry"
    );
    assert_eq!(
        image::fallback_url(
            up,
            "https://evil.example.com/a.jpg",
            bbc,
            false,
            &NewsError::NotFound
        ),
        None,
        "the original is re-validated"
    );
}

#[test]
fn bbc_ichef_sizes_are_raised_to_976_and_nothing_else_changes() {
    use image::upgrade_image_url as up;
    assert_eq!(
        up("https://ichef.bbci.co.uk/news/240/cpsprodpb/a/b.jpg"),
        "https://ichef.bbci.co.uk/news/976/cpsprodpb/a/b.jpg"
    );
    assert_eq!(
        up("https://ichef.bbci.co.uk/ace/standard/240/cpsprodpb/a/b.jpg.webp"),
        "https://ichef.bbci.co.uk/ace/standard/976/cpsprodpb/a/b.jpg.webp"
    );
    assert_eq!(
        up("https://ichef.bbci.co.uk/ace/branded_news/320/cpsprodpb/a/b.jpg"),
        "https://ichef.bbci.co.uk/ace/branded_news/976/cpsprodpb/a/b.jpg"
    );
    for same in [
        "https://ichef.bbci.co.uk/news/976/cpsprodpb/a/b.jpg",
        "https://ichef.bbci.co.uk/ace/branded_news/1200/cpsprodpb/a/b.jpg",
        "https://ichef.bbci.co.uk/a.jpg",
        "https://news.bbcimg.co.uk/news/240/a.jpg",
        "https://example.com/news/240/a.jpg",
        "not a url",
        "",
    ] {
        assert_eq!(up(same), same);
    }
}

#[test]
fn guardian_unsigned_width_is_raised_to_1200_and_signed_urls_are_untouched() {
    use image::upgrade_image_url as up;
    assert_eq!(
        up("https://i.guim.co.uk/img/media/x/master/1.jpg?width=140&quality=85&fit=max"),
        "https://i.guim.co.uk/img/media/x/master/1.jpg?width=1200&quality=85&fit=max"
    );
    assert_eq!(
        up("https://i.guim.co.uk/img/a.jpg?width=620"),
        "https://i.guim.co.uk/img/a.jpg?width=1200"
    );
    for same in [
        "https://i.guim.co.uk/img/a.jpg?width=140&s=abc123",
        "https://i.guim.co.uk/img/a.jpg?s=abc&width=140",
        "https://i.guim.co.uk/img/a.jpg?width=1200",
        "https://i.guim.co.uk/img/a.jpg?width=2000",
        "https://i.guim.co.uk/img/a.jpg",
        "https://i.guim.co.uk/img/a.jpg?width=abc",
        "https://media.guim.co.uk/a.jpg?width=140",
        "https://other.example.com/a.jpg?width=140",
    ] {
        assert_eq!(up(same), same);
    }
}

#[test]
fn upgraded_urls_still_register_on_the_right_outlet_only() {
    let bbc = outlet("bbc");
    let small = image::register(bbc, "https://ichef.bbci.co.uk/news/240/a/b.jpg", false).unwrap();
    let large = image::register(bbc, "https://ichef.bbci.co.uk/news/976/a/b.jpg", false).unwrap();
    assert_eq!(small, large, "both resolve to the upgraded url");
    let guardian = outlet("guardian");
    assert!(image::register(guardian, "https://i.guim.co.uk/img/a.jpg?width=140", false).is_some());
    assert!(image::register(bbc, "https://i.guim.co.uk/img/a.jpg?width=140", false).is_none());
    assert!(image::register(bbc, "https://evil.example.com/news/240/a.jpg", false).is_none());
    assert!(
        image::register(bbc, "https://www.bbc.com/news/240/a.jpg", true).is_some(),
        "favicons are never rewritten but still validate"
    );
}

// ---- feed text -------------------------------------------------------------------------------------

#[test]
fn feed_items_keep_content_encoded_atom_content_and_markup_descriptions_but_not_plain_ones() {
    let body_html = "<![CDATA[<p>First paragraph of the story, long enough to count as text.</p><p>Second paragraph.</p>]]>";
    let feed = format!(
        "<?xml version=\"1.0\"?><rss version=\"2.0\" xmlns:content=\"http://purl.org/rss/1.0/modules/content/\"><channel>{}{}{}</channel></rss>",
        rss_item(
            "Encoded",
            "https://www.bbc.com/news/encoded",
            2,
            &format!("<description>Short</description><content:encoded>{body_html}</content:encoded>")
        ),
        rss_item(
            "Markup description",
            "https://www.bbc.com/news/markup",
            3,
            "<description>&lt;p&gt;One&lt;/p&gt;&lt;p&gt;Two&lt;/p&gt;</description>"
        ),
        rss_item(
            "Plain",
            "https://www.bbc.com/news/plain",
            4,
            "<description>Just a plain summary.</description>"
        ),
    );
    let stories = parse_feed(feed.as_bytes(), outlet("bbc"), NOW).unwrap();
    let by_title = |title: &str| stories.iter().find(|story| story.title == title).unwrap();
    let encoded = by_title("Encoded").content_html.as_deref().unwrap();
    assert!(encoded.contains("<p>First paragraph") && encoded.contains("Second paragraph."));
    assert!(by_title("Markup description")
        .content_html
        .as_deref()
        .unwrap()
        .contains("<p>One</p>"));
    assert_eq!(by_title("Plain").content_html, None);
    assert_eq!(by_title("Plain").summary, "Just a plain summary.");

    let atom = "<?xml version=\"1.0\"?><feed xmlns=\"http://www.w3.org/2005/Atom\"><entry><title>Atom story</title>\
<link rel=\"alternate\" type=\"text/html\" href=\"https://www.bbc.com/news/atom\"/><updated>2026-12-08T10:00:00Z</updated>\
<content type=\"html\">&lt;p&gt;Atom body paragraph one.&lt;/p&gt;&lt;p&gt;Atom body paragraph two.&lt;/p&gt;</content></entry></feed>";
    let stories = parse_feed(atom.as_bytes(), outlet("bbc"), NOW).unwrap();
    let content = stories[0].content_html.as_deref().unwrap();
    assert!(content.contains("<p>Atom body paragraph one.</p>"));
}

#[test]
fn feed_content_is_capped_at_64k_characters() {
    let big = format!("<p>{}</p>", "word ".repeat(40_000));
    let feed = format!(
        "<?xml version=\"1.0\"?><rss version=\"2.0\" xmlns:content=\"http://purl.org/rss/1.0/modules/content/\"><channel>{}</channel></rss>",
        rss_item(
            "Big",
            "https://www.bbc.com/news/big",
            1,
            &format!("<content:encoded><![CDATA[{big}]]></content:encoded>")
        )
    );
    let stories = parse_feed(feed.as_bytes(), outlet("bbc"), NOW).unwrap();
    assert!(stories[0].content_html.as_deref().unwrap().chars().count() <= 64 * 1024);
}

fn story_ref(
    outlet_id: &str,
    summary: &str,
    image: Option<&str>,
    content: Option<&str>,
) -> StoryRef {
    StoryRef {
        outlet: outlet(outlet_id),
        link: "https://www.bbc.com/news/x".to_owned(),
        title: "Harbour tunnel plan approved".to_owned(),
        published_ms: NOW - HOUR,
        summary: summary.to_owned(),
        image_url: image.map(str::to_owned),
        content_html: content.map(str::to_owned),
    }
}

fn paras(count: usize) -> String {
    (0..count)
        .map(|n| {
            format!(
                "<p>Paragraph {n} of the story carries enough words to be real text, and then a few more so that it counts well past the minimum.</p>"
            )
        })
        .collect()
}

#[test]
fn the_ladder_prefers_the_page_then_feed_text_then_the_summary() {
    // 1. Page extraction wins and is not partial.
    let page_ok = resolve_article(
        &story_ref(
            "nasa",
            "Summary of the story from the feed.",
            None,
            Some(&paras(12)),
        ),
        PageResult::Html(FIX_NASA.as_bytes().to_vec()),
    )
    .unwrap();
    assert_eq!(page_ok.status, NewsArticleStatus::Ok);
    assert!(!page_ok.partial);
    assert!(texts(&page_ok).contains("NASA has selected"));

    // 2. A page with no story falls to the feed text; a long item is complete.
    let thin_page = PageResult::Html(b"<html><body><div id=root></div></body></html>".to_vec());
    let long_feed = resolve_article(
        &story_ref(
            "bbc",
            "Summary of the story from the feed.",
            None,
            Some(&paras(16)),
        ),
        thin_page,
    )
    .unwrap();
    assert_eq!(long_feed.status, NewsArticleStatus::Ok);
    assert!(!long_feed.partial, "16 paragraphs is a whole article");
    assert_eq!(paragraphs_of(&long_feed).len(), 16);

    // 3. A short feed item, or one that says "read more", is partial but still the feed's text.
    let short = resolve_article(
        &story_ref("bbc", "Summary.", None, Some(&paras(3))),
        PageResult::Failed(NewsError::Offline),
    )
    .unwrap();
    assert!(short.partial && short.status == NewsArticleStatus::Ok);
    let marked = format!(
        "{}<p><a href=\"https://www.bbc.com/x\">Read full article</a></p>",
        paras(12)
    );
    let excerpt = resolve_article(
        &story_ref("bbc", "Summary.", None, Some(&marked)),
        PageResult::Skipped,
    )
    .unwrap();
    assert!(
        excerpt.partial,
        "an excerpt that links to the rest is partial"
    );
    assert!(!texts(&excerpt).contains("Read full article"));

    // 4. Only a summary: a one-paragraph reader page marked partial, status ok (never unsupported).
    let summary_only = resolve_article(
        &story_ref(
            "bbc",
            "Councillors voted seven to two to approve the harbour tunnel after a long debate.",
            Some("https://ichef.bbci.co.uk/news/976/a.jpg"),
            None,
        ),
        PageResult::Failed(NewsError::BadResponse),
    )
    .unwrap();
    assert_eq!(summary_only.status, NewsArticleStatus::Ok);
    assert!(summary_only.partial);
    assert_eq!(
        paragraphs_of(&summary_only),
        vec!["Councillors voted seven to two to approve the harbour tunnel after a long debate."]
    );
    assert!(summary_only.hero_image_id.is_some());
    assert_eq!(summary_only.title, "Harbour tunnel plan approved");
}

#[test]
fn unsupported_only_when_page_feed_text_and_summary_all_yield_nothing() {
    let nothing = story_ref("bbc", "", None, None);
    let unsupported = resolve_article(&nothing, PageResult::Skipped).unwrap();
    assert_eq!(unsupported.status, NewsArticleStatus::Unsupported);
    assert!(unsupported.blocks.is_empty() && !unsupported.partial);
    // A summary that only repeats the headline adds nothing.
    let echo = story_ref("bbc", "Harbour tunnel plan approved", None, None);
    assert_eq!(
        resolve_article(&echo, PageResult::Skipped).unwrap().status,
        NewsArticleStatus::Unsupported
    );
    // A non-story page with nothing in the feed either.
    let shell = PageResult::Html(b"<html><body><p>Hi</p></body></html>".to_vec());
    assert_eq!(
        resolve_article(&nothing, shell).unwrap().status,
        NewsArticleStatus::Unsupported
    );
    // A failed request with nothing in the feed stays a retryable error.
    assert_eq!(
        resolve_article(&nothing, PageResult::Failed(NewsError::Timeout)).err(),
        Some(NewsError::Timeout)
    );
    assert_eq!(
        resolve_article(&nothing, PageResult::Failed(NewsError::NotFound)).err(),
        Some(NewsError::NotFound)
    );
}

#[test]
fn a_paywall_is_final_and_the_extract_flag_keeps_only_the_summary_rung() {
    let rich = story_ref("bbc", "Summary of the story.", None, Some(&paras(12)));
    let walled = resolve_article(&rich, PageResult::Paywall).unwrap();
    assert_eq!(walled.status, NewsArticleStatus::Paywall);
    assert!(walled.blocks.is_empty() && !walled.partial);

    static HEADLINES_ONLY: Outlet = Outlet {
        id: "headlines",
        name: "Headlines only",
        feeds: &[],
        article_hosts: &["www.nasa.gov"],
        image_hosts: &["www.nasa.gov"],
        icon_url: "https://www.nasa.gov/favicon.ico",
        extract: false,
        paywall_markers: &[],
        ignore_jsonld_paywall: false,
    };
    let mut policy = story_ref(
        "bbc",
        "A summary the feed gave for this story.",
        None,
        Some(&paras(12)),
    );
    policy.outlet = &HEADLINES_ONLY;
    // Neither the page nor the feed's full text is used for an outlet with extract off.
    let article = resolve_article(&policy, PageResult::Html(FIX_NASA.as_bytes().to_vec())).unwrap();
    assert!(article.partial);
    assert_eq!(
        paragraphs_of(&article),
        vec!["A summary the feed gave for this story."]
    );
}

#[test]
fn feed_text_drops_tracking_pixels_credits_and_registers_the_feed_thumbnail_as_hero() {
    let markup = format!(
        "<img src=\"https://media.npr.org/include/images/tracking/npr-rss-pixel.png?story=x\"/>{}<p>(Image credit: Someone)</p>",
        paras(8)
    );
    let item = reader::FeedItem {
        outlet: outlet("npr"),
        title: "Story",
        published_ms: NOW,
        summary: "A summary.",
        image_url: Some("https://media.npr.org/assets/img/a.jpg"),
        content_html: Some(&markup),
    };
    let article = reader::from_feed(&item).expect("eight paragraphs");
    assert!(article.hero_image_id.is_some());
    assert!(images_of(&article).is_empty());
    assert!(!texts(&article).contains("Image credit"));
    assert_eq!(paragraphs_of(&article).len(), 8);
}

#[test]
fn loose_feed_text_without_paragraph_tags_becomes_paragraphs() {
    let markup = "<div>First run of loose text that is long enough to be a real paragraph on its own, honestly, and it keeps going for a good while so that the whole thing clears the minimum.<br><br><b>Bold lead</b> and then more words follow here so the run is long enough to keep, too, and it also needs a little more length than that.</div>";
    let item = reader::FeedItem {
        outlet: outlet("bbc"),
        title: "Story",
        published_ms: NOW,
        summary: "",
        image_url: None,
        content_html: Some(markup),
    };
    let article = reader::from_feed(&item).expect("loose text counts");
    assert!(texts(&article).contains("First run of loose text"));
    assert!(article.partial, "under 1500 characters is partial");
}

#[test]
fn page_status_codes_map_onto_the_ladder_inputs() {
    let fetched = |status: u16, kind: Option<&str>| {
        Ok(Fetched {
            status,
            body: b"<html></html>".to_vec(),
            content_type: kind.map(str::to_owned),
        })
    };
    assert!(matches!(
        page_result(fetched(200, Some("text/html; charset=utf-8"))),
        PageResult::Html(_)
    ));
    assert!(matches!(
        page_result(fetched(200, None)),
        PageResult::Html(_)
    ));
    assert!(matches!(
        page_result(fetched(200, Some("application/pdf"))),
        PageResult::Skipped
    ));
    for status in [401, 402, 403] {
        assert!(
            matches!(page_result(fetched(status, None)), PageResult::Paywall),
            "{status}"
        );
    }
    assert!(matches!(
        page_result(fetched(404, None)),
        PageResult::Failed(NewsError::NotFound)
    ));
    assert!(matches!(
        page_result(fetched(410, None)),
        PageResult::Failed(NewsError::NotFound)
    ));
    assert!(matches!(
        page_result(fetched(500, None)),
        PageResult::Failed(NewsError::BadResponse)
    ));
    assert!(matches!(
        page_result(Err(NewsError::Offline)),
        PageResult::Failed(NewsError::Offline)
    ));
}

#[test]
fn article_requests_send_browser_like_headers_with_the_fixed_user_agent() {
    let headers = page_headers();
    let accept = headers
        .get(reqwest::header::ACCEPT)
        .unwrap()
        .to_str()
        .unwrap();
    assert!(accept.starts_with("text/html,application/xhtml+xml"));
    assert!(accept.contains("*/*;q=0.8"));
    assert_eq!(
        headers
            .get(reqwest::header::ACCEPT_LANGUAGE)
            .unwrap()
            .to_str()
            .unwrap(),
        "en-US,en;q=0.9"
    );
    assert_eq!(headers.len(), 2, "no cookie, referer or identifier header");
    assert!(
        NEWS_USER_AGENT.starts_with("JasonShell/") && NEWS_USER_AGENT.ends_with("(island news)")
    );
    // Redirects stay on the same host over https (the page rule is the feed rule).
    assert!(redirect_allowed(
        0,
        Some("www.bbc.co.uk"),
        "https",
        Some("www.bbc.co.uk"),
        false
    ));
    assert!(!redirect_allowed(
        0,
        Some("www.bbc.co.uk"),
        "https",
        Some("bbc.com"),
        false
    ));
    assert!(!redirect_allowed(
        0,
        Some("www.bbc.co.uk"),
        "http",
        Some("www.bbc.co.uk"),
        false
    ));
}

#[test]
fn the_build_keeps_feed_text_summary_and_thumbnail_for_the_reader() {
    let region = None;
    let plan = sources(region);
    let url = outlet("bbc").feeds[0].url;
    let mut story = parsed(
        "aaaaaaaaaaaaaaaa",
        "Harbour tunnel plan approved",
        2,
        "tunnel",
    );
    story.summary = "The summary.".to_owned();
    story.image_url = Some("https://ichef.bbci.co.uk/news/976/a.jpg".to_owned());
    story.content_html = Some("<p>Body</p>".to_owned());
    let mut entries: HashMap<&'static str, SourceEntry> = HashMap::new();
    entries.insert(url, entry(vec![story], NOW));
    let built = build_feed(&plan, &entries, &[], region, NOW);
    let kept = built.refs.get("aaaaaaaaaaaaaaaa").expect("story ref");
    assert_eq!(kept.summary, "The summary.");
    assert_eq!(kept.content_html.as_deref(), Some("<p>Body</p>"));
    assert!(kept
        .image_url
        .as_deref()
        .is_some_and(|url| url.contains("ichef")));
}

#[test]
fn markup_inside_script_style_and_comments_does_not_count_as_nesting() {
    let escaped = "\"<div>x<\\/div>\",".repeat(600);
    let head = format!(
        "<script>var a = [{escaped}];</script><script type=\"application/json\">{{\"html\":\"<div>x</div>\"}}</script>\
         <style>/* <div><div> */</style><!-- {} -->",
        "<div>".repeat(700)
    );
    let body = format!(
        "<article>{}{}{}</article>",
        paragraph("Scripted one"),
        paragraph("Scripted two"),
        paragraph("Scripted three")
    );
    let article = reader::extract(&article_page(&head, &body), outlet("nasa"), "Fallback", NOW);
    assert_eq!(article.status, NewsArticleStatus::Ok);
    // Unescaped opens only inside a script, no closing tag: still not nesting.
    let unclosed = format!("<script>{}</script>", "<div>".repeat(2000));
    let article = reader::extract(
        &article_page(&unclosed, &body),
        outlet("nasa"),
        "Fallback",
        NOW,
    );
    assert_eq!(article.status, NewsArticleStatus::Ok);
    // Real nesting past the cap is still refused, also after a script.
    let deep = format!(
        "<html><body><script>1</script>{}{}",
        "<div>".repeat(600),
        body
    );
    assert_eq!(
        reader::extract(&deep, outlet("nasa"), "Fallback", NOW).status,
        NewsArticleStatus::Unsupported
    );
}

#[test]
fn hostile_pages_are_extracted_in_bounded_time_and_still_find_the_story() {
    let started = std::time::Instant::now();
    // 3 MB of nested containers (an O(nodes x depth) scan would take minutes), then a deep story at the bottom.
    let depth = 3 * 1024 * 1024 / 11;
    let mut deep = String::with_capacity(depth * 17 + 4096);
    deep.push_str("<html><body>");
    for _ in 0..depth {
        deep.push_str("<div>");
    }
    deep.push_str(&paragraph("Buried"));
    let deep_article = reader::extract(&deep, outlet("nasa"), "Fallback", NOW);
    // Flat but huge: many sibling containers, each with a short paragraph (more candidates than the cap).
    let mut wide = String::from("<html><body>");
    for _ in 0..40_000 {
        wide.push_str("<div><p>short</p></div>");
    }
    wide.push_str("<article>");
    for index in 0..4 {
        wide.push_str(&paragraph(&format!("Wide story {index}")));
    }
    wide.push_str("</article></body></html>");
    let wide_article = reader::extract(&wide, outlet("nasa"), "Fallback", NOW);
    // Never panics or overflows the stack, whatever the status; a normal page next to them still works.
    assert_eq!(
        deep_article.status,
        NewsArticleStatus::Unsupported,
        "a page nested thousands deep is not parsed"
    );
    // Nesting just under the cap still parses and finds its story.
    let mut modest = String::from("<html><body>");
    for _ in 0..300 {
        modest.push_str("<div>");
    }
    modest.push_str(&paragraph("Modest"));
    modest.push_str(&paragraph("Modest two"));
    modest.push_str(&paragraph("Modest three"));
    assert_eq!(
        reader::extract(&modest, outlet("nasa"), "Fallback", NOW).status,
        NewsArticleStatus::Ok
    );
    assert_eq!(
        wide_article.status,
        NewsArticleStatus::Ok,
        "an <article> is found past the container flood"
    );
    assert!(
        started.elapsed() < std::time::Duration::from_secs(20),
        "hostile pages took {:?}",
        started.elapsed()
    );
}
