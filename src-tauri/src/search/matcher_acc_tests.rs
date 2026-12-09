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

// ---------------------------------------------------------------------------------------------------
// ACC-06: per-word Damerau-Levenshtein (OSA); ACC-10/ACC-11: Unicode folding with an original-index
// highlight map. Phase 3 RED tests (Lane C).
// ---------------------------------------------------------------------------------------------------

use super::matcher::best_match_with_aliases;

/// Original-title char indices covered by `[start, len, start, len, ...]` spans.
fn covered(spans: &[usize]) -> Vec<usize> {
    spans
        .chunks(2)
        .flat_map(|pair| pair[0]..pair[0] + pair[1])
        .collect()
}

fn assert_typo_hit(title: &str, query: &str) -> MatchData {
    let matched = title_match(title, query, true)
        .unwrap_or_else(|| panic!("`{query}` must typo-match `{title}`"));
    assert_eq!(matched.field, MatchField::Title, "{title}/{query}");
    assert!(!matched.highlight_data.is_empty(), "{title}/{query}");
    let chars = title.chars().count();
    assert!(
        covered(&matched.highlight_data).iter().all(|&i| i < chars),
        "{title}/{query}: spans must stay inside the original title: {:?}",
        matched.highlight_data
    );
    matched
}

fn assert_no_hit(title: &str, query: &str) {
    let hit = title_match(title, query, true);
    assert!(
        hit.is_none(),
        "`{query}` must NOT match `{title}`, got {hit:?}"
    );
}

#[test]
fn acc06_transposed_typos_hit_the_edit_distance_tier_per_word() {
    for (title, query) in [
        ("Google Chrome", "chorme"),
        ("Slack", "slakc"),
        ("Windows Terminal", "termnial"),
    ] {
        let matched = assert_typo_hit(title, query);
        assert_eq!(matched.tier, MatchTier::EditDistance, "{title}/{query}");
        assert!(matched.score < MatchTier::Subsequence.score() + 1);
    }
}

#[test]
fn acc06_studo_finds_visual_studio_code() {
    assert_typo_hit("Visual Studio Code", "studo");
}

#[test]
fn acc06_a_transposition_costs_one_edit_not_two() {
    // 4 chars allow exactly 1 edit; plain Levenshtein needs 2 for a swap.
    assert_typo_hit("Test", "tset");
    assert_typo_hit("Zoom", "zomo");
}

#[test]
fn acc06_threshold_is_0_below_4_chars_1_for_4_to_6_and_2_from_7() {
    // 3 chars: no typo tolerance at all (transposition and substitution).
    assert_no_hit("Zoom", "zmo");
    assert_no_hit("Zoom", "zxo");
    // 4-6 chars: one edit ok, two edits not.
    assert_typo_hit("Slack", "slcak");
    assert_no_hit("Slack", "slxxk");
    assert_no_hit("Slack", "salkc");
    assert_typo_hit("Google Chrome", "chroem");
    assert_no_hit("Google Chrome", "cohrem");
    // 7+ chars: two edits ok, three not.
    assert_typo_hit("Spotify", "sptoiyf");
    assert_no_hit("Spotify", "sptoxyf");
}

#[test]
fn acc06_thresholds_count_chars_not_bytes() {
    // 3 Cyrillic chars = 6 bytes: still no typo tolerance.
    assert_no_hit("Мир", "мри");
    // 5 Cyrillic chars = 10 bytes: still only one edit.
    assert_no_hit("Мосты", "мсоыт");
    assert_typo_hit("Москва", "москав");
}

#[test]
fn acc06_edit_distance_never_matches_paths_or_hidden_terms() {
    let hidden = [
        r"C:\Users\jason\AppData\Roaming\Spotify\Spotify.exe".to_string(),
        "spotify".to_string(),
        "chrome".to_string(),
    ];
    let tokens = query_tokens("spotfiy");
    assert!(best_match("Notes", None, &hidden, "spotfiy", &tokens, true).is_none());
    let tokens = query_tokens("chorme");
    assert!(best_match("Notes", None, &hidden, "chorme", &tokens, true).is_none());
    let subtitle = best_match("Notes", Some("Chrome helper"), &[], "chorme", &tokens, true);
    assert!(subtitle.is_none(), "subtitle is never fuzzy: {subtitle:?}");
}

#[test]
fn acc06_alias_still_gets_the_edit_distance_tier() {
    let tokens = query_tokens("coed");
    let aliases = vec!["code".to_string()];
    let hit = best_match_with_aliases(
        "Visual Studio Code",
        None,
        &aliases,
        &[],
        "coed",
        &tokens,
        true,
    )
    .expect("alias `code` typo-matches `coed`");
    assert_eq!(hit.tier, MatchTier::EditDistance);
}

#[test]
fn acc06_fuzzy_off_means_no_typo_tolerance() {
    assert!(title_match("Google Chrome", "chorme", false).is_none());
}

#[test]
fn acc10_accent_folded_queries_find_accented_titles_with_original_spans() {
    let cafe = title_match("Café", "cafe", true).expect("`cafe` must find Café");
    assert_eq!(
        (cafe.field, cafe.tier),
        (MatchField::Title, MatchTier::Exact)
    );
    assert_eq!(cafe.highlight_data, vec![0, 4], "all 4 original chars");

    let edi = title_match("Éditeur du Registre", "édi", true).expect("`édi`");
    assert_eq!(
        (edi.field, edi.tier),
        (MatchField::Title, MatchTier::Prefix)
    );
    assert_eq!(edi.highlight_data, vec![0, 3]);
    let edi_plain = title_match("Éditeur du Registre", "edi", true).expect("`edi`");
    assert_eq!(edi_plain.highlight_data, vec![0, 3]);

    let resume = title_match("Résumé.pdf", "resume", true).expect("`resume`");
    assert_eq!(resume.field, MatchField::Title);
    assert_eq!(resume.highlight_data, vec![0, 6]);
}

#[test]
fn acc10_accented_query_finds_unaccented_title_and_case_is_ignored() {
    let matched = title_match("Cafe Menu", "CAFÉ", true).expect("accented upper-case query");
    assert_eq!(matched.field, MatchField::Title);
    assert_eq!(matched.highlight_data, vec![0, 4]);
}

#[test]
fn acc10_decomposed_title_matches_precomposed_query_and_back() {
    let title = "Cafe\u{301}"; // C a f e + combining acute: 5 original chars
    let matched = title_match(title, "café", true).expect("precomposed query vs decomposed title");
    assert_eq!(matched.field, MatchField::Title);
    let cover = covered(&matched.highlight_data);
    assert!(
        cover.iter().all(|&i| i < 5) && cover.len() >= 4,
        "{:?}",
        matched.highlight_data
    );
    assert!(title_match(title, "cafe", true).is_some());
    assert!(title_match("Café", "cafe\u{301}", true).is_some());
}

#[test]
fn acc11_highlight_spans_index_original_chars_when_folding_changes_length() {
    // `ﬁ` (U+FB01) folds to the two chars `fi`; spans must still count the ORIGINAL chars.
    let lig = title_match("\u{FB01}le.txt", "file", true).expect("ligature title");
    assert_eq!(lig.field, MatchField::Title);
    assert_eq!(lig.highlight_data, vec![0, 3], "ﬁ, l, e");

    let shifted = title_match("\u{FB01}x Café", "cafe", true).expect("ligature before match");
    assert_eq!(shifted.field, MatchField::Title);
    assert_eq!(
        shifted.highlight_data,
        vec![3, 4],
        "`Café` starts at ORIGINAL char 3, not folded char 4"
    );
}

#[test]
fn acc10_folding_applies_to_token_tiers_and_secondary_fields() {
    let tokens = title_match("Éditeur du Registre", "edit regis", true)
        .expect("accent-insensitive in-order tokens");
    assert_eq!(tokens.field, MatchField::Title);
    let hidden = with_hidden("Resume Tools", &["résumé"], "resume");
    assert!(hidden.is_some(), "hidden terms are accent-folded too");
    let any = title_match("Éditeur du Registre", "registre edit", true).expect("any order");
    assert_eq!(any.field, MatchField::Title);
}

#[test]
fn acc10_separator_free_compare_still_works_for_wifi() {
    let exact = title_match("Wi-Fi", "wifi", true).expect("`wifi` vs Wi-Fi");
    assert_eq!(exact.tier, MatchTier::Exact);
    let prefix = title_match("Wi-Fi Settings", "wifi", true).expect("prefix");
    assert_eq!(prefix.tier, MatchTier::Prefix);
    assert!(title_match("Wi-Fi", "wi-fi", true).is_some());
    assert!(title_match("Wi-Fi", "wi fi", true).is_some());
}

#[test]
fn acc10_folding_does_not_make_unrelated_titles_match() {
    assert_no_hit("Résumé.pdf", "xylophone");
    assert!(title_match("Café", "cafes", false).is_none());
}

// ---------------------------------------------------------------------------------------------------
// Review round: script preservation. Diacritics are stripped only on Latin/Greek bases; compatibility
// forms (ligatures, fullwidth) still fold; other scripts keep their distinguishing marks.
// ---------------------------------------------------------------------------------------------------

fn assert_not_strong(title: &str, query: &str) {
    if let Some(hit) = title_match(title, query, true) {
        assert!(
            matches!(hit.tier, MatchTier::Subsequence | MatchTier::EditDistance),
            "`{query}` must not strongly match `{title}` ({:?}, score {})",
            hit.tier,
            hit.score
        );
    }
}

#[test]
fn script_japanese_dakuten_is_not_stripped() {
    assert!(
        title_match("が", "か", true).is_none(),
        "か must not match が"
    );
    assert!(title_match("か", "が", true).is_none());
    assert_not_strong("がくせい", "かくせい");
    assert!(title_match("がくせい", "がくせい", true).is_some_and(|m| m.tier == MatchTier::Exact));
}

#[test]
fn script_cyrillic_short_i_is_not_folded_to_i() {
    assert!(title_match("й", "и", true).is_none());
    assert_not_strong("Йога", "иога");
    let own = title_match("Йога", "йог", true).expect("own spelling still matches");
    assert_eq!(own.tier, MatchTier::Prefix);
}

#[test]
fn script_hangul_syllables_are_not_split_into_jamo() {
    let hit = title_match("한국", "한", true).expect("`한` finds 한국");
    assert_eq!(hit.field, MatchField::Title);
    assert_eq!(
        hit.highlight_data,
        vec![0, 1],
        "original char indices, not jamo"
    );
    assert!(
        title_match("한국", "하", true).is_none(),
        "하 is a different syllable"
    );
    assert!(
        title_match("한국", "ᄒ", true).is_none(),
        "a bare jamo is not 한"
    );
}

#[test]
fn script_thai_and_devanagari_vowel_signs_stay_intact() {
    // กิน = ก + vowel sign + น: the bare consonants `กน` must not become an Exact/Prefix hit.
    assert_not_strong("กิน", "กน");
    // किताब: the vowel sign ि must not be stripped so `कताब` matches strongly.
    assert_not_strong("किताब", "कताब");
    assert!(title_match("กิน", "กิน", true).is_some_and(|m| m.tier == MatchTier::Exact));
    assert!(title_match("किताब", "कि", true).is_some_and(|m| m.tier == MatchTier::Prefix));
}

#[test]
fn script_fullwidth_and_ligature_compatibility_forms_still_fold() {
    let full = title_match("Café", "ｃａｆｅ", true).expect("fullwidth query finds Café");
    assert_eq!(
        (full.field, full.tier),
        (MatchField::Title, MatchTier::Exact)
    );
    assert_eq!(full.highlight_data, vec![0, 4]);
    let title = title_match("ＡＢＣ Tools", "abc", true).expect("fullwidth title");
    assert_eq!(title.field, MatchField::Title);
    assert_eq!(title.highlight_data, vec![0, 3]);
}

#[test]
fn script_greek_diacritics_still_strip_and_latin_cases_are_unchanged() {
    let greek = title_match("Ελληνικά", "ελληνικα", true).expect("Greek tonos folds");
    assert!(matches!(greek.tier, MatchTier::Exact | MatchTier::Prefix));
    assert_eq!(greek.highlight_data, vec![0, 8]);
    assert_eq!(
        title_match("Café", "cafe", true).map(|m| (m.tier, m.highlight_data)),
        Some((MatchTier::Exact, vec![0, 4]))
    );
}

// ---------------------------------------------------------------------------------------------------
// Review round: coarse perf smoke. 4000 app-like titles x a non-matching 6-char query.
// ---------------------------------------------------------------------------------------------------

#[test]
fn perf_smoke_four_thousand_titles_with_a_non_matching_query() {
    let titles: Vec<String> = (0..4000)
        .map(|i| format!("Application Number {i} Professional Studio Édition"))
        .collect();
    let aliases = vec!["appnum".to_string(), "studio".to_string()];
    let query = "qzxwvk";
    let tokens = query_tokens(query);
    let started = std::time::Instant::now();
    let mut hits = 0usize;
    for title in &titles {
        if best_match_with_aliases(title, None, &aliases, &[], query, &tokens, true).is_some() {
            hits += 1;
        }
    }
    let elapsed = started.elapsed();
    println!("PERF_SMOKE 4000 titles: {elapsed:?} hits={hits}");
    assert_eq!(hits, 0, "a gibberish query matches nothing");
    assert!(
        elapsed < std::time::Duration::from_secs(2),
        "4000 titles took {elapsed:?}"
    );
}
