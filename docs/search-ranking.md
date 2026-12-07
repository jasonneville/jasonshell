# Search pipeline, ranking, icons and stale-results contract

Module doc for `src-tauri/src/search/` and the top-bar search frontend. `master_spec.md` ("Search providers") holds the short contract; source and tests are final authority.

## Latest-only worker

- `is_latest()` is checked at start, between provider groups, before every progress payload, before and after Everything, and before Complete.
- A superseded request emits nothing and returns `superseded: true` (`SearchEngineResponse`); the top bar ignores that response.
- The top bar search sequence is seeded from `Date.now()`, so a reloaded webview never falls below Rust's monotonic latest sequence.
- Stale registry registration in `actions.rs` is skipped.
- Latency log: rolling 128 samples per phase (Local, Complete); `search.latency local_p50_ms.. complete_p95_ms..` at info every 32 completed searches.

## Ranking (`matcher.rs`, `scoring.rs`, providers)

Scoring is per field. Tier base scores: Exact 2000, Prefix 1650, Acronym 1500, TokenPrefix 1200, AnyOrder 1100 (tokens start distinct words in any order), Substring 1000 (title only, at least 3 characters), Subsequence 920, EditDistance 760 (title/alias only, never paths).

- Alias = tier minus 200. Subtitle and terms = `min(tier - 600, 1100)`, never fuzzy.
- In-tier refinement is at most 40 (coverage, word index, contiguity, word start). Intent boosts are at most 300.
- Path and `record_key` text is searchable only when the query contains `:`, `\` or `/` (also in the Apps pre-filter).
- Word parts split CamelCase, capital runs and letter/digit boundaries. Lowercasing is Unicode per character. Exact and Prefix compare separator-free (`wifi` matches "Wi-Fi").
- Everything rows with SDK highlight spans are never dropped (floor 800) and keep the SDK spans.
- Tie-break order: score, provider, case-insensitive title, case-sensitive title, record key.
- Provider terms are title words only. Synthetic Everything words, highlight indexes, install paths, settings ids/URIs/glyphs/build numbers are removed; control-panel `.cpl` arguments are kept. Settings has VPN and Wi-Fi rows.

## Icons (`search/icons.rs`)

- Never extracted on the query thread. Cache hit returns a URL; a miss returns no icon and queues the path to one background `jasonshell-search-icon-worker` (bounded 256, dedup, drop when full, panic-safe, respawn with a 5 s spawn cooldown).
- Rows are backfilled from the cache (lookup only) before Provider, Error and Complete payloads.
- Known limit: an icon finished after Complete appears on the next search.

## Frontend stale-while-revalidate

- Previous rows stay while typing until the first non-typing payload of the new query. They clear on an empty query or an engine error.
- Stale rows never activate, pin, reveal or run actions (top bar `resultsStale` plus the panel draft-lag guard). A selection made against stale rows is not carried as an explicit choice.
- Row keys are `recordKey || id` with a unique `#n` suffix; the index appears only in the DOM id.
- Highlights render once per row as `<mark class="result-highlight" role="presentation">` runs via `src/lib/searchHighlight.ts`.

## Tests

- Rust: `src-tauri/src/search/golden_query_tests.rs` (golden table through real provider constructors, top-1 16/16, MRR 1.000, plus adversarial cases) and `matcher_acc_tests.rs`.
- Node: `tests/searchHighlightRuns.test.mjs`, `tests/searchRowKeys.test.mjs`, `tests/searchStaleResults.test.mjs`, `tests/searchUxState.test.mjs`.
- Component: `tests/components/search-stale-while-revalidate.test.ts`, `tests/components/search-sequence-epoch.test.ts`.
- Browser fixture: `tests/browser/search-typing/` with `tests/browser/specs/search-typing.spec.mjs`.
- Live Tauri search smoke is not run (consent-gated).

Open work (audit Phases 3-4): see `docs/audits/2026-12-06-search-speed-accuracy-audit.md`.
