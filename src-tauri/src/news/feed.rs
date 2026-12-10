//! RSS 2.0 / Atom parsing into plain stories, text sanitising, time parsing and link validation. Pure: no network, no
//! state. Feed text is untrusted: every text field is stripped of markup, decoded, stripped of control characters and
//! capped before it leaves this module, and a story whose link host is not on its outlet's allowlist is dropped
//! (the SSRF guard of plan 8.3). A `<!DOCTYPE` anywhere rejects the whole document, so no entity can ever expand.

use super::outlets::{host_allowed, Outlet};
use super::NewsError;
use quick_xml::events::Event;
use quick_xml::Reader;
use sha2::{Digest, Sha256};

pub(crate) const MAX_TITLE_CHARS: usize = 200;
pub(crate) const MAX_SUMMARY_CHARS: usize = 600;
pub(crate) const MAX_ITEMS_PER_FEED: usize = 40;
pub(crate) const MAX_AGE_MS: i64 = 48 * 3_600_000;
pub(crate) const MAX_FUTURE_MS: i64 = 3_600_000;
const MAX_URL_BYTES: usize = 2048;
/// Per raw field: a field may not grow without bound while a document streams past.
const MAX_RAW_FIELD_CHARS: usize = 16 * 1024;
/// The fields that may carry a whole article (`content:encoded`, Atom `content`, a long `description`).
const MAX_CONTENT_RAW_CHARS: usize = 64 * 1024;

/// One accepted story, before topic and cluster are decided.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ParsedStory {
    pub id: String,
    pub title: String,
    pub summary: String,
    pub published_ms: i64,
    /// A valid https link on one of the outlet's article hosts.
    pub link: String,
    /// A valid https image URL on one of the outlet's image hosts.
    pub image_url: Option<String>,
    /// The article markup the feed item itself carries (`content:encoded`, Atom `content`, or a markup `description`),
    /// at most 64K characters. Untrusted: it stays in memory and only `reader` turns it into typed blocks.
    pub content_html: Option<String>,
}

// ---- text -----------------------------------------------------------------------------------------

fn named_entity(name: &str) -> Option<char> {
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => ' ',
        "ndash" => '\u{2013}',
        "mdash" => '\u{2014}',
        "hellip" => '\u{2026}',
        "lsquo" => '\u{2018}',
        "rsquo" => '\u{2019}',
        "ldquo" => '\u{201c}',
        "rdquo" => '\u{201d}',
        "laquo" => '\u{ab}',
        "raquo" => '\u{bb}',
        "bull" | "middot" => '\u{b7}',
        "copy" => '\u{a9}',
        "reg" => '\u{ae}',
        "trade" => '\u{2122}',
        "euro" => '\u{20ac}',
        "pound" => '\u{a3}',
        "yen" => '\u{a5}',
        "deg" => '\u{b0}',
        "eacute" => '\u{e9}',
        "egrave" => '\u{e8}',
        "uuml" => '\u{fc}',
        "ouml" => '\u{f6}',
        "auml" => '\u{e4}',
        _ => return None,
    })
}

fn numeric_entity(body: &str) -> Option<char> {
    let (digits, radix) = match body.strip_prefix(['x', 'X']) {
        Some(hex) => (hex, 16),
        None => (body, 10),
    };
    if digits.is_empty() || digits.len() > 8 {
        return None;
    }
    char::from_u32(u32::from_str_radix(digits, radix).ok()?)
}

/// Decodes the common named entities and numeric references; anything else stays as written.
pub(crate) fn decode_entities(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let tail = &rest[at + 1..];
        let decoded = tail.find(';').filter(|end| *end <= 10).and_then(|end| {
            let body = &tail[..end];
            let ch = match body.strip_prefix('#') {
                Some(number) => numeric_entity(number),
                None => named_entity(body),
            };
            ch.map(|ch| (ch, end + 1))
        });
        match decoded {
            Some((ch, used)) => {
                out.push(ch);
                rest = &tail[used..];
            }
            None => {
                out.push('&');
                rest = tail;
            }
        }
    }
    out.push_str(rest);
    out
}

fn is_block_tag(name: &str) -> bool {
    matches!(
        name,
        "p" | "br"
            | "div"
            | "li"
            | "ul"
            | "ol"
            | "tr"
            | "blockquote"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "figure"
            | "figcaption"
    )
}

/// Removes every tag (and the content of `script` / `style`), inserting a space for block-level tags.
fn strip_tags(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut index = 0;
    let mut literal_from = 0;
    while index < bytes.len() {
        if bytes[index] != b'<' {
            index += 1;
            continue;
        }
        let starts_tag = bytes
            .get(index + 1)
            .is_some_and(|b| b.is_ascii_alphabetic() || matches!(b, b'/' | b'!' | b'?'));
        if !starts_tag {
            index += 1;
            continue;
        }
        out.push_str(&text[literal_from..index]);
        let close = text[index..].find('>');
        let inner_end = close.map_or(bytes.len(), |close| index + close);
        let end = close.map_or(bytes.len(), |close| index + close + 1);
        let tag = text[index + 1..inner_end]
            .trim_start_matches('/')
            .split(|c: char| c.is_whitespace() || c == '/' || c == '>')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        index = end;
        if (tag == "script" || tag == "style") && !text[..end].ends_with("/>") {
            let closing = format!("</{tag}");
            let lower = text[index..].to_ascii_lowercase();
            index = match lower.find(&closing) {
                Some(found) => {
                    let after = index + found;
                    text[after..]
                        .find('>')
                        .map_or(bytes.len(), |close| after + close + 1)
                }
                None => bytes.len(),
            };
        }
        if is_block_tag(&tag) {
            out.push(' ');
        }
        literal_from = index;
    }
    if literal_from < bytes.len() {
        out.push_str(&text[literal_from..]);
    }
    out
}

/// Provider text made safe: tags stripped, entities decoded, control characters dropped, whitespace collapsed, at most
/// `max_chars` characters (cut at a character boundary).
pub(crate) fn clean_text(raw: &str, max_chars: usize) -> String {
    let decoded = decode_entities(&strip_tags(raw));
    let mut out = String::new();
    let mut pending_space = false;
    let mut count = 0;
    for ch in decoded.chars() {
        if ch.is_whitespace() {
            pending_space = !out.is_empty();
            continue;
        }
        if ch.is_control() || matches!(ch, '\u{200b}' | '\u{feff}' | '\u{2028}' | '\u{2029}') {
            continue;
        }
        if pending_space {
            if count + 1 >= max_chars {
                break;
            }
            out.push(' ');
            count += 1;
            pending_space = false;
        }
        if count >= max_chars {
            break;
        }
        out.push(ch);
        count += 1;
    }
    out
}

// ---- time -----------------------------------------------------------------------------------------

/// Days since 1970-01-01 of a proleptic Gregorian date (Howard Hinnant's algorithm).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let yoe = year - era * 400;
    let shifted = (month + 9) % 12;
    let doy = (153 * shifted + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn month_number(name: &str) -> Option<i64> {
    const MONTHS: [&str; 12] = [
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
    ];
    let lower = name.get(..3)?.to_ascii_lowercase();
    MONTHS
        .iter()
        .position(|month| *month == lower)
        .map(|index| index as i64 + 1)
}

fn zone_offset_minutes(zone: &str) -> Option<i64> {
    let upper = zone.to_ascii_uppercase();
    match upper.as_str() {
        "" | "Z" | "GMT" | "UT" | "UTC" => return Some(0),
        "EST" => return Some(-300),
        "EDT" => return Some(-240),
        "CST" => return Some(-360),
        "CDT" => return Some(-300),
        "MST" => return Some(-420),
        "MDT" => return Some(-360),
        "PST" => return Some(-480),
        "PDT" => return Some(-420),
        "BST" => return Some(60),
        _ => {}
    }
    let sign = match upper.as_bytes().first()? {
        b'+' => 1,
        b'-' => -1,
        _ => return None,
    };
    let digits: String = upper[1..].chars().filter(|c| *c != ':').collect();
    if digits.len() != 4 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let hours: i64 = digits[..2].parse().ok()?;
    let minutes: i64 = digits[2..].parse().ok()?;
    (hours <= 14 && minutes < 60).then_some(sign * (hours * 60 + minutes))
}

fn clock(text: &str) -> Option<(i64, i64, i64)> {
    let mut parts = text.split(':');
    let hour: i64 = parts.next()?.parse().ok()?;
    let minute: i64 = parts.next()?.parse().ok()?;
    let second: i64 = match parts.next() {
        Some(seconds) => seconds.split('.').next()?.parse().ok()?,
        None => 0,
    };
    (parts.next().is_none() && hour < 24 && minute < 60 && second < 61).then_some((
        hour,
        minute,
        second.min(59),
    ))
}

fn assemble(
    year: i64,
    month: i64,
    day: i64,
    time: (i64, i64, i64),
    offset_minutes: i64,
) -> Option<i64> {
    if !(1970..=2200).contains(&year) || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let seconds = days_from_civil(year, month, day) * 86_400 + time.0 * 3600 + time.1 * 60 + time.2
        - offset_minutes * 60;
    Some(seconds * 1000)
}

fn parse_rfc2822(text: &str) -> Option<i64> {
    let mut tokens: Vec<&str> = text.split_whitespace().collect();
    if tokens.first().is_some_and(|token| token.ends_with(',')) {
        tokens.remove(0);
    }
    if tokens.len() < 4 {
        return None;
    }
    let day: i64 = tokens[0].parse().ok()?;
    let month = month_number(tokens[1])?;
    let mut year: i64 = tokens[2].parse().ok()?;
    if tokens[2].len() == 2 {
        year += if year < 50 { 2000 } else { 1900 };
    }
    let time = clock(tokens[3])?;
    let offset = zone_offset_minutes(tokens.get(4).copied().unwrap_or(""))?;
    assemble(year, month, day, time, offset)
}

fn parse_iso8601(text: &str) -> Option<i64> {
    let text = text.trim();
    let (date, rest) = match text.find(['T', 't', ' ']) {
        Some(at) => (&text[..at], &text[at + 1..]),
        None => (text, ""),
    };
    let mut parts = date.split('-');
    let year: i64 = parts.next()?.parse().ok()?;
    let month: i64 = parts.next()?.parse().ok()?;
    let day: i64 = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    if rest.is_empty() {
        return assemble(year, month, day, (0, 0, 0), 0);
    }
    let zone_at = rest.find(['Z', 'z', '+', '-']).unwrap_or(rest.len());
    let time = clock(&rest[..zone_at])?;
    let offset = zone_offset_minutes(&rest[zone_at..])?;
    assemble(year, month, day, time, offset)
}

/// Epoch milliseconds of an RFC 2822 (`pubDate`) or ISO 8601 / RFC 3339 (`updated`) time; `None` when unreadable.
pub(crate) fn parse_time(text: &str) -> Option<i64> {
    let text = text.trim();
    if text.len() > 64 {
        return None;
    }
    if text.as_bytes().first().is_some_and(u8::is_ascii_digit) && text.contains('-') {
        // `2026-12-08T10:00:00Z`; an RFC 2822 date also starts with a digit but has no dash before its zone.
        if let Some(value) = parse_iso8601(text) {
            return Some(value);
        }
    }
    parse_rfc2822(text).or_else(|| parse_iso8601(text))
}

// ---- links ----------------------------------------------------------------------------------------

/// A validated link: `link` is the https URL to open; `canonical` (no query, no fragment, no trailing slash) keys ids.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ValidLink {
    pub link: String,
    pub canonical: String,
    pub host: String,
}

/// An https URL on one of `allowed_hosts`: printable ASCII only, no quotes or backslashes, no credentials, port 443 or
/// none. A plain `http://` link is upgraded to https (the host rules still apply).
pub(crate) fn validate_url(raw: &str, allowed_hosts: &[&str]) -> Option<ValidLink> {
    let raw = raw.trim();
    if raw.is_empty()
        || raw.len() > MAX_URL_BYTES
        || !raw
            .bytes()
            .all(|byte| byte.is_ascii_graphic() && !matches!(byte, b'"' | b'\\' | b'<' | b'>'))
    {
        return None;
    }
    let lower_prefix = |prefix: &str| {
        raw.get(..prefix.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
    };
    let rest = if lower_prefix("https://") {
        &raw[8..]
    } else if lower_prefix("http://") {
        &raw[7..]
    } else {
        return None;
    };
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    let host = match authority.split_once(':') {
        Some((host, "443")) => host,
        Some(_) => return None,
        None => authority,
    };
    if host.is_empty()
        || !host
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.'))
        || !host_allowed(allowed_hosts, host)
    {
        return None;
    }
    let host = host.to_ascii_lowercase();
    let tail = &rest[authority_end..];
    let without_fragment = tail.split('#').next().unwrap_or("");
    let path = without_fragment.split('?').next().unwrap_or("");
    let canonical_path = path.trim_end_matches('/');
    Some(ValidLink {
        link: format!("https://{host}{without_fragment}"),
        canonical: format!("https://{host}{canonical_path}"),
        host,
    })
}

/// `sha256(outlet id + canonical link)`, first 8 bytes as 16 lowercase hex characters.
pub(crate) fn story_id(outlet_id: &str, canonical: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(outlet_id.as_bytes());
    hasher.update(canonical.as_bytes());
    hex16(&hasher.finalize())
}

pub(crate) fn hex16(digest: &[u8]) -> String {
    use std::fmt::Write as _;
    digest
        .iter()
        .take(8)
        .fold(String::with_capacity(16), |mut out, byte| {
            let _ = write!(out, "{byte:02x}");
            out
        })
}

pub(crate) fn is_story_id(id: &str) -> bool {
    id.len() == 16 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

// ---- parsing --------------------------------------------------------------------------------------

#[derive(Default)]
struct RawItem {
    title: String,
    link_text: String,
    link_href: Option<String>,
    pub_date: String,
    published: String,
    dc_date: String,
    updated: String,
    description: String,
    summary: String,
    content: String,
    encoded: String,
    images: Vec<String>,
}

impl RawItem {
    fn field(&mut self, name: &str) -> Option<&mut String> {
        Some(match name {
            "encoded" => &mut self.encoded,
            "title" => &mut self.title,
            "link" => &mut self.link_text,
            "pubdate" => &mut self.pub_date,
            "published" => &mut self.published,
            "date" => &mut self.dc_date,
            "updated" => &mut self.updated,
            "description" => &mut self.description,
            "summary" => &mut self.summary,
            "content" => &mut self.content,
            _ => return None,
        })
    }

    fn append(&mut self, name: &str, text: &str) {
        let limit = if matches!(name, "encoded" | "content" | "description") {
            MAX_CONTENT_RAW_CHARS
        } else {
            MAX_RAW_FIELD_CHARS
        };
        if let Some(field) = self.field(name) {
            // Bytes, not characters: cheap per chunk, and never more than 4x the character limit.
            let room = limit.saturating_sub(field.len());
            field.extend(text.chars().take(room));
        }
    }

    fn time(&self) -> Option<i64> {
        [
            &self.pub_date,
            &self.published,
            &self.dc_date,
            &self.updated,
        ]
        .into_iter()
        .find_map(|text| parse_time(text))
    }
}

fn local_name(raw: &[u8]) -> String {
    String::from_utf8_lossy(raw).to_ascii_lowercase()
}

/// What parsing needs of an outlet: its id and the hosts a story link or image may use. A borrowed view, so a candidate
/// (a custom feed being probed) needs no `'static` outlet and no interned slot until it has been accepted.
pub(crate) struct FeedScope<'a> {
    pub id: &'a str,
    pub article_hosts: &'a [&'a str],
    pub image_hosts: &'a [&'a str],
}

impl<'a> From<&'a Outlet> for FeedScope<'a> {
    fn from(outlet: &'a Outlet) -> Self {
        Self {
            id: outlet.id,
            article_hosts: outlet.article_hosts,
            image_hosts: outlet.image_hosts,
        }
    }
}

fn finish(item: RawItem, outlet: &FeedScope<'_>) -> Option<(ParsedStory, i64)> {
    let title = clean_text(&item.title, MAX_TITLE_CHARS);
    if title.is_empty() {
        return None;
    }
    let link_source = item
        .link_href
        .as_deref()
        .filter(|href| !href.trim().is_empty())
        .unwrap_or(item.link_text.trim());
    let valid = validate_url(link_source, outlet.article_hosts)?;
    let published_ms = item.time()?;
    let description = [&item.description, &item.summary, &item.content]
        .into_iter()
        .find(|text| !text.trim().is_empty())
        .map_or(String::new(), |text| clean_text(text, MAX_SUMMARY_CHARS));
    let image_url = item
        .images
        .iter()
        .find_map(|url| validate_url(url, outlet.image_hosts))
        .map(|valid| valid.link);
    let content_html = [&item.encoded, &item.content]
        .into_iter()
        .find(|text| !text.trim().is_empty())
        .or_else(|| {
            // A `description` that is itself markup (several paragraphs) can carry the story too.
            let lower = item.description.to_ascii_lowercase();
            (lower.contains("<p") || lower.contains("<div")).then_some(&item.description)
        })
        .map(|text| text.chars().take(MAX_CONTENT_RAW_CHARS).collect::<String>());
    Some((
        ParsedStory {
            id: story_id(outlet.id, &valid.canonical),
            title,
            summary: description,
            published_ms,
            link: valid.link,
            image_url,
            content_html,
        },
        published_ms,
    ))
}

fn attribute(event: &quick_xml::events::BytesStart<'_>, wanted: &str) -> Option<String> {
    event.attributes().flatten().find_map(|attribute| {
        (local_name(attribute.key.local_name().as_ref()) == wanted)
            .then(|| {
                attribute
                    .unescape_value()
                    .ok()
                    .map(|value| value.into_owned())
            })
            .flatten()
    })
}

fn is_image_attribute_source(
    name: &str,
    event: &quick_xml::events::BytesStart<'_>,
) -> Option<String> {
    let url = attribute(event, "url")?;
    let kind = attribute(event, "type")
        .unwrap_or_default()
        .to_ascii_lowercase();
    let medium = attribute(event, "medium")
        .unwrap_or_default()
        .to_ascii_lowercase();
    match name {
        "thumbnail" => Some(url),
        "enclosure" | "content" if kind.starts_with("image/") || medium == "image" => Some(url),
        _ => None,
    }
}

/// Parses an RSS 2.0 or Atom document into at most 40 stories, newest first. Items with an empty title, a link off the
/// outlet's hosts, no readable time, older than 48 h or more than 1 h in the future are dropped; duplicate links keep
/// one story. A document with a DTD, no feed root or no readable XML at all is a bad response.
pub(crate) fn parse_feed(
    body: &[u8],
    outlet: &Outlet,
    now_ms: i64,
) -> Result<Vec<ParsedStory>, NewsError> {
    parse_feed_scoped(body, &FeedScope::from(outlet), now_ms)
}

/// `parse_feed` for a borrowed scope (see `FeedScope`).
pub(crate) fn parse_feed_scoped(
    body: &[u8],
    outlet: &FeedScope<'_>,
    now_ms: i64,
) -> Result<Vec<ParsedStory>, NewsError> {
    let mut reader = Reader::from_reader(body);
    let config = reader.config_mut();
    config.expand_empty_elements = true;
    config.allow_dangling_amp = true;
    let mut path: Vec<String> = Vec::new();
    let mut item: Option<RawItem> = None;
    let mut item_depth = 0;
    let mut saw_root = false;
    let mut accepted: Vec<(ParsedStory, i64)> = Vec::new();
    let mut buffer = Vec::new();
    loop {
        buffer.clear();
        let event = match reader.read_event_into(&mut buffer) {
            Ok(event) => event,
            Err(_) if saw_root && !accepted.is_empty() => break,
            Err(_) => return Err(NewsError::BadResponse),
        };
        match event {
            Event::DocType(_) => return Err(NewsError::BadResponse),
            // A document that ends inside an open element and gave no story is truncated or not a feed.
            Event::Eof if !path.is_empty() && accepted.is_empty() => {
                return Err(NewsError::BadResponse)
            }
            Event::Eof => break,
            Event::Start(start) => {
                let name = local_name(start.local_name().as_ref());
                if !saw_root {
                    if !matches!(name.as_str(), "rss" | "feed" | "rdf") {
                        return Err(NewsError::BadResponse);
                    }
                    saw_root = true;
                }
                path.push(name.clone());
                if item.is_none() && matches!(name.as_str(), "item" | "entry") {
                    item = Some(RawItem::default());
                    item_depth = path.len();
                } else if let Some(current) = item.as_mut() {
                    if name == "link" && path.len() == item_depth + 1 {
                        let rel = attribute(&start, "rel").unwrap_or_default();
                        if let Some(href) = attribute(&start, "href") {
                            if (rel.is_empty() || rel == "alternate") && current.link_href.is_none()
                            {
                                current.link_href = Some(href);
                            }
                        }
                    }
                    if let Some(url) = is_image_attribute_source(&name, &start) {
                        if current.images.len() < 8 {
                            current.images.push(url);
                        }
                    }
                }
            }
            Event::End(_) => {
                if path.len() == item_depth && item.is_some() {
                    if let Some(done) = item.take().and_then(|raw| finish(raw, outlet)) {
                        accepted.push(done);
                    }
                }
                path.pop();
            }
            Event::Text(text) => {
                if let (Some(current), true) = (item.as_mut(), path.len() == item_depth + 1) {
                    if let Ok(decoded) = text.decode() {
                        let field = path[item_depth].clone();
                        current.append(&field, &decoded);
                    }
                }
            }
            Event::CData(data) => {
                if let (Some(current), true) = (item.as_mut(), path.len() == item_depth + 1) {
                    if let Ok(decoded) = data.decode() {
                        let field = path[item_depth].clone();
                        current.append(&field, &decoded);
                    }
                }
            }
            Event::GeneralRef(reference) => {
                if let (Some(current), true) = (item.as_mut(), path.len() == item_depth + 1) {
                    let resolved = match reference.resolve_char_ref() {
                        Ok(Some(ch)) => Some(ch),
                        _ => reference.decode().ok().and_then(|name| named_entity(&name)),
                    };
                    if let Some(ch) = resolved {
                        let field = path[item_depth].clone();
                        let mut text = [0_u8; 4];
                        current.append(&field, ch.encode_utf8(&mut text));
                    }
                }
            }
            _ => {}
        }
    }
    if !saw_root {
        return Err(NewsError::BadResponse);
    }
    accepted.retain(|(_, published)| {
        now_ms.saturating_sub(*published) <= MAX_AGE_MS && *published - now_ms <= MAX_FUTURE_MS
    });
    accepted.sort_by(|(left, left_time), (right, right_time)| {
        right_time
            .cmp(left_time)
            .then_with(|| left.id.cmp(&right.id))
    });
    let mut seen = std::collections::HashSet::new();
    accepted.retain(|(story, _)| seen.insert(story.id.clone()));
    accepted.truncate(MAX_ITEMS_PER_FEED);
    Ok(accepted.into_iter().map(|(story, _)| story).collect())
}

/// The feed's own title (RSS `channel/title`, Atom `feed/title`) as clean text of at most `max_chars`, or `None`. Call it
/// only on a body `parse_feed` accepted (a DTD was already rejected there); a DTD still reads as no title here.
pub(crate) fn feed_title(body: &[u8], max_chars: usize) -> Option<String> {
    let mut reader = Reader::from_reader(body);
    let config = reader.config_mut();
    config.expand_empty_elements = true;
    config.allow_dangling_amp = true;
    let mut path: Vec<String> = Vec::new();
    let mut collecting = false;
    let mut raw = String::new();
    let mut buffer = Vec::new();
    loop {
        buffer.clear();
        match reader.read_event_into(&mut buffer).ok()? {
            Event::DocType(_) | Event::Eof => break,
            Event::Start(start) => {
                path.push(local_name(start.local_name().as_ref()));
                let is_title = path.last().is_some_and(|name| name == "title")
                    && ((path.len() == 2 && path[0] == "feed")
                        || (path.len() == 3 && path[1] == "channel"));
                if is_title && raw.is_empty() {
                    collecting = true;
                }
            }
            Event::End(_) => {
                if collecting {
                    break;
                }
                path.pop();
            }
            Event::Text(text) if collecting && raw.len() < MAX_RAW_FIELD_CHARS => {
                if let Ok(decoded) = text.decode() {
                    raw.push_str(&decoded);
                }
            }
            Event::CData(data) if collecting && raw.len() < MAX_RAW_FIELD_CHARS => {
                if let Ok(decoded) = data.decode() {
                    raw.push_str(&decoded);
                }
            }
            Event::GeneralRef(reference) if collecting => {
                let resolved = match reference.resolve_char_ref() {
                    Ok(Some(ch)) => Some(ch),
                    _ => reference.decode().ok().and_then(|name| named_entity(&name)),
                };
                if let Some(ch) = resolved {
                    raw.push(ch);
                }
            }
            _ => {}
        }
    }
    let title = clean_text(&raw, max_chars);
    (!title.is_empty()).then_some(title)
}
