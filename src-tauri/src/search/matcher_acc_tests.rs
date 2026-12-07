//! Matcher-level accuracy tests for the search speed/accuracy audit (ACC-01, ACC-02, ACC-04, ACC-05).
//! Wired in `search/mod.rs` as `#[cfg(test)] mod matcher_acc_tests;`.
//!
//! These pin observable contracts of `matcher::best_match` without naming any new tier: a substring or
//! any-order hit is asserted by "found, in the title field, scoring below the in-order token-prefix tier".

use super::matcher::{best_match, query_tokens, MatchData, MatchField, MatchTier};

fn title_match(title: &str, query: &str, allow_fuzzy: bool) -> Option<MatchData> {
    let tokens = query_tokens(query);
    best_match(title, None, &[], query, &tokens, allow_fuzzy)
}

fn with_hidden(title: &str, hidden: &[&str], query: &str) -> Option<MatchData> {
    let tokens = query_tokens(query);
    let hidden = hidden
        .iter()
        .map(|value| (*value).to_string())
        .collect::<Vec<_>>();
    best_match(title, None, &hidden, query, &tokens, true)
}

#[test]
fn camel_case_word_inside_title_matches_title_field_with_exact_span() {
    let matched = title_match("Q3_FinalReport", "report", false)
        .expect("`report` must match the CamelCase word in Q3_FinalReport");
    assert_eq!(matched.field, MatchField::Title);
    assert_eq!(matched.highlight_data, vec![8, 6]);
}

#[test]
fn camel_case_initials_match_powershell_and_powertoys() {
    for (title, query) in [("PowerShell", "ps"), ("PowerToys", "pt")] {
        let matched = title_match(title, query, true)
            .unwrap_or_else(|| panic!("`{query}` must find CamelCase title {title}"));
        assert_eq!(matched.field, MatchField::Title, "{title}/{query}");
    }
}

#[test]
fn digit_boundary_splits_words() {
    let matched = title_match("Python312", "312", false)
        .expect("`312` must match after the letter/digit boundary in Python312");
    assert_eq!(matched.field, MatchField::Title);
    let matched =
        title_match("Q3_FinalReport", "final", false).expect("`final` after digit+underscore");
    assert_eq!(matched.field, MatchField::Title);
}

#[test]
fn mid_word_substring_is_a_title_hit_below_token_prefix() {
    let matched = title_match("Wireless Display Adapter", "play", false)
        .expect("`play` is a plain substring of the title and must match for every provider");
    assert_eq!(matched.field, MatchField::Title);
    assert!(
        matched.score < MatchTier::TokenPrefix.score(),
        "substring must rank below a word-start match, got {}",
        matched.score
    );
}

#[test]
fn tokens_match_in_any_order_but_below_in_order() {
    let in_order = title_match("Quarterly Plan", "quarterly plan", false).expect("in-order");
    let swapped = title_match("Quarterly Plan", "plan quarterly", false)
        .expect("`plan quarterly` must find `Quarterly Plan`");
    assert_eq!(swapped.field, MatchField::Title);
    assert!(
        swapped.score < in_order.score,
        "out-of-order ({}) must score below in-order ({})",
        swapped.score,
        in_order.score
    );
}

#[test]
fn hidden_or_path_hit_never_reaches_title_exact_or_prefix_scores() {
    let hidden = [
        r"C:\WINDOWS\system32\cmd.exe",
        "windows",
        "system32",
        "cmd",
        "exe",
        "command",
        "prompt",
    ];
    let hit = with_hidden("Command Prompt", &hidden, "windows");
    let title_exact = title_match("Windows", "windows", true).expect("exact title");
    if let Some(hit) = hit {
        assert!(
            hit.score < title_exact.score && hit.score <= MatchTier::TokenPrefix.score(),
            "a path/term word scored {} (tier {:?}) like a title hit ({})",
            hit.score,
            hit.tier,
            title_exact.score
        );
    }
}

#[test]
fn alias_hit_scores_below_the_same_title_hit() {
    let aliased = with_hidden("Visual Studio Code", &["code"], "code");
    let title = title_match("Code", "code", true).expect("title exact");
    if let Some(aliased_hit) = aliased {
        assert!(
            aliased_hit.score <= title.score,
            "alias/term must not outscore a real title"
        );
    }
}

#[test]
fn fuzzy_subsequence_does_not_run_against_install_paths() {
    let hidden = [
        r"C:\Users\jason\AppData\Roaming\Spotify\Spotify.exe",
        "spotify",
    ];
    let hit = with_hidden("Spotify", &hidden, "paint");
    assert!(
        hit.is_none(),
        "`paint` must not match Spotify through scattered path letters, got {hit:?}"
    );
}

#[test]
fn in_tier_refinement_prefers_shorter_better_coverage_title() {
    let toys = title_match("PowerToys", "pow", true).expect("PowerToys");
    let point = title_match("PowerPoint", "pow", true).expect("PowerPoint");
    assert!(
        toys.score > point.score,
        "shorter title (9) must score above longer (10) inside the same tier: {} vs {}",
        toys.score,
        point.score
    );
    assert!(
        toys.score < MatchTier::Exact.score() && toys.score - point.score < 150,
        "refinement must stay under one tier gap (150)"
    );
}
