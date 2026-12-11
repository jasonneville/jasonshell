//! Article extraction for the in-panel reader (plan 5.8, 15). Pure: takes page or feed text, returns typed blocks. The
//! output is never markup: paragraphs, headings, quotes, lists and images only, every image an opaque id, every link
//! reduced to its host. Scripts, styles, frames, forms, navigation, share bars, ads, related links, newsletter sign-ups
//! and comments are dropped. "In short" is extractive: sentences the article already contains.
//!
//! Three sources feed the reader ladder (see `news::resolve_article`): the article page (`extract`: the DOM, then the
//! JSON-LD `articleBody`, then JSON embedded in the page), the article text a feed item carries (`from_feed`), and the
//! feed summary alone (`from_summary`, always `partial`).

use super::feed::{clean_text, parse_time, validate_url};
use super::image;
use super::outlets::Outlet;
use super::{NewsArticle, NewsArticleStatus, NewsBlock, NewsSpan};
use scraper::{ElementRef, Html, Node, Selector};
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

pub(crate) const MAX_HTML_BYTES: usize = 3 * 1024 * 1024;
pub(crate) const MAX_BLOCKS: usize = 400;
pub(crate) const MAX_IMAGES: usize = 20;
pub(crate) const MAX_PARAGRAPH_CHARS: usize = 4000;
/// Paragraph text below this is not an article (a nav page, a JS shell, a consent wall): the next rung is tried.
pub(crate) const MIN_TEXT_CHARS: usize = 250;
/// A feed item shorter than this (or one that points at "read more") is shown as `partial`.
pub(crate) const FULL_TEXT_CHARS: usize = 1500;
const MIN_PARAGRAPHS: usize = 3;
const MIN_SUMMARY_FEED_CHARS: usize = 20;
const WORDS_PER_MINUTE: usize = 230;
const SUMMARY_MIN_CHARS: usize = 40;
const SUMMARY_MAX_CHARS: usize = 240;
const MAX_SUMMARY_SENTENCES: usize = 3;
const MAX_DEPTH: usize = 64;
const MAX_JSON_BYTES: usize = 2 * 1024 * 1024;
const MAX_JSON_STRINGS: usize = 1500;
const CHUNK_CHARS: usize = 600;

const SKIPPED_TAGS: &[&str] = &[
    "script", "style", "iframe", "form", "nav", "aside", "header", "footer", "button", "noscript",
    "svg", "template", "object", "embed", "input", "select", "textarea", "video", "audio",
    "canvas", "dialog", "menu", "head", "title", "meta", "link",
];

/// Substrings of a class, id or `data-component` that mark furniture around the story (ads, share bars, related links,
/// newsletter sign-ups, comments, recommendation widgets).
const NOISY_MARKERS: &[&str] = &[
    "advert",
    "sponsor",
    "promo",
    "newsletter",
    "signup",
    "sign-up",
    "subscribe",
    "share",
    "social",
    "comment",
    "related",
    "sidebar",
    "breadcrumb",
    "toolbar",
    "recirc",
    "outbrain",
    "taboola",
    "cookie",
    "consent",
    "more-from",
    "most-read",
    "mostread",
    "trending",
    "recommend",
    "see-also",
    "seealso",
    "ad-slot",
    "adslot",
    "links-block",
    "topic-list",
    "sibling-list",
    "tag-list",
    "anti-fraud",
];

/// Class tokens (the whole token) that mark an ad or tag strip; too short to match as a substring.
const NOISY_TOKENS: &[&str] = &["ad", "ads", "tags", "tag", "banner"];

/// A paragraph that starts like this and is short is furniture, not story.
const BOILERPLATE_STARTS: &[&str] = &[
    "sign up for",
    "sign up to",
    "subscribe to",
    "subscribe now",
    "follow us on",
    "follow npr",
    "read more",
    "read the full story",
    "read full article",
    "continue reading",
    "related:",
    "related coverage",
    "share this",
    "share on",
    "advertisement",
    "story continues",
    "get the latest",
    "download the",
    "join our",
    "listen to this",
    "(image credit",
    "image credit:",
    "photograph:",
    "lead image",
    "npr does not offer",
    "the post ",
    "comments",
    "© ",
    "copyright ",
];

/// A heading that starts like this, after at least three paragraphs, ends the story: what follows is furniture.
const TERMINAL_HEADINGS: &[&str] = &[
    "related",
    "more from",
    "more on",
    "you may also like",
    "you might also like",
    "recommended",
    "read next",
    "read more",
    "most read",
    "most viewed",
    "most popular",
    "trending",
    "comments",
    "share this",
    "sign up",
    "newsletter",
    "latest news",
    "top stories",
    "more stories",
    "around the web",
    "from our partners",
    "sponsored",
];

/// Phrases in a feed item that mean the text is an excerpt with a link to the rest.
const TRUNCATION_MARKERS: &[&str] = &[
    "read full article",
    "read the full story",
    "continue reading",
    "read more",
    "appeared first on",
    "[&#8230;]",
    "[…]",
    "[...]",
];

const TRACKING_IMAGE_MARKERS: &[&str] = &["pixel", "tracking", "beacon", "1x1", "spacer"];

const ABBREVIATIONS: &[&str] = &[
    "mr", "mrs", "ms", "dr", "st", "vs", "no", "inc", "ltd", "co", "jr", "sr", "prof", "gen",
    "sen", "rep", "u.s", "u.k", "e.g", "i.e", "etc",
];

fn selector(css: &str) -> Option<Selector> {
    Selector::parse(css).ok()
}

/// Whitespace collapsed, control characters dropped, at most `max_chars` characters. Plain text only: no tags or
/// entities are interpreted (the HTML parser already decoded them).
fn plain(text: &str, max_chars: usize) -> String {
    let mut out = String::new();
    let mut pending_space = false;
    let mut count = 0;
    for ch in text.chars() {
        if ch.is_whitespace() {
            pending_space = !out.is_empty();
            continue;
        }
        if ch.is_control() || matches!(ch, '\u{200b}' | '\u{feff}') {
            continue;
        }
        let needed = 1 + usize::from(pending_space);
        if count + needed > max_chars {
            break;
        }
        if pending_space {
            out.push(' ');
            pending_space = false;
        }
        out.push(ch);
        count += needed;
    }
    out
}

fn is_block_element(name: &str) -> bool {
    matches!(
        name,
        "p" | "div"
            | "li"
            | "ul"
            | "ol"
            | "br"
            | "tr"
            | "td"
            | "th"
            | "table"
            | "blockquote"
            | "figure"
            | "figcaption"
            | "section"
            | "article"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
    )
}

/// The text under `element`, skipping scripts, styles and the other dropped tags; block elements add a space.
fn push_text_of(element: ElementRef<'_>, out: &mut String, depth: usize, budget: usize) {
    if depth > MAX_DEPTH || out.chars().count() > budget {
        return;
    }
    for child in element.children() {
        match child.value() {
            Node::Text(text) => out.push_str(text),
            Node::Element(value) => {
                let name = value.name();
                if SKIPPED_TAGS.contains(&name) || is_hidden(value) {
                    continue;
                }
                let Some(inner) = ElementRef::wrap(child) else {
                    continue;
                };
                let block = is_block_element(name);
                if block {
                    out.push(' ');
                }
                push_text_of(inner, out, depth + 1, budget);
                if block {
                    out.push(' ');
                }
            }
            _ => {}
        }
    }
}

fn element_text(element: ElementRef<'_>, max_chars: usize) -> String {
    let mut raw = String::new();
    push_text_of(element, &mut raw, 0, max_chars * 2 + 64);
    plain(&raw, max_chars)
}

fn is_hidden(value: &scraper::node::Element) -> bool {
    value.attr("hidden").is_some() || value.attr("aria-hidden") == Some("true")
}

fn is_noisy(element: &ElementRef<'_>) -> bool {
    let value = element.value();
    if matches!(
        value.attr("role"),
        Some("complementary" | "navigation" | "banner")
    ) {
        return true;
    }
    let mut marks = String::new();
    for key in ["id", "data-component", "data-testid", "data-test-id"] {
        if let Some(text) = value.attr(key) {
            marks.push(' ');
            marks.push_str(text);
        }
    }
    for class in value.classes() {
        marks.push(' ');
        marks.push_str(class);
    }
    let marks = marks.to_ascii_lowercase();
    if NOISY_MARKERS.iter().any(|marker| marks.contains(marker)) {
        return true;
    }
    marks
        .split(|c: char| c.is_whitespace())
        .any(|token| NOISY_TOKENS.contains(&token))
}

/// A short line that is a call to action or a credit, not story.
fn is_boilerplate(text: &str) -> bool {
    let lower = text.trim().to_lowercase();
    let length = lower.chars().count();
    if lower.is_empty() {
        return true;
    }
    if length <= 240
        && BOILERPLATE_STARTS
            .iter()
            .any(|start| lower.starts_with(start))
    {
        return true;
    }
    // A photo caption the page repeats inside the story ("... hide caption", "... toggle caption").
    if length <= 400 && (lower.ends_with("hide caption") || lower.ends_with("toggle caption")) {
        return true;
    }
    length <= 200 && (lower.contains("newsletter") || lower.contains("all rights reserved"))
}

fn is_terminal_heading(text: &str) -> bool {
    let lower = text.trim().to_lowercase();
    lower == "share"
        || TERMINAL_HEADINGS
            .iter()
            .any(|start| lower.starts_with(start))
}

/// A figure caption without the "Image caption," lead-in some pages add for screen readers.
fn caption_text(text: &str) -> String {
    let lower = text.to_lowercase();
    for prefix in ["image caption,", "image caption:", "caption:"] {
        if lower.starts_with(prefix) {
            return text[prefix.len()..].trim().to_owned();
        }
    }
    text.to_owned()
}

/// Furniture the walk cannot see from one node: bylines, topic labels and read-time chips before the first real
/// paragraph, the standfirst the page also gives as its description, and credits or empty headings after the end.
fn tidy(
    mut blocks: Vec<NewsBlock>,
    keep_leading_images: bool,
    dek: Option<&str>,
) -> Vec<NewsBlock> {
    let long_paragraph = |block: &NewsBlock| matches!(block, NewsBlock::Paragraph { spans } if span_text(spans).chars().count() >= 60);
    if let Some(first) = blocks.iter().position(long_paragraph) {
        if (1..=8).contains(&first) {
            let mut at = 0;
            blocks.retain(|block| {
                let keep = at >= first
                    || (keep_leading_images && matches!(block, NewsBlock::Image { .. }));
                at += 1;
                keep
            });
        }
    }
    if let Some(dek) = dek.map(normalized).filter(|text| !text.is_empty()) {
        if let Some(index) = blocks
            .iter()
            .position(|block| matches!(block, NewsBlock::Paragraph { .. }))
        {
            if let NewsBlock::Paragraph { spans } = &blocks[index] {
                let first = normalized(&span_text(spans));
                if !first.is_empty() && (first == dek || dek.starts_with(&first)) {
                    blocks.remove(index);
                }
            }
        }
    }
    while let Some(last) = blocks.last() {
        let credit = match last {
            NewsBlock::Heading { .. } => true,
            NewsBlock::Paragraph { spans } => {
                span_text(spans).chars().count() <= 160
                    && spans.iter().all(|span| matches!(span, NewsSpan::Em { .. }))
            }
            _ => false,
        };
        if !credit {
            break;
        }
        blocks.pop();
    }
    blocks
}

// ---- spans ----------------------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq)]
enum Style {
    Plain,
    Em,
    Strong,
}

#[derive(Default)]
struct Spans {
    spans: Vec<NewsSpan>,
    chars: usize,
    last_space: bool,
}

impl Spans {
    fn push_text(&mut self, text: &str, style: Style) {
        let mut chunk = String::new();
        for ch in text.chars() {
            if self.chars >= MAX_PARAGRAPH_CHARS {
                break;
            }
            if ch.is_whitespace() {
                if !self.last_space && self.chars > 0 {
                    chunk.push(' ');
                    self.chars += 1;
                    self.last_space = true;
                }
                continue;
            }
            if ch.is_control() || matches!(ch, '\u{200b}' | '\u{feff}') {
                continue;
            }
            chunk.push(ch);
            self.chars += 1;
            self.last_space = false;
        }
        if !chunk.is_empty() {
            self.push_span(chunk, style);
        }
    }

    fn push_span(&mut self, text: String, style: Style) {
        match (self.spans.last_mut(), style) {
            (Some(NewsSpan::Text { text: last }), Style::Plain)
            | (Some(NewsSpan::Em { text: last }), Style::Em)
            | (Some(NewsSpan::Strong { text: last }), Style::Strong) => last.push_str(&text),
            _ => self.spans.push(match style {
                Style::Plain => NewsSpan::Text { text },
                Style::Em => NewsSpan::Em { text },
                Style::Strong => NewsSpan::Strong { text },
            }),
        }
    }

    fn finish(mut self) -> Option<Vec<NewsSpan>> {
        // Trim the leading and trailing space the collapse left at the edges.
        if let Some(NewsSpan::Text { text } | NewsSpan::Em { text } | NewsSpan::Strong { text }) =
            self.spans.last_mut()
        {
            if text.ends_with(' ') {
                text.pop();
            }
        }
        self.spans.retain(|span| match span {
            NewsSpan::Text { text } | NewsSpan::Em { text } | NewsSpan::Strong { text } => {
                !text.is_empty()
            }
            NewsSpan::Link { text, .. } => !text.is_empty(),
        });
        (!self.spans.is_empty()).then_some(self.spans)
    }
}

fn collect_inline(element: ElementRef<'_>, style: Style, spans: &mut Spans, depth: usize) {
    if depth > MAX_DEPTH {
        return;
    }
    for child in element.children() {
        match child.value() {
            Node::Text(text) => spans.push_text(text, style),
            Node::Element(_) => {
                if let Some(inner) = ElementRef::wrap(child) {
                    inline_element(inner, style, spans, depth + 1);
                }
            }
            _ => {}
        }
    }
}

fn inline_element(inner: ElementRef<'_>, style: Style, spans: &mut Spans, depth: usize) {
    let value = inner.value();
    let name = value.name();
    if SKIPPED_TAGS.contains(&name) || name == "img" || is_hidden(value) {
        return;
    }
    match name {
        "br" => spans.push_text(" ", style),
        "em" | "i" => collect_inline(inner, Style::Em, spans, depth),
        "strong" | "b" => collect_inline(inner, Style::Strong, spans, depth),
        "a" => {
            let label = element_text(inner, 300);
            let host = value.attr("href").and_then(validate_any_https_host);
            match host {
                Some(host) if !label.is_empty() => {
                    spans.chars += label.chars().count();
                    spans.spans.push(NewsSpan::Link { text: label, host });
                    spans.last_space = false;
                }
                _ => collect_inline(inner, style, spans, depth),
            }
        }
        _ => collect_inline(inner, style, spans, depth),
    }
}

/// Elements that sit inside a line of text (used only for loose feed text, which has no `<p>` wrappers).
fn is_inline_name(name: &str) -> bool {
    matches!(
        name,
        "a" | "em"
            | "i"
            | "strong"
            | "b"
            | "u"
            | "span"
            | "small"
            | "sup"
            | "sub"
            | "abbr"
            | "cite"
            | "time"
            | "mark"
            | "code"
            | "font"
            | "br"
    )
}

/// The host of an absolute `https://` link, for display only (the URL itself is never kept).
fn validate_any_https_host(href: &str) -> Option<String> {
    let href = href.trim();
    href.get(..8)
        .filter(|head| head.eq_ignore_ascii_case("https://"))?;
    let authority = href[8..].split(['/', '?', '#']).next()?;
    let host = authority.split(':').next()?;
    (!host.is_empty()
        && !authority.contains('@')
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.')))
    .then(|| host.to_ascii_lowercase())
}

fn span_text(spans: &[NewsSpan]) -> String {
    let mut out = String::new();
    for span in spans {
        match span {
            NewsSpan::Text { text }
            | NewsSpan::Em { text }
            | NewsSpan::Strong { text }
            | NewsSpan::Link { text, .. } => out.push_str(text),
        }
    }
    out
}

// ---- blocks ---------------------------------------------------------------------------------------------

struct Collector {
    outlet: &'static Outlet,
    blocks: Vec<NewsBlock>,
    images: usize,
    seen_images: HashSet<String>,
    /// Feed text without `<p>` wrappers: runs of inline content between block elements become paragraphs.
    loose: bool,
    /// A terminal heading was reached: nothing after it is story.
    stopped: bool,
}

/// Widest `srcset` width worth fetching (the image proxy rejects over 4096 px or 3 MiB), and the density equivalent.
const SRCSET_CEILING_WIDTH: f64 = 1600.0;
const SRCSET_CEILING_DENSITY: f64 = 2.0;

/// The URLs of a `srcset` value in preference order: the largest entry at or under the ceiling first, then smaller ones,
/// and any over-ceiling entries last, smallest first (so an only-oversize set still yields its least oversize image).
/// A width (`640w`) or density (`2x`) descriptor ranks an entry; none means `1x`; an unreadable one ranks last.
/// Equal ranks keep document order.
fn srcset_urls(value: &str) -> Vec<&str> {
    let mut within: Vec<(&str, f64)> = Vec::new();
    let mut over: Vec<(&str, f64)> = Vec::new();
    for entry in value.split(',') {
        let mut parts = entry.split_whitespace();
        let Some(url) = parts.next() else { continue };
        let (rank, ceiling) = match parts.next() {
            None => (1.0, SRCSET_CEILING_DENSITY),
            Some(descriptor) => {
                let ceiling = if descriptor.ends_with('w') {
                    SRCSET_CEILING_WIDTH
                } else {
                    SRCSET_CEILING_DENSITY
                };
                let rank = descriptor
                    .strip_suffix(['w', 'x'])
                    .and_then(|number| number.parse::<f64>().ok())
                    .filter(|number| number.is_finite())
                    .map_or(0.0, |number| number.max(0.0));
                (rank, ceiling)
            }
        };
        if rank <= ceiling {
            within.push((url, rank));
        } else {
            over.push((url, rank));
        }
    }
    within.sort_by(|a, b| b.1.total_cmp(&a.1));
    over.sort_by(|a, b| a.1.total_cmp(&b.1));
    within.into_iter().chain(over).map(|(url, _)| url).collect()
}

impl Collector {
    fn new(outlet: &'static Outlet, loose: bool) -> Self {
        Self {
            outlet,
            blocks: Vec::new(),
            images: 0,
            seen_images: HashSet::new(),
            loose,
            stopped: false,
        }
    }

    fn full(&self) -> bool {
        self.stopped || self.blocks.len() >= MAX_BLOCKS
    }

    fn paragraphs(&self) -> usize {
        self.blocks
            .iter()
            .filter(|block| matches!(block, NewsBlock::Paragraph { .. }))
            .count()
    }

    fn push_paragraph(&mut self, spans: Vec<NewsSpan>) {
        if !is_boilerplate(&span_text(&spans)) {
            self.blocks.push(NewsBlock::Paragraph { spans });
        }
    }

    fn add_image(&mut self, element: ElementRef<'_>, caption: Option<String>) {
        if self.images >= MAX_IMAGES || self.full() {
            return;
        }
        let img = if element.value().name() == "img" {
            Some(element)
        } else {
            selector("img").and_then(|img| element.select(&img).next())
        };
        let Some(img) = img else { return };
        let value = img.value();
        let tiny = |key: &str| {
            value
                .attr(key)
                .and_then(|text| text.trim().trim_end_matches("px").parse::<u32>().ok())
                .is_some_and(|size| size <= 2)
        };
        if tiny("width") || tiny("height") {
            return;
        }
        // Largest srcset entry first (each set ranked on its own), then the plain `src` forms as the fallback.
        let mut candidates: Vec<&str> = Vec::new();
        for key in ["srcset", "data-srcset"] {
            if let Some(set) = value.attr(key) {
                candidates.extend(srcset_urls(set));
            }
        }
        if let Some(source) = selector("source") {
            for source in element.select(&source) {
                if let Some(set) = source.value().attr("srcset") {
                    candidates.extend(srcset_urls(set));
                }
            }
        }
        for key in ["src", "data-src", "data-lazy-src"] {
            candidates.extend(value.attr(key));
        }
        let valid = candidates
            .into_iter()
            .find_map(|url| validate_url(url, self.outlet.image_hosts));
        let Some(valid) = valid else { return };
        let lower = valid.link.to_ascii_lowercase();
        if TRACKING_IMAGE_MARKERS
            .iter()
            .any(|marker| lower.contains(marker))
            || !self.seen_images.insert(valid.canonical.clone())
        {
            return;
        }
        let Some(image_id) = image::register(self.outlet, &valid.link, false) else {
            return;
        };
        self.images += 1;
        self.blocks.push(NewsBlock::Image {
            image_id,
            alt: plain(value.attr("alt").unwrap_or(""), 300),
            caption: caption.filter(|text| !text.is_empty()),
        });
    }

    /// Flushes the inline run gathered by loose mode into a paragraph.
    fn flush(&mut self, run: &mut Spans) {
        let spans = std::mem::take(run);
        if let Some(spans) = spans.finish() {
            self.push_paragraph(spans);
        }
    }

    fn walk(&mut self, element: ElementRef<'_>, depth: usize) {
        if depth > MAX_DEPTH {
            return;
        }
        let mut run = Spans::default();
        for child in element.children() {
            if self.full() {
                return;
            }
            if self.loose {
                if let Node::Text(text) = child.value() {
                    run.push_text(text, Style::Plain);
                    continue;
                }
            }
            let Some(inner) = ElementRef::wrap(child) else {
                continue;
            };
            let name = inner.value().name();
            if SKIPPED_TAGS.contains(&name) || is_hidden(inner.value()) || is_noisy(&inner) {
                continue;
            }
            if self.loose && is_inline_name(name) {
                inline_element(inner, Style::Plain, &mut run, depth + 1);
                continue;
            }
            self.flush(&mut run);
            match name {
                "p" => {
                    let mut spans = Spans::default();
                    collect_inline(inner, Style::Plain, &mut spans, depth + 1);
                    if let Some(spans) = spans.finish() {
                        self.push_paragraph(spans);
                    }
                }
                "h2" | "h3" | "h4" | "h5" | "h6" => {
                    let text = element_text(inner, 200);
                    if text.is_empty() {
                        continue;
                    }
                    if self.paragraphs() >= MIN_PARAGRAPHS && is_terminal_heading(&text) {
                        self.stopped = true;
                        return;
                    }
                    if !is_terminal_heading(&text) {
                        self.blocks.push(NewsBlock::Heading {
                            level: if name == "h2" { 2 } else { 3 },
                            text,
                        });
                    }
                }
                "blockquote" => {
                    let text = element_text(inner, 1200);
                    if !text.is_empty() && !is_boilerplate(&text) {
                        self.blocks.push(NewsBlock::Quote { text });
                    }
                }
                "ul" | "ol" => self.add_list(inner, name == "ol"),
                "figure" => {
                    let caption = selector("figcaption")
                        .and_then(|css| inner.select(&css).next())
                        .map(|caption| caption_text(&element_text(caption, 300)));
                    self.add_image(inner, caption);
                }
                "img" => self.add_image(inner, None),
                _ => self.walk(inner, depth + 1),
            }
        }
        self.flush(&mut run);
    }

    fn add_list(&mut self, list: ElementRef<'_>, ordered: bool) {
        let links = selector("a");
        let mut linked = 0_usize;
        let mut items: Vec<String> = Vec::new();
        for item in list
            .children()
            .filter_map(ElementRef::wrap)
            .filter(|item| item.value().name() == "li")
            .take(60)
        {
            let text = element_text(item, 600);
            if text.is_empty() {
                continue;
            }
            let link_chars: usize = links.as_ref().map_or(0, |css| {
                item.select(css)
                    .map(|link| element_text(link, 600).chars().count())
                    .sum()
            });
            if link_chars * 10 >= text.chars().count() * 8 {
                linked += 1;
            }
            items.push(text);
        }
        // A list made of links is navigation or "related" furniture, not story.
        if items.is_empty()
            || linked * 10 >= items.len() * 7
            || items.iter().all(|i| is_boilerplate(i))
        {
            return;
        }
        self.blocks.push(NewsBlock::List { ordered, items });
    }
}

// ---- finding the story -------------------------------------------------------------------------------

fn paragraph_stats(element: ElementRef<'_>) -> (usize, usize, usize) {
    let (Some(paragraphs), Some(links)) = (selector("p"), selector("a")) else {
        return (0, 0, 0);
    };
    let mut count = 0;
    let mut text = 0;
    for paragraph in element.select(&paragraphs) {
        let length = element_text(paragraph, MAX_PARAGRAPH_CHARS).chars().count();
        if length >= 40 {
            count += 1;
            text += length;
        }
    }
    let link_text: usize = element
        .select(&links)
        .map(|link| element_text(link, 300).chars().count())
        .sum();
    (count, text, link_text)
}

fn qualifies(count: usize, text: usize) -> bool {
    count >= MIN_PARAGRAPHS || (count >= 1 && text >= MIN_TEXT_CHARS)
}

/// Markup nested deeper than this is not parsed at all (the HTML parser itself is quadratic in nesting depth).
const MAX_PARSE_DEPTH: usize = 512;

/// A cheap, linear pre-scan of the nesting depth: open tags minus close tags, ignoring void elements, self-closing tags
/// and the elements HTML allows to stay open (`p`, `li`, `td` ...). Over-counts nothing a real page needs.
fn too_deep(markup: &str) -> bool {
    const VOID: &[&str] = &[
        "br", "img", "meta", "link", "input", "hr", "source", "wbr", "area", "base", "col",
        "embed", "param", "track", "p", "li", "dt", "dd", "tr", "td", "th", "option", "tbody",
        "thead", "tfoot", "colgroup", "html", "body", "head",
    ];
    let bytes = markup.as_bytes();
    let mut depth = 0_usize;
    let mut index = 0;
    while let Some(offset) = bytes[index..].iter().position(|byte| *byte == b'<') {
        index += offset + 1;
        // A comment is skipped whole: tags inside it are not elements.
        if bytes[index..].starts_with(b"!--") {
            index = find_ci(bytes, index + 3, b"-->").map_or(bytes.len(), |at| at + 3);
            continue;
        }
        let closing = bytes.get(index) == Some(&b'/');
        let start = index + usize::from(closing);
        let end = bytes[start.min(bytes.len())..]
            .iter()
            .position(|byte| !byte.is_ascii_alphanumeric())
            .map_or(bytes.len(), |length| start + length);
        if end == start || !bytes[start].is_ascii_alphabetic() {
            continue;
        }
        let name = markup[start..end].to_ascii_lowercase();
        if VOID.contains(&name.as_str()) {
            continue;
        }
        // The text of `<script>` and `<style>` is raw text, never markup (escaped HTML in a JSON string is common there):
        // skip to the closing tag and count neither it nor anything inside.
        if name == "script" || name == "style" {
            if !closing {
                let mut terminator = b"</".to_vec();
                terminator.extend_from_slice(name.as_bytes());
                index = find_ci(bytes, end, &terminator).unwrap_or(bytes.len());
            }
            continue;
        }
        if closing {
            depth = depth.saturating_sub(1);
        } else {
            let self_closing = bytes[end..]
                .iter()
                .take(256)
                .take_while(|byte| **byte != b'>')
                .last()
                == Some(&b'/');
            if !self_closing {
                depth += 1;
                if depth > MAX_PARSE_DEPTH {
                    return true;
                }
            }
        }
    }
    false
}

/// The index of the first ASCII-case-insensitive occurrence of `needle` in `bytes[from..]`.
fn find_ci(bytes: &[u8], from: usize, needle: &[u8]) -> Option<usize> {
    let tail = bytes.get(from..)?;
    tail.windows(needle.len())
        .position(|window| window.eq_ignore_ascii_case(needle))
        .map(|at| from + at)
}

/// At most this many candidate containers are scored per page (a hostile page can hold hundreds of thousands).
const MAX_CANDIDATES: usize = 2000;
/// A container nested deeper than this is never a candidate (the walk itself stops at `MAX_DEPTH`).
const MAX_CANDIDATE_DEPTH: usize = 256;
/// The story-finding step gives up after this long; the reader then falls through to the JSON and feed rungs.
const CONTENT_BUDGET: Duration = Duration::from_millis(1500);

/// `(paragraphs of 40+ characters, their text characters, link text characters)` under an element.
type Stats = (usize, usize, usize);

/// A stable key for an element of one parsed document: the address of its node (the tree is never mutated).
fn node_key(element: ElementRef<'_>) -> usize {
    std::ptr::from_ref(element.value()) as usize
}

fn add_stats(into: &mut Stats, other: Stats) {
    into.0 += other.0;
    into.1 += other.1;
    into.2 += other.2;
}

/// The stats of every element's descendants in ONE bottom-up pass (O(nodes), no recursion, so no depth limit is needed
/// for the stack). Elements nested deeper than `MAX_CANDIDATE_DEPTH` get no entry. `None` once `deadline` passes.
fn subtree_stats(document: &Html, deadline: Instant) -> Option<HashMap<usize, Stats>> {
    let root = document.tree.root();
    let mut table = HashMap::new();
    let mut open: Vec<Stats> = vec![(0, 0, 0)];
    let mut node = root;
    let mut entering = true;
    let mut steps = 0_usize;
    loop {
        steps += 1;
        if steps % 2048 == 0 && Instant::now() >= deadline {
            return None;
        }
        if entering {
            if let Some(child) = node.first_child() {
                open.push((0, 0, 0));
                node = child;
                continue;
            }
        }
        let below = open.pop().unwrap_or_default();
        let mut own: Stats = below;
        if let Some(element) = ElementRef::wrap(node) {
            if open.len() <= MAX_CANDIDATE_DEPTH {
                table.insert(node_key(element), below);
            }
            match element.value().name() {
                "p" => {
                    let length = element_text(element, MAX_PARAGRAPH_CHARS).chars().count();
                    if length >= 40 {
                        own.0 += 1;
                        own.1 += length;
                    }
                }
                "a" => own.2 += element_text(element, 300).chars().count(),
                _ => {}
            }
        }
        if let Some(parent) = open.last_mut() {
            add_stats(parent, own);
        }
        if std::ptr::eq(node.value(), root.value()) {
            return Some(table);
        }
        if let Some(sibling) = node.next_sibling() {
            open.push((0, 0, 0));
            node = sibling;
            entering = true;
        } else {
            node = node.parent()?;
            entering = false;
        }
    }
}

fn cached_selector(
    cell: &'static OnceLock<Option<Selector>>,
    css: &str,
) -> Option<&'static Selector> {
    cell.get_or_init(|| selector(css)).as_ref()
}

/// The element holding the story: the best `<article>`, `[itemprop=articleBody]` or a known body container, else the
/// container with the best text density (paragraph text minus twice the link text). Bounded: one pass over the page, at
/// most `MAX_CANDIDATES` candidates per group, and `None` when `CONTENT_BUDGET` runs out.
fn content_root(document: &Html) -> Option<ElementRef<'_>> {
    static GROUPS: [(&OnceLock<Option<Selector>>, &str); 4] = [
        (&GROUP_ARTICLE, "article"),
        (&GROUP_BODY_PROP, "[itemprop=articleBody]"),
        (&GROUP_KNOWN, "#storytext, #story-body, [data-article-body], [class*=\"article-body\"], [class*=\"articleBody\"], [class*=\"story-body\"], [class*=\"post-content\"], [class*=\"entry-content\"], [class*=\"article-content\"]"),
        (&GROUP_MAIN, "main, [role=main]"),
    ];
    static GROUP_ARTICLE: OnceLock<Option<Selector>> = OnceLock::new();
    static GROUP_BODY_PROP: OnceLock<Option<Selector>> = OnceLock::new();
    static GROUP_KNOWN: OnceLock<Option<Selector>> = OnceLock::new();
    static GROUP_MAIN: OnceLock<Option<Selector>> = OnceLock::new();
    static CONTAINERS: OnceLock<Option<Selector>> = OnceLock::new();
    let deadline = Instant::now() + CONTENT_BUDGET;
    let stats = subtree_stats(document, deadline)?;
    let of =
        |element: &ElementRef<'_>| stats.get(&node_key(*element)).copied().unwrap_or((0, 0, 0));
    for (cell, css) in GROUPS {
        let Some(css) = cached_selector(cell, css) else {
            continue;
        };
        let best = document
            .select(css)
            .take(MAX_CANDIDATES)
            .map(|element| (element, of(&element)))
            .filter(|(_, (count, text, _))| qualifies(*count, *text))
            .max_by_key(|(_, (_, text, _))| *text);
        if let Some((element, _)) = best {
            return Some(element);
        }
        if Instant::now() >= deadline {
            return None;
        }
    }
    // Text density: the container with the most paragraph text net of link text.
    let containers = cached_selector(&CONTAINERS, "div, section, body")?;
    let mut best: Option<(ElementRef<'_>, i64)> = None;
    for element in document.select(containers).take(MAX_CANDIDATES) {
        if is_noisy(&element) {
            continue;
        }
        let (count, text, links) = of(&element);
        if !qualifies(count, text) {
            continue;
        }
        let score = text as i64 - 2 * links as i64;
        if best.is_none_or(|(_, top)| score >= top) {
            best = Some((element, score));
        }
    }
    best.map(|(element, _)| element)
}

fn dom_blocks(document: &Html, outlet: &'static Outlet) -> Vec<NewsBlock> {
    let mut collector = Collector::new(outlet, false);
    if let Some(root) = content_root(document) {
        collector.walk(root, 0);
    }
    collector.blocks
}

// ---- embedded text (JSON-LD, __NEXT_DATA__) ------------------------------------------------------------

/// Plain article text as paragraphs: one per line, and a long run with no line breaks cut at sentence ends.
fn text_blocks(text: &str) -> Vec<NewsBlock> {
    let mut out: Vec<NewsBlock> = Vec::new();
    for line in text.split(['\n', '\r']) {
        let line = plain(line, 20_000);
        if line.is_empty() {
            continue;
        }
        let mut rest = line.as_str();
        while !rest.is_empty() && out.len() < MAX_BLOCKS {
            let mut paragraph = String::new();
            while !rest.is_empty() && paragraph.chars().count() < CHUNK_CHARS {
                let sentence = first_sentence(rest);
                let used = sentence.len().max(1).min(rest.len());
                let Some(tail) = rest.get(used..) else { break };
                if !paragraph.is_empty() {
                    paragraph.push(' ');
                }
                paragraph.push_str(&sentence);
                rest = tail.trim_start();
            }
            if paragraph.is_empty() {
                break;
            }
            let paragraph = plain(&paragraph, MAX_PARAGRAPH_CHARS);
            if !is_boilerplate(&paragraph) {
                out.push(NewsBlock::Paragraph {
                    spans: vec![NewsSpan::Text { text: paragraph }],
                });
            }
        }
    }
    out
}

/// Blocks from a markup fragment (no document around it).
fn fragment_blocks(markup: &str, outlet: &'static Outlet) -> Vec<NewsBlock> {
    if too_deep(markup) {
        return Vec::new();
    }
    let fragment = Html::parse_fragment(markup);
    let lower = markup.to_ascii_lowercase();
    let loose = !lower.contains("<p");
    let mut collector = Collector::new(outlet, loose);
    // A fragment that is a whole page (some feeds ship one) is narrowed to its story container first.
    let root = if loose {
        None
    } else {
        content_root_of_fragment(&fragment)
    };
    collector.walk(root.unwrap_or_else(|| fragment.root_element()), 0);
    collector.blocks
}

fn content_root_of_fragment(fragment: &Html) -> Option<ElementRef<'_>> {
    let containers = selector("div, section, article, main")?;
    let (count, text, _) = paragraph_stats(fragment.root_element());
    // Only a fragment with real furniture around the story needs narrowing; a flat run of paragraphs does not.
    let nested = fragment.select(&containers).next().is_some();
    if !nested || !qualifies(count, text) {
        return None;
    }
    content_root(fragment)
}

fn json_scripts(document: &Html) -> Vec<serde_json::Value> {
    let Some(css) = selector(
        "script[type=\"application/ld+json\"], script[type=\"application/json\"], script#__NEXT_DATA__",
    ) else {
        return Vec::new();
    };
    document
        .select(&css)
        .filter_map(|script| {
            let text: String = script.text().collect();
            (text.len() <= MAX_JSON_BYTES)
                .then(|| serde_json::from_str::<serde_json::Value>(&text).ok())
                .flatten()
        })
        .collect()
}

#[derive(Default)]
struct JsonText {
    /// `articleBody`-style plain text.
    plain: Vec<String>,
    /// Strings under body-like keys that contain paragraphs of markup.
    markup: Vec<String>,
    /// Every string under an `html` key, in document order (a CMS that stores one paragraph per node).
    leaves: Vec<String>,
    seen: usize,
}

fn gather_json(value: &serde_json::Value, key: &str, found: &mut JsonText, depth: usize) {
    if depth > MAX_DEPTH || found.seen > MAX_JSON_STRINGS {
        return;
    }
    match value {
        serde_json::Value::Object(map) => {
            for (name, inner) in map {
                gather_json(inner, &name.to_ascii_lowercase(), found, depth + 1);
            }
        }
        serde_json::Value::Array(items) => {
            for inner in items {
                gather_json(inner, key, found, depth + 1);
            }
        }
        serde_json::Value::String(text) => {
            found.seen += 1;
            let lower = text.to_ascii_lowercase();
            let has_markup =
                lower.contains("<p") || lower.contains("<br") || lower.contains("<div");
            match key {
                "articlebody" | "seoarticlebody" | "bodytext" | "plaintext" | "body_text"
                    if text.chars().count() >= 200 =>
                {
                    if has_markup {
                        found.markup.push(text.clone());
                    } else {
                        found.plain.push(text.clone());
                    }
                }
                "html" if text.chars().count() >= 30 => found.leaves.push(text.clone()),
                "body" | "content" | "bodyhtml" | "contenthtml" | "markup" | "rendered"
                    if text.chars().count() >= 200 && has_markup =>
                {
                    found.markup.push(text.clone());
                }
                _ => {}
            }
        }
        _ => {}
    }
}

/// The best article text found in the page's JSON (JSON-LD `articleBody`, `__NEXT_DATA__`, other JSON scripts): the
/// candidate with the most paragraph text, or nothing when none is long enough.
fn json_blocks(document: &Html, outlet: &'static Outlet) -> Vec<NewsBlock> {
    let mut found = JsonText::default();
    for script in json_scripts(document) {
        gather_json(&script, "", &mut found, 0);
    }
    let mut candidates: Vec<Vec<NewsBlock>> = Vec::new();
    for text in found.plain.iter().take(8) {
        candidates.push(text_blocks(text));
    }
    for markup in found.markup.iter().take(8) {
        candidates.push(fragment_blocks(markup, outlet));
    }
    if found.leaves.len() >= 2 {
        let mut combined: Vec<NewsBlock> = Vec::new();
        for leaf in found.leaves.iter().take(400) {
            combined.extend(fragment_blocks(leaf, outlet));
            if combined.len() >= MAX_BLOCKS {
                break;
            }
        }
        candidates.push(combined);
    }
    candidates
        .into_iter()
        .max_by_key(|blocks| paragraph_chars(blocks))
        .filter(|blocks| paragraph_chars(blocks) >= MIN_TEXT_CHARS)
        .unwrap_or_default()
}

// ---- metadata -------------------------------------------------------------------------------------------

fn meta(document: &Html, css: &str) -> Option<String> {
    let css = selector(css)?;
    document
        .select(&css)
        .find_map(|element| element.value().attr("content"))
        .map(|content| plain(content, 600))
        .filter(|content| !content.is_empty())
}

/// The first string found under `key` in the page's JSON-LD.
fn ld_string(document: &Html, key: &str) -> Option<String> {
    fn find(value: &serde_json::Value, key: &str, depth: usize) -> Option<String> {
        if depth > 12 {
            return None;
        }
        match value {
            serde_json::Value::Object(map) => {
                if let Some(found) = map.get(key) {
                    if let Some(text) = ld_text(found) {
                        return Some(text);
                    }
                }
                map.values().find_map(|inner| find(inner, key, depth + 1))
            }
            serde_json::Value::Array(items) => {
                items.iter().find_map(|inner| find(inner, key, depth + 1))
            }
            _ => None,
        }
    }
    let css = selector("script[type=\"application/ld+json\"]")?;
    document.select(&css).find_map(|script| {
        let text: String = script.text().collect();
        if text.len() > MAX_JSON_BYTES {
            return None;
        }
        let value = serde_json::from_str::<serde_json::Value>(&text).ok()?;
        find(&value, key, 0)
    })
}

/// A string, or the `name` / `url` of an object, or the first of an array of those.
fn ld_text(value: &serde_json::Value) -> Option<String> {
    match value {
        serde_json::Value::String(text) => Some(text.clone()),
        serde_json::Value::Object(map) => ["name", "url", "contentUrl"]
            .iter()
            .find_map(|key| map.get(*key).and_then(ld_text)),
        serde_json::Value::Array(items) => items.iter().find_map(ld_text),
        _ => None,
    }
}

fn json_marks_paywall(value: &serde_json::Value) -> bool {
    match value {
        serde_json::Value::Object(map) => map.iter().any(|(key, inner)| {
            (key.eq_ignore_ascii_case("isAccessibleForFree")
                && match inner {
                    serde_json::Value::Bool(flag) => !flag,
                    serde_json::Value::String(text) => text.eq_ignore_ascii_case("false"),
                    _ => false,
                })
                || json_marks_paywall(inner)
        }),
        serde_json::Value::Array(items) => items.iter().any(json_marks_paywall),
        _ => false,
    }
}

/// JSON-LD `isAccessibleForFree: false` (unless the outlet's `ignore_jsonld_paywall` flag says that marker is not
/// decisive for it), or one of the outlet's own paywall markers.
pub(crate) fn is_paywalled(document: &Html, outlet: &Outlet) -> bool {
    if outlet.ignore_jsonld_paywall {
        // Skip the JSON-LD check only; the outlet's own selector markers below still apply.
    } else if let Some(css) = selector("script[type=\"application/ld+json\"]") {
        for script in document.select(&css) {
            let text: String = script.text().collect();
            if text.len() <= 256 * 1024
                && serde_json::from_str::<serde_json::Value>(&text)
                    .is_ok_and(|value| json_marks_paywall(&value))
            {
                return true;
            }
        }
    }
    outlet
        .paywall_markers
        .iter()
        .filter_map(|marker| selector(marker))
        .any(|marker| document.select(&marker).next().is_some())
}

// ---- "In short" -----------------------------------------------------------------------------------------

/// The first sentence of `text`. A period after a known abbreviation or a single capital letter, or before a
/// lowercase letter, does not end a sentence.
pub(crate) fn first_sentence(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut index = 0;
    while index < chars.len() {
        let ch = chars[index];
        if matches!(ch, '.' | '!' | '?') {
            let mut end = index + 1;
            while end < chars.len()
                && matches!(chars[end], '"' | '\'' | ')' | '\u{201d}' | '\u{2019}')
            {
                end += 1;
            }
            let at_end = end >= chars.len();
            let spaced = !at_end && chars[end].is_whitespace();
            if at_end || spaced {
                let next = chars[end..].iter().find(|c| !c.is_whitespace());
                let lowercase_next = next.is_some_and(|c| c.is_lowercase());
                let word: String = chars[..index]
                    .iter()
                    .rev()
                    .take_while(|c| !c.is_whitespace())
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect();
                let lower = word.to_lowercase();
                let abbreviation = ch == '.'
                    && (ABBREVIATIONS.contains(&lower.as_str())
                        || (word.chars().count() == 1 && word.chars().all(|c| c.is_uppercase())));
                if !abbreviation && !lowercase_next {
                    return chars[..end].iter().collect::<String>().trim().to_owned();
                }
            }
        }
        index += 1;
    }
    text.trim().to_owned()
}

fn normalized(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Up to 3 sentences, in order: the description, the first sentence of the first paragraph, and the first sentence
/// after each of the first two headings. Duplicates and sentences outside 40 to 240 characters are dropped.
pub(crate) fn summarize(description: Option<&str>, blocks: &[NewsBlock]) -> Vec<String> {
    let mut candidates: Vec<String> = Vec::new();
    if let Some(description) = description.map(str::trim).filter(|text| !text.is_empty()) {
        let whole = description.chars().count();
        candidates.push(
            if (SUMMARY_MIN_CHARS..=SUMMARY_MAX_CHARS).contains(&whole) {
                description.to_owned()
            } else {
                first_sentence(description)
            },
        );
    }
    let mut paragraphs = blocks
        .iter()
        .enumerate()
        .filter_map(|(index, block)| match block {
            NewsBlock::Paragraph { spans } => Some((index, span_text(spans))),
            _ => None,
        });
    if let Some((_, text)) = paragraphs.next() {
        candidates.push(first_sentence(&text));
    }
    let mut headings = 0;
    for (index, block) in blocks.iter().enumerate() {
        if headings >= 2 {
            break;
        }
        if matches!(block, NewsBlock::Heading { .. }) {
            headings += 1;
            if let Some(NewsBlock::Paragraph { spans }) = blocks.get(index + 1) {
                candidates.push(first_sentence(&span_text(spans)));
            }
        }
    }
    let mut out: Vec<String> = Vec::new();
    for sentence in candidates {
        let length = sentence.chars().count();
        if !(SUMMARY_MIN_CHARS..=SUMMARY_MAX_CHARS).contains(&length) {
            continue;
        }
        let key = normalized(&sentence);
        let duplicate = out.iter().any(|known| {
            let other = normalized(known);
            other == key || other.contains(&key) || key.contains(&other)
        });
        if !duplicate {
            out.push(sentence);
        }
        if out.len() >= MAX_SUMMARY_SENTENCES {
            break;
        }
    }
    out
}

fn block_words(block: &NewsBlock) -> usize {
    let count = |text: &str| text.split_whitespace().count();
    match block {
        NewsBlock::Paragraph { spans } => count(&span_text(spans)),
        NewsBlock::Heading { text, .. } | NewsBlock::Quote { text } => count(text),
        NewsBlock::List { items, .. } => items.iter().map(|item| count(item)).sum(),
        NewsBlock::Image { .. } => 0,
    }
}

/// `words / 230`, rounded up, at least 1.
pub(crate) fn read_minutes(words: usize) -> u16 {
    u16::try_from(words.div_ceil(WORDS_PER_MINUTE).max(1)).unwrap_or(u16::MAX)
}

fn paragraph_chars(blocks: &[NewsBlock]) -> usize {
    blocks
        .iter()
        .map(|block| match block {
            NewsBlock::Paragraph { spans } => span_text(spans).chars().count(),
            _ => 0,
        })
        .sum()
}

// ---- entry points ---------------------------------------------------------------------------------------

/// A result that carries no body: `Unsupported` (nothing usable) or `Paywall`, with only the headline.
pub(crate) fn bare(
    status: NewsArticleStatus,
    title: &str,
    published_ms: Option<i64>,
) -> NewsArticle {
    NewsArticle {
        status,
        title: title.to_owned(),
        byline: None,
        dek: None,
        published_ms,
        read_minutes: 0,
        summary: Vec::new(),
        blocks: Vec::new(),
        hero_image_id: None,
        partial: false,
    }
}

/// The hero image: `og:image`, then `twitter:image`, then JSON-LD `image`; only from the outlet's image hosts.
fn hero_image(document: &Html, outlet: &'static Outlet) -> Option<String> {
    [
        meta(document, "meta[property=\"og:image\"]"),
        meta(document, "meta[name=\"twitter:image\"]"),
        ld_string(document, "image"),
    ]
    .into_iter()
    .flatten()
    .find_map(|url| validate_url(&url, outlet.image_hosts))
    .and_then(|valid| image::register(outlet, &valid.link, false))
}

/// Extracts one article page. `fallback_title` and `fallback_published_ms` come from the feed story. The story is the
/// page's DOM; when the DOM holds too little text, the JSON-LD `articleBody`, then JSON embedded in the page.
pub(crate) fn extract(
    html: &str,
    outlet: &'static Outlet,
    fallback_title: &str,
    fallback_published_ms: i64,
) -> NewsArticle {
    // A hostile page nested thousands deep is not parsed: it reads as empty and falls to the unsupported state.
    let document = Html::parse_document(if too_deep(html) { "" } else { html });
    let title = meta(&document, "meta[property=\"og:title\"]")
        .map(|text| clean_text(&text, 200))
        .filter(|text| !text.is_empty())
        .unwrap_or_else(|| fallback_title.to_owned());
    let description = meta(&document, "meta[property=\"og:description\"]")
        .or_else(|| meta(&document, "meta[name=\"description\"]"));
    let byline = meta(&document, "meta[name=\"author\"]")
        .or_else(|| {
            ["[rel=author]", "[itemprop=author]"]
                .iter()
                .find_map(|css| {
                    let css = selector(css)?;
                    let text = element_text(document.select(&css).next()?, 100);
                    (!text.is_empty()).then_some(text)
                })
        })
        .or_else(|| ld_string(&document, "author"))
        .map(|text| plain(&text, 100))
        .filter(|text| !text.is_empty() && !text.starts_with("http"));
    let published_ms = meta(&document, "meta[property=\"article:published_time\"]")
        .or_else(|| ld_string(&document, "datePublished"))
        .and_then(|text| parse_time(&text))
        .unwrap_or(fallback_published_ms);
    let hero_image_id = hero_image(&document, outlet);
    let mut blocks = dom_blocks(&document, outlet);
    if paragraph_chars(&blocks) < MIN_TEXT_CHARS {
        let embedded = json_blocks(&document, outlet);
        if paragraph_chars(&embedded) > paragraph_chars(&blocks) {
            blocks = embedded;
        }
    }
    let dek = description.clone().map(|text| plain(&text, 300));
    let blocks = tidy(blocks, hero_image_id.is_none(), dek.as_deref());
    let paywalled = is_paywalled(&document, outlet);
    let mut article = NewsArticle {
        status: NewsArticleStatus::Ok,
        title,
        byline,
        dek,
        published_ms: Some(published_ms),
        read_minutes: 0,
        summary: Vec::new(),
        blocks: Vec::new(),
        hero_image_id,
        partial: false,
    };
    if paywalled {
        article.status = NewsArticleStatus::Paywall;
        article.blocks = blocks
            .into_iter()
            .find(|block| matches!(block, NewsBlock::Paragraph { .. }))
            .into_iter()
            .collect();
        return article;
    }
    if paragraph_chars(&blocks) < MIN_TEXT_CHARS {
        article.status = NewsArticleStatus::Unsupported;
        article.dek = None;
        article.hero_image_id = None;
        return article;
    }
    article.summary = summarize(description.as_deref(), &blocks);
    article.read_minutes = read_minutes(blocks.iter().map(block_words).sum());
    article.blocks = blocks;
    article
}

/// One feed story, as the reader ladder sees it.
pub(crate) struct FeedItem<'a> {
    pub outlet: &'static Outlet,
    pub title: &'a str,
    pub published_ms: i64,
    /// The feed's plain-text summary.
    pub summary: &'a str,
    /// The feed thumbnail URL (an allowed image host).
    pub image_url: Option<&'a str>,
    /// The article markup the feed item carried; `None` when the outlet's policy does not allow feed full text.
    pub content_html: Option<&'a str>,
}

fn feed_hero(item: &FeedItem<'_>) -> Option<String> {
    item.image_url
        .and_then(|url| image::register(item.outlet, url, false))
}

/// The article text a feed item carries, as a reader page. `None` when it holds under 250 characters of paragraphs.
/// `partial` when the text is short or links to "read more": the UI offers the original for the full story.
pub(crate) fn from_feed(item: &FeedItem<'_>) -> Option<NewsArticle> {
    let markup = item.content_html?;
    let hero_image_id = feed_hero(item);
    let blocks = tidy(
        fragment_blocks(markup, item.outlet),
        hero_image_id.is_none(),
        Some(item.summary),
    );
    let chars = paragraph_chars(&blocks);
    if chars < MIN_TEXT_CHARS {
        return None;
    }
    let lower = markup.to_lowercase();
    let truncated = TRUNCATION_MARKERS
        .iter()
        .any(|marker| lower.contains(marker));
    let dek = Some(item.summary.trim())
        .filter(|text| !text.is_empty())
        .map(|text| plain(text, 300));
    Some(NewsArticle {
        status: NewsArticleStatus::Ok,
        title: item.title.to_owned(),
        byline: None,
        dek,
        published_ms: Some(item.published_ms),
        read_minutes: read_minutes(blocks.iter().map(block_words).sum()),
        summary: summarize(Some(item.summary), &blocks),
        blocks,
        hero_image_id,
        partial: truncated || chars < FULL_TEXT_CHARS,
    })
}

/// The feed summary alone, as a one-paragraph reader page marked `partial`. `None` when the summary is empty, very
/// short or just the headline again.
pub(crate) fn from_summary(item: &FeedItem<'_>) -> Option<NewsArticle> {
    let summary = plain(item.summary, 600);
    if summary.chars().count() < MIN_SUMMARY_FEED_CHARS
        || normalized(&summary) == normalized(item.title)
    {
        return None;
    }
    Some(NewsArticle {
        status: NewsArticleStatus::Ok,
        title: item.title.to_owned(),
        byline: None,
        dek: None,
        published_ms: Some(item.published_ms),
        read_minutes: 1,
        summary: Vec::new(),
        blocks: vec![NewsBlock::Paragraph {
            spans: vec![NewsSpan::Text { text: summary }],
        }],
        hero_image_id: feed_hero(item),
        partial: true,
    })
}
