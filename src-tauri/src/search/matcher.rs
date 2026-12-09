use unicode_normalization::char::is_combining_mark;
use unicode_normalization::UnicodeNormalization;

/// Letters, digits and combining marks: marks that survive folding (Thai/Devanagari vowel signs, kana
/// dakuten) are part of their word, never separators.
trait WordChar {
    fn is_word_char(self) -> bool;
}

impl WordChar for char {
    fn is_word_char(self) -> bool {
        self.is_ascii_alphanumeric()
            || (!self.is_ascii() && (self.is_alphanumeric() || is_combining_mark(self)))
    }
}

/// Latin and Greek: the only scripts whose combining marks are accents to strip.
fn is_latin_or_greek(ch: char) -> bool {
    matches!(ch as u32,
        0x41..=0x5A | 0x61..=0x7A | 0xAA | 0xBA | 0xC0..=0x24F | 0x250..=0x2AF
        | 0x370..=0x3FF | 0x1E00..=0x1EFF | 0x1F00..=0x1FFF | 0x2C60..=0x2C7F | 0xA720..=0xA7FF)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum MatchTier {
    Exact,
    Prefix,
    Acronym,
    TokenPrefix,
    /// Every query token starts a distinct title word, in any order.
    AnyOrder,
    /// The compacted query is a contiguous run inside the title.
    Substring,
    Subsequence,
    EditDistance,
}

/// An alias (alternate name, executable stem) scores this far below the same tier on the title.
const ALIAS_PENALTY: i32 = 200;
/// A subtitle, term, or path hit scores this far below the same tier on the title...
const SECONDARY_PENALTY: i32 = 600;
/// ...and never above this, so it can't reach a title Exact, Prefix, Acronym or TokenPrefix score.
const SECONDARY_CAP: i32 = 1_100;
/// Substring needs at least this many query characters, or one letter would match everything.
const SUBSTRING_MIN_CHARS: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MatchField {
    Title,
    Subtitle,
    Hidden,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MatchData {
    pub(crate) tier: MatchTier,
    pub(crate) score: i32,
    pub(crate) reason: &'static str,
    pub(crate) field: MatchField,
    pub(crate) highlight_data: Vec<usize>,
}

impl MatchTier {
    pub(crate) fn score(self) -> i32 {
        match self {
            Self::Exact => 2_000,
            Self::Prefix => 1_650,
            Self::Acronym => 1_500,
            Self::TokenPrefix => 1_200,
            Self::AnyOrder => 1_100,
            Self::Substring => 1_000,
            Self::Subsequence => 920,
            Self::EditDistance => 760,
        }
    }

    pub(crate) fn reason(self) -> &'static str {
        match self {
            Self::Exact => "exact",
            Self::Prefix => "prefix",
            Self::Acronym => "acronym",
            Self::TokenPrefix => "tokenPrefix",
            Self::AnyOrder => "anyOrder",
            Self::Substring => "substring",
            Self::Subsequence => "subsequence",
            Self::EditDistance => "editDistance",
        }
    }
}

#[derive(Clone, Debug)]
struct WordPart {
    start: usize,
    end: usize,
    normalized: String,
}

/// Accent/compatibility folding with a map from each folded char to the index of the ORIGINAL char it
/// came from (`ﬁ` becomes `f`,`i`, both mapping to one original index; combining marks vanish). Case is
/// kept so CamelCase word splitting still works; compare through `lower_char`.
pub(crate) fn fold_with_map(value: &str) -> (Vec<char>, Vec<usize>) {
    #[cfg(test)]
    bump_fold_builds();
    let mut chars = Vec::with_capacity(value.len());
    let mut map = Vec::with_capacity(value.len());
    // Whether the last base char was Latin/Greek: a standalone combining mark after it is an accent.
    let mut strip_marks = false;
    for (index, ch) in value.chars().enumerate() {
        if ch.is_ascii() {
            chars.push(ch);
            map.push(index);
            strip_marks = true;
            continue;
        }
        if is_combining_mark(ch) {
            if !strip_marks {
                chars.push(ch);
                map.push(index);
            }
            continue;
        }
        let decomposed = std::iter::once(ch).nfkd().collect::<Vec<_>>();
        if decomposed.first().copied().is_some_and(is_latin_or_greek) {
            strip_marks = true;
            for part in decomposed
                .into_iter()
                .filter(|part| !is_combining_mark(*part))
            {
                chars.push(part);
                map.push(index);
            }
        } else {
            // Other scripts keep their marks (kana dakuten, Cyrillic й, Thai/Devanagari vowel signs, Hangul
            // syllables); NFKC only unwraps compatibility forms such as half-width kana.
            strip_marks = false;
            for part in std::iter::once(ch).nfkc() {
                chars.push(part);
                map.push(index);
            }
        }
    }
    (chars, map)
}

#[cfg(test)]
thread_local! {
    static FOLD_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
fn bump_fold_builds() {
    FOLD_BUILDS.with(|count| count.set(count.get() + 1));
}

/// Test seam (SB-06): folds built on this thread since the last reset.
#[cfg(test)]
pub(crate) fn test_fold_builds() -> usize {
    FOLD_BUILDS.with(std::cell::Cell::get)
}

#[cfg(test)]
pub(crate) fn test_reset_fold_builds() {
    FOLD_BUILDS.with(|count| count.set(0));
}

/// A title and its aliases folded once (at index build or cache load) so per-keystroke matching does not
/// re-fold them. It remembers the source text and is only used while that text is unchanged. Never
/// serialized; every instance compares equal so it cannot break a derived `PartialEq` on its owner.
#[derive(Clone, Debug, Default)]
pub(crate) struct PrefoldedFields {
    title: Option<(String, FoldedField<'static>)>,
    aliases: Vec<(String, FoldedField<'static>)>,
}

impl PartialEq for PrefoldedFields {
    fn eq(&self, _other: &Self) -> bool {
        true
    }
}

impl PrefoldedFields {
    pub(crate) fn new(title: &str, aliases: &[String]) -> Self {
        Self {
            title: (!title.is_empty()).then(|| (title.to_string(), FoldedField::owned(title))),
            aliases: aliases
                .iter()
                .map(|alias| (alias.clone(), FoldedField::owned(alias)))
                .collect(),
        }
    }

    fn title_for(&self, title: &str) -> Option<&FoldedField<'static>> {
        self.title
            .as_ref()
            .filter(|(source, _)| source == title)
            .map(|(_, field)| field)
    }

    fn alias_for(&self, index: usize, alias: &str) -> Option<&FoldedField<'static>> {
        self.aliases
            .get(index)
            .filter(|(source, _)| source == alias)
            .map(|(_, field)| field)
    }
}

/// A field folded for matching: `text` is what the tier functions scan, `map` (None = identity, the
/// ASCII fast path) turns folded char indices back into original-title indices.
#[derive(Clone, Debug)]
struct FoldedField<'a> {
    text: std::borrow::Cow<'a, str>,
    map: Option<Vec<usize>>,
    original_len: usize,
    words: std::sync::OnceLock<Vec<WordPart>>,
    compact: std::sync::OnceLock<String>,
}

impl<'a> FoldedField<'a> {
    fn new(value: &'a str) -> Self {
        #[cfg(test)]
        bump_fold_builds();
        if value.is_ascii() {
            return Self {
                text: std::borrow::Cow::Borrowed(value),
                map: None,
                original_len: value.len(),
                words: std::sync::OnceLock::new(),
                compact: std::sync::OnceLock::new(),
            };
        }
        let (chars, map) = fold_with_map(value);
        Self {
            text: std::borrow::Cow::Owned(chars.into_iter().collect()),
            map: Some(map),
            original_len: value.chars().count(),
            words: std::sync::OnceLock::new(),
            compact: std::sync::OnceLock::new(),
        }
    }

    /// An owned copy for caching beside the source row (see [`PrefoldedFields`]).
    fn owned(value: &str) -> FoldedField<'static> {
        let field = FoldedField::new(value);
        FoldedField {
            text: std::borrow::Cow::Owned(field.text.into_owned()),
            map: field.map,
            original_len: field.original_len,
            words: field.words,
            compact: field.compact,
        }
    }

    fn compact(&self) -> &str {
        self.compact.get_or_init(|| compact(&self.text))
    }

    fn words(&self) -> &[WordPart] {
        self.words.get_or_init(|| word_parts_of_folded(&self.text))
    }

    /// `[start, len, ...]` spans over folded chars to spans over original chars. A covered folded char
    /// covers its original char plus any stripped combining marks right after it.
    fn to_original(&self, spans: &[usize]) -> Vec<usize> {
        let Some(map) = &self.map else {
            return spans.to_vec();
        };
        let mut ends = vec![self.original_len; map.len()];
        for index in (0..map.len().saturating_sub(1)).rev() {
            ends[index] = if map[index + 1] > map[index] {
                map[index + 1]
            } else {
                ends[index + 1]
            };
        }
        let mut pairs = Vec::new();
        for span in spans.chunks_exact(2) {
            for index in span[0]..(span[0] + span[1]).min(map.len()) {
                pairs.extend([map[index], ends[index].saturating_sub(map[index]).max(1)]);
            }
        }
        merge_highlight_pairs(pairs)
    }
}

pub(crate) fn normalize(value: &str) -> String {
    let trimmed = value.trim();
    let folded: String = if trimmed.is_ascii() {
        trimmed.to_lowercase()
    } else {
        fold_with_map(trimmed)
            .0
            .iter()
            .flat_map(|ch| ch.to_lowercase())
            .collect()
    };
    folded
        .replace(['_', '-', '.', '/', '\\', ':'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

pub(crate) fn query_tokens(query: &str) -> Vec<String> {
    normalize(query)
        .split(' ')
        .filter(|token| !token.is_empty())
        .map(str::to_string)
        .collect()
}

pub(crate) fn full_highlight(value: &str) -> Vec<usize> {
    let len = value.chars().count();
    if len == 0 {
        Vec::new()
    } else {
        vec![0, len]
    }
}

pub(crate) fn acronym(value: &str) -> String {
    word_parts(value)
        .iter()
        .filter_map(|word| word.normalized.chars().next())
        .collect()
}

/// [`best_match_with_aliases`] without aliases: `hidden_values` are secondary terms (keywords, path words).
pub(crate) fn best_match(
    title: &str,
    subtitle: Option<&str>,
    hidden_values: &[String],
    query: &str,
    tokens: &[String],
    allow_fuzzy: bool,
) -> Option<MatchData> {
    best_match_with_aliases(
        title,
        subtitle,
        &[],
        hidden_values,
        query,
        tokens,
        allow_fuzzy,
    )
}

/// Scores each field on its own and returns the best:
/// - `title`: every tier at full score (plus Substring and any-order token tiers, title only).
/// - `aliases`: the same tiers minus Substring/AnyOrder, `ALIAS_PENALTY` lower.
/// - `subtitle` and `hidden_values` (terms, paths): Exact through TokenPrefix only, never above
///   `SECONDARY_CAP`, never fuzzy.
///
/// A small in-tier refinement (under 50 points) orders rows that share a tier.
pub(crate) fn best_match_with_aliases(
    title: &str,
    subtitle: Option<&str>,
    aliases: &[String],
    hidden_values: &[String],
    query: &str,
    tokens: &[String],
    allow_fuzzy: bool,
) -> Option<MatchData> {
    best_match_prefolded(
        title,
        subtitle,
        aliases,
        hidden_values,
        query,
        tokens,
        allow_fuzzy,
        None,
    )
}

/// [`best_match_with_aliases`] reusing a [`PrefoldedFields`] for the title and aliases when it still
/// matches their text.
#[allow(clippy::too_many_arguments)]
pub(crate) fn best_match_prefolded(
    title: &str,
    subtitle: Option<&str>,
    aliases: &[String],
    hidden_values: &[String],
    query: &str,
    tokens: &[String],
    allow_fuzzy: bool,
    prefolded: Option<&PrefoldedFields>,
) -> Option<MatchData> {
    let query = normalize(query);
    if query.is_empty() || tokens.is_empty() {
        return None;
    }

    let mut best: Option<MatchData> = None;

    if !title.is_empty() {
        let tiers: &[MatchTier] = if allow_fuzzy {
            &TITLE_TIERS_FUZZY
        } else {
            &TITLE_TIERS
        };
        let built;
        let field = match prefolded.and_then(|cache| cache.title_for(title)) {
            Some(field) => field,
            None => {
                built = FoldedField::new(title);
                &built
            }
        };
        for &tier in tiers {
            if let Some((highlight_data, refined)) =
                match_display_tier(&field, &query, tokens, tier)
            {
                let score = tier.score() + refined;
                consider(
                    &mut best,
                    MatchData {
                        tier,
                        score,
                        reason: tier.reason(),
                        field: MatchField::Title,
                        highlight_data,
                    },
                );
                break;
            }
        }
    }

    if let Some(subtitle) = subtitle.filter(|value| !value.is_empty()) {
        let field = FoldedField::new(subtitle);
        for tier in CLASSIC_TIERS {
            if let Some((highlight_data, refined)) =
                match_display_tier(&field, &query, tokens, tier)
            {
                let score = secondary_score(tier) + refined;
                consider(
                    &mut best,
                    MatchData {
                        tier,
                        score,
                        reason: tier.reason(),
                        field: MatchField::Subtitle,
                        highlight_data,
                    },
                );
                break;
            }
        }
    }

    for (index, alias) in aliases
        .iter()
        .enumerate()
        .filter(|(_, alias)| !alias.is_empty())
    {
        let tiers: &[MatchTier] = if allow_fuzzy {
            &ALIAS_TIERS_FUZZY
        } else {
            &CLASSIC_TIERS
        };
        let built;
        let field = match prefolded.and_then(|cache| cache.alias_for(index, alias)) {
            Some(field) => field,
            None => {
                built = FoldedField::new(alias);
                &built
            }
        };
        for &tier in tiers {
            if let Some((_, refined)) = match_display_tier(&field, &query, tokens, tier) {
                let score = tier.score() - ALIAS_PENALTY + refined;
                consider(
                    &mut best,
                    MatchData {
                        tier,
                        score,
                        reason: tier.reason(),
                        field: MatchField::Hidden,
                        highlight_data: Vec::new(),
                    },
                );
                break;
            }
        }
    }

    for value in hidden_values {
        for tier in CLASSIC_TIERS {
            if hidden_matches_tier(value, &query, tokens, tier) {
                consider(
                    &mut best,
                    MatchData {
                        tier,
                        score: secondary_score(tier),
                        reason: tier.reason(),
                        field: MatchField::Hidden,
                        highlight_data: Vec::new(),
                    },
                );
                break;
            }
        }
    }

    best
}

const CLASSIC_TIERS: [MatchTier; 4] = [
    MatchTier::Exact,
    MatchTier::Prefix,
    MatchTier::Acronym,
    MatchTier::TokenPrefix,
];
const TITLE_TIERS: [MatchTier; 6] = [
    MatchTier::Exact,
    MatchTier::Prefix,
    MatchTier::Acronym,
    MatchTier::TokenPrefix,
    MatchTier::AnyOrder,
    MatchTier::Substring,
];
const TITLE_TIERS_FUZZY: [MatchTier; 8] = [
    MatchTier::Exact,
    MatchTier::Prefix,
    MatchTier::Acronym,
    MatchTier::TokenPrefix,
    MatchTier::AnyOrder,
    MatchTier::Substring,
    MatchTier::Subsequence,
    MatchTier::EditDistance,
];
const ALIAS_TIERS_FUZZY: [MatchTier; 6] = [
    MatchTier::Exact,
    MatchTier::Prefix,
    MatchTier::Acronym,
    MatchTier::TokenPrefix,
    MatchTier::Subsequence,
    MatchTier::EditDistance,
];

fn consider(best: &mut Option<MatchData>, candidate: MatchData) {
    if best
        .as_ref()
        .is_none_or(|current| candidate.score > current.score)
    {
        *best = Some(candidate);
    }
}

fn secondary_score(tier: MatchTier) -> i32 {
    (tier.score() - SECONDARY_PENALTY).min(SECONDARY_CAP)
}

/// In-tier ordering, at most 40 points: how much of the matched title chunk the query covers (24), how
/// early that chunk is (8), whether the match is one contiguous run (4) and whether it starts a word (4).
fn refinement(value: &str, words: &[WordPart], highlight: &[usize]) -> i32 {
    if highlight.len() < 2 {
        return 0;
    }
    let chars = value.chars().collect::<Vec<_>>();
    let first = highlight[0];
    let matched = highlight.chunks_exact(2).map(|pair| pair[1]).sum::<usize>();

    let mut chunk_index = 0usize;
    let mut chunk = None;
    let mut index = 0usize;
    while index < chars.len() {
        if !chars[index].is_word_char() {
            index += 1;
            continue;
        }
        let start = index;
        while index < chars.len() && chars[index].is_word_char() {
            index += 1;
        }
        if first < index {
            chunk = Some((start, index - start));
            break;
        }
        chunk_index += 1;
    }
    let Some((chunk_start, chunk_len)) = chunk else {
        return 0;
    };

    let coverage = (matched as f64 / chunk_len as f64).min(1.0);
    let coverage_points = (coverage * 8.0).round() as i32 * 3;
    let position_points = match chunk_index {
        0 => 8,
        1 => 6,
        2 => 4,
        3 => 2,
        _ => 0,
    };
    let contiguity_points = match highlight.len() / 2 {
        1 => 4,
        2 => 2,
        _ => 0,
    };
    let word_start_points = if first == chunk_start || words.iter().any(|word| word.start == first)
    {
        4
    } else {
        0
    };
    coverage_points + position_points + contiguity_points + word_start_points
}

fn hidden_matches_tier(value: &str, query: &str, tokens: &[String], tier: MatchTier) -> bool {
    let normalized = normalize(value);
    if normalized.is_empty() {
        return false;
    }
    match tier {
        MatchTier::Exact => normalized == query,
        MatchTier::Prefix => normalized.starts_with(query),
        MatchTier::Acronym => !acronym(value).is_empty() && acronym(value) == query,
        MatchTier::TokenPrefix => token_prefix_positions(&word_parts(value), tokens).is_some(),
        // Secondary fields (terms, paths) are never matched loosely.
        MatchTier::AnyOrder
        | MatchTier::Substring
        | MatchTier::Subsequence
        | MatchTier::EditDistance => false,
    }
}

/// Matches one field after folding it. Returns spans over the ORIGINAL chars plus the in-tier refinement.
fn match_display_tier(
    field: &FoldedField,
    query: &str,
    tokens: &[String],
    tier: MatchTier,
) -> Option<(Vec<usize>, i32)> {
    let spans = match_folded_tier(field, query, tokens, tier)?;
    let refined = refinement(&field.text, field.words(), &spans);
    Some((field.to_original(&spans), refined))
}

fn match_folded_tier(
    field: &FoldedField,
    query: &str,
    tokens: &[String],
    tier: MatchTier,
) -> Option<Vec<usize>> {
    let value: &str = &field.text;
    match tier {
        MatchTier::Exact => {
            // Separator-free comparison too, so `wifi` is exact for `Wi-Fi`.
            if field.compact() == compact(query) {
                Some(vec![0, value.chars().count()])
            } else {
                None
            }
        }
        MatchTier::Prefix => {
            prefix_positions(value, query).or_else(|| compact_prefix_positions(value, query))
        }
        MatchTier::Acronym => acronym_positions(field.words(), query),
        MatchTier::TokenPrefix => token_prefix_positions(field.words(), tokens),
        MatchTier::AnyOrder => any_order_positions(field.words(), tokens),
        MatchTier::Substring => substring_positions(value, query),
        MatchTier::Subsequence => subsequence_positions(value, query),
        MatchTier::EditDistance => edit_distance_positions(field, query, tokens),
    }
}

fn prefix_positions(value: &str, query: &str) -> Option<Vec<usize>> {
    let chars = value.chars().collect::<Vec<_>>();
    let query_chars = query
        .chars()
        .filter(|ch| !ch.is_whitespace())
        .collect::<Vec<_>>();
    let mut start = None;
    let mut matched = 0usize;

    for (index, ch) in chars.iter().enumerate() {
        if !ch.is_word_char() {
            if matched == 0 {
                continue;
            }
            break;
        }
        let normalized = lower_char(*ch);
        if matched >= query_chars.len() || normalized != query_chars[matched] {
            if matched == 0 {
                return None;
            }
            break;
        }
        start.get_or_insert(index);
        matched += 1;
        if matched == query_chars.len() {
            break;
        }
    }

    match (start, matched == query_chars.len()) {
        (Some(start), true) => Some(vec![start, matched]),
        _ => None,
    }
}

/// Prefix ignoring separators on both sides (`wifi` against `Wi-Fi Settings`).
fn compact_prefix_positions(value: &str, query: &str) -> Option<Vec<usize>> {
    let query_chars = query
        .chars()
        .filter(|ch| ch.is_word_char())
        .collect::<Vec<_>>();
    if query_chars.is_empty() {
        return None;
    }
    let indexed = value
        .chars()
        .enumerate()
        .filter(|(_, ch)| ch.is_word_char())
        .take(query_chars.len())
        .collect::<Vec<_>>();
    if indexed.len() != query_chars.len()
        || indexed
            .iter()
            .zip(&query_chars)
            .any(|((_, left), right)| lower_char(*left) != *right)
    {
        return None;
    }
    Some(merge_highlight_pairs(
        indexed
            .iter()
            .flat_map(|(index, _)| [*index, 1usize])
            .collect(),
    ))
}

fn acronym_positions(words: &[WordPart], query: &str) -> Option<Vec<usize>> {
    if words.is_empty() {
        return None;
    }
    let query_chars = query.chars().collect::<Vec<_>>();
    if query_chars.len() != words.len().min(query_chars.len()) {
        let actual = words
            .iter()
            .filter_map(|word| word.normalized.chars().next())
            .collect::<String>();
        if actual != query {
            return None;
        }
    }
    let actual = words
        .iter()
        .filter_map(|word| word.normalized.chars().next())
        .collect::<String>();
    if actual != query {
        return None;
    }
    Some(
        words
            .iter()
            .flat_map(|word| [word.start, 1usize])
            .collect::<Vec<_>>(),
    )
}

fn token_prefix_positions(words: &[WordPart], tokens: &[String]) -> Option<Vec<usize>> {
    if words.is_empty() {
        return None;
    }
    let mut cursor = 0usize;
    let mut positions = Vec::new();

    for token in tokens {
        let mut matched = None;
        for start_index in cursor..words.len() {
            if words[start_index].normalized.starts_with(token) {
                matched = Some((
                    start_index + 1,
                    vec![words[start_index].start, token.chars().count()],
                ));
                break;
            }

            if let Some(group_match) = initials_group_positions(&words, start_index, token) {
                matched = Some((group_match.0, group_match.1));
                break;
            }
        }

        let Some((next_cursor, segment_positions)) = matched else {
            return None;
        };
        cursor = next_cursor;
        positions.extend(segment_positions);
    }

    Some(merge_highlight_pairs(positions))
}

/// Every token starts a distinct word, in any order (`plan quarterly` finds `Quarterly Plan`).
fn any_order_positions(words: &[WordPart], tokens: &[String]) -> Option<Vec<usize>> {
    if tokens.len() < 2 {
        return None;
    }
    if words.len() < tokens.len() {
        return None;
    }
    let mut used = vec![false; words.len()];
    let mut positions = Vec::new();
    for token in tokens {
        let pick = words
            .iter()
            .enumerate()
            .find(|(index, word)| !used[*index] && word.normalized == *token)
            .or_else(|| {
                words
                    .iter()
                    .enumerate()
                    .find(|(index, word)| !used[*index] && word.normalized.starts_with(token))
            })?;
        used[pick.0] = true;
        positions.extend([pick.1.start, token.chars().count()]);
    }
    Some(merge_highlight_pairs(positions))
}

/// The query, ignoring separators, appears contiguously inside the title (`code` in `barcode`).
fn substring_positions(value: &str, query: &str) -> Option<Vec<usize>> {
    let query_chars = query
        .chars()
        .filter(|ch| ch.is_word_char())
        .collect::<Vec<_>>();
    if query_chars.len() < SUBSTRING_MIN_CHARS {
        return None;
    }
    let indexed = value
        .chars()
        .enumerate()
        .filter(|(_, ch)| ch.is_word_char())
        .map(|(index, ch)| (index, ch.to_lowercase().next().unwrap_or(ch)))
        .collect::<Vec<_>>();
    if indexed.len() < query_chars.len() {
        return None;
    }
    let start = (0..=indexed.len() - query_chars.len()).find(|start| {
        indexed[*start..*start + query_chars.len()]
            .iter()
            .zip(&query_chars)
            .all(|((_, left), right)| left == right)
    })?;
    Some(merge_highlight_pairs(
        indexed[start..start + query_chars.len()]
            .iter()
            .flat_map(|(index, _)| [*index, 1usize])
            .collect(),
    ))
}

fn initials_group_positions(
    words: &[WordPart],
    start_index: usize,
    token: &str,
) -> Option<(usize, Vec<usize>)> {
    if token.chars().count() < 2 {
        return None;
    }
    let mut initials = String::new();
    let mut positions = Vec::new();

    for (index, word) in words.iter().enumerate().skip(start_index) {
        let Some(ch) = word.normalized.chars().next() else {
            continue;
        };
        initials.push(ch);
        positions.extend([word.start, 1usize]);
        if initials == token {
            return Some((index + 1, positions));
        }
        if !token.starts_with(&initials) {
            return None;
        }
    }

    None
}

fn subsequence_positions(value: &str, query: &str) -> Option<Vec<usize>> {
    let query_chars = query
        .chars()
        .filter(|ch| !ch.is_whitespace())
        .collect::<Vec<_>>();
    if query_chars.len() < 3 {
        return None;
    }

    let mut matched_positions = Vec::new();
    let mut query_index = 0usize;
    for (index, ch) in value.chars().enumerate() {
        if !ch.is_word_char() {
            continue;
        }
        if query_index < query_chars.len() && lower_char(ch) == query_chars[query_index] {
            matched_positions.push(index);
            query_index += 1;
            if query_index == query_chars.len() {
                break;
            }
        }
    }

    if query_index != query_chars.len() {
        return None;
    }

    Some(merge_highlight_pairs(
        matched_positions
            .into_iter()
            .flat_map(|index| [index, 1usize])
            .collect(),
    ))
}

/// Typo tolerance (ACC-06): every query token must match some title word within its edit budget (0 edits
/// under 4 chars, 1 for 4-6, 2 from 7; chars, not bytes), or the whole compacted query must match the
/// whole compacted title within the budget of the query. Distances are OSA (a swap costs one edit).
fn edit_distance_positions(
    field: &FoldedField,
    query: &str,
    tokens: &[String],
) -> Option<Vec<usize>> {
    let words = field.words();
    if !words.is_empty() {
        let mut used = vec![false; words.len()];
        let mut positions = Vec::new();
        let mut all = true;
        for token in tokens {
            let token_len = token.chars().count();
            let budget = max_edit_distance(token_len);
            let pick = words.iter().enumerate().find(|(index, word)| {
                if used[*index] {
                    return false;
                }
                if word.normalized.starts_with(token.as_str()) {
                    return true;
                }
                if budget == 0 || (word.end - word.start).abs_diff(token_len) > budget {
                    return false;
                }
                let word_chars = word.normalized.chars().collect::<Vec<_>>();
                let token_chars = token.chars().collect::<Vec<_>>();
                osa_distance(&word_chars, &token_chars) <= budget
            });
            let Some((index, word)) = pick else {
                all = false;
                break;
            };
            used[index] = true;
            positions.extend([word.start, word.end - word.start]);
        }
        if all {
            return Some(merge_highlight_pairs(positions));
        }
    }

    let left = field.compact().chars().collect::<Vec<_>>();
    let right = compact(query).chars().collect::<Vec<_>>();
    if left.len().abs_diff(right.len()) > 2 {
        return None;
    }
    if left.is_empty() || right.is_empty() {
        return None;
    }
    let budget = max_edit_distance(right.len());
    if budget > 0
        && left.len().abs_diff(right.len()) <= budget
        && osa_distance(&left, &right) <= budget
    {
        Some(vec![0, field.text.chars().count()])
    } else {
        None
    }
}

fn max_edit_distance(query_chars: usize) -> usize {
    match query_chars {
        0..=3 => 0,
        4..=6 => 1,
        _ => 2,
    }
}

/// Optimal string alignment distance: insert, delete, substitute and adjacent transposition cost 1.
fn osa_distance(left: &[char], right: &[char]) -> usize {
    let width = right.len() + 1;
    let mut rows = [
        vec![0usize; width],
        (0..width).collect::<Vec<_>>(),
        vec![0usize; width],
    ];
    for (i, left_char) in left.iter().enumerate() {
        let (before, rest) = rows.split_at_mut(2);
        let (two_back, one_back) = (&before[0], &before[1]);
        let current = &mut rest[0];
        current[0] = i + 1;
        for (j, right_char) in right.iter().enumerate() {
            let cost = usize::from(left_char != right_char);
            let mut best = (one_back[j + 1] + 1)
                .min(current[j] + 1)
                .min(one_back[j] + cost);
            if i > 0 && j > 0 && *left_char == right[j - 1] && left[i - 1] == *right_char {
                best = best.min(two_back[j - 1] + 1);
            }
            current[j + 1] = best;
        }
        rows.rotate_left(1);
    }
    rows[1][right.len()]
}

fn compact(value: &str) -> String {
    normalize(value)
        .chars()
        .filter(|ch| !ch.is_whitespace())
        .collect()
}

/// Unicode lowercase that stays one char per char, so highlight offsets keep pointing into the original
/// title (`İ` lowercases to several chars; only the first is kept).
fn lower_char(ch: char) -> char {
    ch.to_lowercase().next().unwrap_or(ch)
}

fn merge_highlight_pairs(pairs: Vec<usize>) -> Vec<usize> {
    let mut ranges = pairs
        .chunks_exact(2)
        .map(|pair| (pair[0], pair[0] + pair[1]))
        .collect::<Vec<_>>();
    if ranges.is_empty() {
        return Vec::new();
    }
    ranges.sort_unstable_by_key(|range| range.0);

    let mut merged = Vec::new();
    let mut current = ranges[0];
    for range in ranges.into_iter().skip(1) {
        if range.0 <= current.1 {
            current.1 = current.1.max(range.1);
        } else {
            merged.extend([current.0, current.1 - current.0]);
            current = range;
        }
    }
    merged.extend([current.0, current.1 - current.0]);
    merged
}

/// Words of an arbitrary (unfolded) value.
fn word_parts(value: &str) -> Vec<WordPart> {
    if value.is_ascii() {
        word_parts_of_folded(value)
    } else {
        word_parts_of_folded(&fold_with_map(value).0.into_iter().collect::<String>())
    }
}

/// Words of text that is already folded (indices are folded-char indices).
fn word_parts_of_folded(value: &str) -> Vec<WordPart> {
    let chars = value.chars().collect::<Vec<_>>();
    let mut parts = Vec::new();
    let mut index = 0usize;
    while index < chars.len() {
        while index < chars.len() && !chars[index].is_word_char() {
            index += 1;
        }
        if index >= chars.len() {
            break;
        }
        let start = index;
        index += 1;
        while index < chars.len() && chars[index].is_word_char() && !is_word_boundary(&chars, index)
        {
            index += 1;
        }
        parts.push(WordPart {
            start,
            end: index,
            normalized: chars[start..index]
                .iter()
                .map(|ch| lower_char(*ch))
                .collect(),
        });
    }
    parts
}

/// Inside an alphanumeric run, a new word starts at a lower-to-upper step (`PowerShell`), at the last
/// capital before a lowercase one (`HTMLParser`), and where letters meet digits (`Python312`).
fn is_word_boundary(chars: &[char], index: usize) -> bool {
    let previous = chars[index - 1];
    let current = chars[index];
    if previous.is_lowercase() && current.is_uppercase() {
        return true;
    }
    if previous.is_uppercase()
        && current.is_uppercase()
        && chars.get(index + 1).is_some_and(|next| next.is_lowercase())
    {
        return true;
    }
    previous.is_numeric() != current.is_numeric()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_prefix_matches_multi_word_abbreviation_groups() {
        let tokens = query_tokens("vs code");
        let matched = best_match("Visual Studio Code", None, &[], "vs code", &tokens, true)
            .expect("token-prefix match");

        assert_eq!(matched.tier, MatchTier::TokenPrefix);
        assert_eq!(matched.highlight_data, vec![0, 1, 7, 1, 14, 4]);
    }

    #[test]
    fn subsequence_matches_short_launcher_style_abbreviation() {
        let tokens = query_tokens("sptfy");
        let matched =
            best_match("Spotify", None, &[], "sptfy", &tokens, true).expect("subsequence match");

        assert_eq!(matched.tier, MatchTier::Subsequence);
        assert_eq!(matched.highlight_data, vec![0, 2, 3, 1, 5, 2]);
    }

    #[test]
    fn small_edit_distance_is_bounded() {
        let tokens = query_tokens("spitify");
        let matched = best_match("Spotify", None, &[], "spitify", &tokens, true)
            .expect("edit-distance match");

        assert_eq!(matched.tier, MatchTier::EditDistance);
    }
}
