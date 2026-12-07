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

pub(crate) fn normalize(value: &str) -> String {
    value
        .trim()
        .to_lowercase()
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
        for &tier in tiers {
            if let Some(highlight_data) = match_display_tier(title, &query, tokens, tier) {
                let score = tier.score() + refinement(title, &highlight_data);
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
        for tier in CLASSIC_TIERS {
            if let Some(highlight_data) = match_display_tier(subtitle, &query, tokens, tier) {
                let score = secondary_score(tier) + refinement(subtitle, &highlight_data);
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

    for alias in aliases.iter().filter(|alias| !alias.is_empty()) {
        let tiers: &[MatchTier] = if allow_fuzzy {
            &ALIAS_TIERS_FUZZY
        } else {
            &CLASSIC_TIERS
        };
        for &tier in tiers {
            if let Some(highlight_data) = match_display_tier(alias, &query, tokens, tier) {
                let score = tier.score() - ALIAS_PENALTY + refinement(alias, &highlight_data);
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
fn refinement(value: &str, highlight: &[usize]) -> i32 {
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
        if !chars[index].is_alphanumeric() {
            index += 1;
            continue;
        }
        let start = index;
        while index < chars.len() && chars[index].is_alphanumeric() {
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
    let word_start_points =
        if first == chunk_start || word_parts(value).iter().any(|word| word.start == first) {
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
        MatchTier::TokenPrefix => token_prefix_positions(value, tokens).is_some(),
        // Secondary fields (terms, paths) are never matched loosely.
        MatchTier::AnyOrder
        | MatchTier::Substring
        | MatchTier::Subsequence
        | MatchTier::EditDistance => false,
    }
}

fn match_display_tier(
    value: &str,
    query: &str,
    tokens: &[String],
    tier: MatchTier,
) -> Option<Vec<usize>> {
    match tier {
        MatchTier::Exact => {
            // Separator-free comparison too, so `wifi` is exact for `Wi-Fi`.
            if normalize(value) == query || compact(value) == compact(query) {
                Some(vec![0, value.chars().count()])
            } else {
                None
            }
        }
        MatchTier::Prefix => {
            prefix_positions(value, query).or_else(|| compact_prefix_positions(value, query))
        }
        MatchTier::Acronym => acronym_positions(value, query),
        MatchTier::TokenPrefix => token_prefix_positions(value, tokens),
        MatchTier::AnyOrder => any_order_positions(value, tokens),
        MatchTier::Substring => substring_positions(value, query),
        MatchTier::Subsequence => subsequence_positions(value, query),
        MatchTier::EditDistance => {
            if bounded_edit_distance_match(value, query) {
                Some(vec![0, value.chars().count()])
            } else {
                None
            }
        }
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
        if !ch.is_alphanumeric() {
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
        .filter(|ch| ch.is_alphanumeric())
        .collect::<Vec<_>>();
    if query_chars.is_empty() {
        return None;
    }
    let indexed = value
        .chars()
        .enumerate()
        .filter(|(_, ch)| ch.is_alphanumeric())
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

fn acronym_positions(value: &str, query: &str) -> Option<Vec<usize>> {
    let words = word_parts(value);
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

fn token_prefix_positions(value: &str, tokens: &[String]) -> Option<Vec<usize>> {
    let words = word_parts(value);
    if words.is_empty() {
        return None;
    }
    let mut cursor = 0usize;
    let mut positions = Vec::new();

    for token in tokens {
        let mut matched = None;
        for start_index in cursor..words.len() {
            if words[start_index].normalized.starts_with(token) {
                matched = Some((start_index + 1, vec![words[start_index].start, token.len()]));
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
fn any_order_positions(value: &str, tokens: &[String]) -> Option<Vec<usize>> {
    if tokens.len() < 2 {
        return None;
    }
    let words = word_parts(value);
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
        .filter(|ch| ch.is_alphanumeric())
        .collect::<Vec<_>>();
    if query_chars.len() < SUBSTRING_MIN_CHARS {
        return None;
    }
    let indexed = value
        .chars()
        .enumerate()
        .filter(|(_, ch)| ch.is_alphanumeric())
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
    if token.len() < 2 {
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
        if !ch.is_alphanumeric() {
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

fn bounded_edit_distance_match(value: &str, query: &str) -> bool {
    let left = compact(value);
    let right = compact(query);
    if left.is_empty() || right.is_empty() {
        return false;
    }
    let threshold = max_edit_distance(right.chars().count());
    if left.len().abs_diff(right.len()) > threshold {
        return false;
    }
    bounded_levenshtein(&left, &right, threshold).is_some()
}

fn max_edit_distance(query_len: usize) -> usize {
    if query_len >= 7 {
        2
    } else {
        1
    }
}

fn bounded_levenshtein(left: &str, right: &str, threshold: usize) -> Option<usize> {
    let left_chars = left.chars().collect::<Vec<_>>();
    let right_chars = right.chars().collect::<Vec<_>>();
    let mut previous = (0..=right_chars.len()).collect::<Vec<_>>();
    let mut current = vec![0usize; right_chars.len() + 1];

    for (left_index, left_char) in left_chars.iter().enumerate() {
        current[0] = left_index + 1;
        let mut row_min = current[0];
        for (right_index, right_char) in right_chars.iter().enumerate() {
            let substitution_cost = usize::from(left_char != right_char);
            current[right_index + 1] = (previous[right_index + 1] + 1)
                .min(current[right_index] + 1)
                .min(previous[right_index] + substitution_cost);
            row_min = row_min.min(current[right_index + 1]);
        }
        if row_min > threshold {
            return None;
        }
        previous.clone_from_slice(&current);
    }

    let distance = previous[right_chars.len()];
    if distance <= threshold {
        Some(distance)
    } else {
        None
    }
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

fn word_parts(value: &str) -> Vec<WordPart> {
    let chars = value.chars().collect::<Vec<_>>();
    let mut parts = Vec::new();
    let mut index = 0usize;
    while index < chars.len() {
        while index < chars.len() && !chars[index].is_alphanumeric() {
            index += 1;
        }
        if index >= chars.len() {
            break;
        }
        let start = index;
        index += 1;
        while index < chars.len()
            && chars[index].is_alphanumeric()
            && !is_word_boundary(&chars, index)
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
