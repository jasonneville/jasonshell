//! Pure clustering, topic tagging and the Top stories order. No network, no state, no clock: callers pass `now_ms`.
//! Plan sections 5.6 and 6.6.

use super::outlets::NewsTopic;
use std::collections::{BTreeSet, HashMap};
use unicode_normalization::char::is_combining_mark;
use unicode_normalization::UnicodeNormalization;

pub(crate) const JACCARD_MIN: f64 = 0.35;
pub(crate) const MIN_SHARED_TOKENS: usize = 2;
pub(crate) const WINDOW_MS: i64 = 36 * 3_600_000;
pub(crate) const MAX_CLUSTER_MEMBERS: usize = 12;
const MIN_TOKEN_CHARS: usize = 3;

const STOPWORDS: &[&str] = &[
    "the", "and", "for", "with", "from", "that", "this", "have", "has", "had", "are", "was",
    "were", "will", "would", "could", "should", "about", "after", "before", "over", "into", "out",
    "says", "say", "said", "amid", "more", "than", "what", "when", "who", "why", "how", "its",
    "their", "they", "his", "her", "you", "your", "not", "but", "can", "may", "just", "now", "top",
    "live", "update", "updates", "watch", "video", "photos", "all", "new", "get", "gets", "off",
    "one",
];

/// Lowercased, accent-folded title tokens: punctuation split, stopwords and tokens shorter than 3 characters dropped,
/// a trailing `s` stripped; sorted and unique.
pub(crate) fn tokenize(title: &str) -> Vec<String> {
    let folded: String = title
        .to_lowercase()
        .nfd()
        .filter(|ch| !is_combining_mark(*ch))
        .collect();
    let mut tokens = BTreeSet::new();
    for word in folded.split(|ch: char| !ch.is_alphanumeric()) {
        if word.chars().count() < MIN_TOKEN_CHARS || STOPWORDS.contains(&word) {
            continue;
        }
        let stem = match word.strip_suffix('s') {
            Some(stem) if stem.chars().count() >= MIN_TOKEN_CHARS => stem,
            _ => word,
        };
        tokens.insert(stem.to_owned());
    }
    tokens.into_iter().collect()
}

/// Intersection size of two sorted unique token lists.
pub(crate) fn shared(a: &[String], b: &[String]) -> usize {
    let (mut i, mut j, mut count) = (0, 0, 0);
    while i < a.len() && j < b.len() {
        match a[i].cmp(&b[j]) {
            std::cmp::Ordering::Equal => {
                count += 1;
                i += 1;
                j += 1;
            }
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
        }
    }
    count
}

pub(crate) fn jaccard(a: &[String], b: &[String]) -> f64 {
    let both = shared(a, b);
    let either = a.len() + b.len() - both;
    if either == 0 {
        0.0
    } else {
        both as f64 / either as f64
    }
}

/// What the clusterer needs of one story.
#[derive(Debug, Clone)]
pub(crate) struct Item {
    pub id: String,
    pub outlet: String,
    pub published_ms: i64,
    pub tokens: Vec<String>,
}

/// One cluster: `members` are indices into the input, newest first; `lead` is one of them.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Group {
    pub lead: usize,
    pub members: Vec<usize>,
    pub outlet_count: usize,
}

fn similar(a: &Item, b: &Item) -> bool {
    (a.published_ms - b.published_ms).abs() <= WINDOW_MS
        && shared(&a.tokens, &b.tokens) >= MIN_SHARED_TOKENS
        && jaccard(&a.tokens, &b.tokens) >= JACCARD_MIN
}

fn find(parent: &mut [usize], mut node: usize) -> usize {
    while parent[node] != node {
        parent[node] = parent[parent[node]];
        node = parent[node];
    }
    node
}

fn newest_first(items: &[Item], a: usize, b: usize) -> std::cmp::Ordering {
    items[b]
        .published_ms
        .cmp(&items[a].published_ms)
        .then_with(|| items[a].id.cmp(&items[b].id))
}

fn choose_lead(items: &[Item], members: &[usize]) -> usize {
    let score = |index: usize| -> f64 {
        members
            .iter()
            .filter(|other| **other != index)
            .map(|other| jaccard(&items[index].tokens, &items[*other].tokens))
            .sum()
    };
    members
        .iter()
        .copied()
        .max_by(|a, b| {
            score(*a)
                .partial_cmp(&score(*b))
                .unwrap_or(std::cmp::Ordering::Equal)
                // Ties go to the newest, then to the smaller id (max_by keeps the later of equals, so reverse).
                .then_with(|| newest_first(items, *b, *a))
        })
        .unwrap_or(members[0])
}

/// Groups similar stories (union-find over all pairs; O(n squared) on at most 300 items). A group over 12 members is
/// split newest-first into chunks of 12. Output is ordered by the newest member, newest first.
pub(crate) fn cluster(items: &[Item]) -> Vec<Group> {
    let mut parent: Vec<usize> = (0..items.len()).collect();
    for i in 0..items.len() {
        for j in (i + 1)..items.len() {
            if similar(&items[i], &items[j]) {
                let (a, b) = (find(&mut parent, i), find(&mut parent, j));
                if a != b {
                    parent[b.max(a)] = b.min(a);
                }
            }
        }
    }
    let mut components: HashMap<usize, Vec<usize>> = HashMap::new();
    for index in 0..items.len() {
        let root = find(&mut parent, index);
        components.entry(root).or_default().push(index);
    }
    let mut groups = Vec::new();
    for (_, mut members) in components {
        members.sort_by(|a, b| newest_first(items, *a, *b));
        for chunk in members.chunks(MAX_CLUSTER_MEMBERS) {
            let outlets: BTreeSet<&str> = chunk.iter().map(|i| items[*i].outlet.as_str()).collect();
            groups.push(Group {
                lead: choose_lead(items, chunk),
                members: chunk.to_vec(),
                outlet_count: outlets.len(),
            });
        }
    }
    groups.sort_by(|a, b| newest_first(items, a.members[0], b.members[0]));
    groups
}

// ---- topic tagging -----------------------------------------------------------------------------------

/// Keyword table for stories of general feeds. Checked in this order; the topic with most hits wins, the earlier row
/// wins a tie; no hit is `world`.
const KEYWORDS: &[(NewsTopic, &[&str])] = &[
    (
        NewsTopic::Space,
        &[
            "nasa",
            "spacex",
            "rocket",
            "orbit",
            "satellite",
            "astronaut",
            "moon",
            "mars",
            "telescope",
            "asteroid",
            "comet",
            "galaxy",
            "esa",
            "spacecraft",
            "launch",
        ],
    ),
    (
        NewsTopic::Climate,
        &[
            "climate",
            "emission",
            "carbon",
            "wildfire",
            "flood",
            "heatwave",
            "drought",
            "renewable",
            "warming",
            "biodiversity",
            "deforestation",
            "cop30",
            "cop31",
        ],
    ),
    (
        NewsTopic::Health,
        &[
            "health", "hospital", "cancer", "vaccine", "virus", "nhs", "disease", "doctor",
            "patient", "drug", "covid", "medical", "surgery", "mental", "outbreak",
        ],
    ),
    (
        NewsTopic::Tech,
        &[
            "ai",
            "google",
            "apple",
            "microsoft",
            "meta",
            "openai",
            "software",
            "cyber",
            "hack",
            "chip",
            "robot",
            "smartphone",
            "internet",
            "tech",
            "amazon",
            "tesla",
            "app",
            "algorithm",
            "chatbot",
            "data",
            "online",
        ],
    ),
    (
        NewsTopic::Science,
        &[
            "scientist",
            "research",
            "study",
            "species",
            "physics",
            "dinosaur",
            "fossil",
            "genome",
            "quantum",
            "biology",
            "chemistry",
            "archaeolog",
            "discovery",
        ],
    ),
    (
        NewsTopic::Sports,
        &[
            "football",
            "soccer",
            "cricket",
            "tennis",
            "olympic",
            "league",
            "cup",
            "match",
            "goal",
            "nba",
            "nfl",
            "golf",
            "rugby",
            "formula",
            "champion",
            "coach",
            "premier",
            "fifa",
            "sport",
            "wimbledon",
            "tournament",
        ],
    ),
    (
        NewsTopic::Business,
        &[
            "economy",
            "inflation",
            "market",
            "stock",
            "bank",
            "share",
            "trade",
            "tariff",
            "profit",
            "company",
            "earning",
            "job",
            "budget",
            "finance",
            "oil",
            "price",
            "tax",
            "rate",
        ],
    ),
];

/// Folded words with a trailing `s` stripped, no length or stopword filter (so `AI` counts).
fn keyword_stems(text: &str) -> BTreeSet<String> {
    text.to_lowercase()
        .nfd()
        .filter(|ch| !is_combining_mark(*ch))
        .collect::<String>()
        .split(|ch: char| !ch.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(|word| match word.strip_suffix('s') {
            Some(stem) if stem.chars().count() >= MIN_TOKEN_CHARS => stem.to_owned(),
            _ => word.to_owned(),
        })
        .collect()
}

/// The topic of a story from a general feed: keyword hits on the title (two points) and the summary (one point).
pub(crate) fn tag_topic(title: &str, summary: &str) -> NewsTopic {
    let title_tokens = keyword_stems(title);
    let summary_tokens = keyword_stems(summary);
    let mut best: Option<(NewsTopic, usize)> = None;
    for (topic, words) in KEYWORDS {
        let stems: Vec<String> = words.iter().flat_map(|word| keyword_stems(word)).collect();
        let in_title = stems
            .iter()
            .filter(|stem| title_tokens.contains(stem.as_str()))
            .count();
        let in_summary = stems
            .iter()
            .filter(|stem| summary_tokens.contains(stem.as_str()))
            .count();
        let score = in_title * 2 + in_summary;
        if score > 0 && best.is_none_or(|(_, top)| score > top) {
            best = Some((*topic, score));
        }
    }
    best.map_or(NewsTopic::World, |(topic, _)| topic)
}

// ---- Top stories ------------------------------------------------------------------------------------

const HOUR_MS: f64 = 3_600_000.0;

/// `0.5 ^ (ageHours / 12)`; a story from the future counts as brand new.
pub(crate) fn recency(age_ms: i64) -> f64 {
    0.5_f64.powf((age_ms.max(0) as f64 / HOUR_MS) / 12.0)
}

/// `min(1, (distinctOutlets - 1) / 5)`.
pub(crate) fn popularity(outlet_count: usize) -> f64 {
    (outlet_count.saturating_sub(1) as f64 / 5.0).min(1.0)
}

/// `recency * (0.4 + pop)`.
pub(crate) fn base_score(age_ms: i64, outlet_count: usize) -> f64 {
    recency(age_ms) * (0.4 + popularity(outlet_count))
}

/// Top stories score: `base * (1 + 0.15 * (clusterSize - 1))`. Never personalised.
pub(crate) fn top_score(age_ms: i64, outlet_count: usize, cluster_size: usize) -> f64 {
    base_score(age_ms, outlet_count) * (1.0 + 0.15 * cluster_size.saturating_sub(1) as f64)
}
