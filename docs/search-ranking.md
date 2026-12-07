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

## Phases 3-4 behavior

### Everything (`providers/everything.rs`, `search_sources/everything_ffi.rs`, `everything_install.rs`)
- The SDK query runs on a replaceable worker with a 350 ms deadline (`EVERYTHING_QUERY_DEADLINE`). Timeout: Complete without Everything rows, health Degraded with reason `Timeout`. At most 4 live workers; a hung SDK call cannot be killed; SDK busy maps to Timeout.
- Health refresh is off the keystroke path: `OpenSCManagerW`/`QueryServiceStatusEx` (no `sc.exe`), one shared in-flight gate, a 25 s timer, IPC-triggered refresh at most once per 2 s. Process running without a service is Ready; a successful query upgrades to Ready; a zero-row success is not an Error phase. Prewarm runs at startup (`main.rs`).
- Known limit: the first keystroke after launch may lack Everything rows.

### Apps (`providers/apps.rs`, `apps_folder.rs`, `apps_watch.rs`, `shell_paths.rs`, `launchers.rs`, `search/actions.rs`)
- The index keeps the `.lnk` path plus arguments/target/AUMID; launch runs the `.lnk`; the dedupe key includes arguments.
- AppsFolder enumeration covers AUMID apps, launched as `shell:AppsFolder\<AUMID>` (charset `[A-Za-z0-9._!-]`, 1..=256, no `..`). AppsFolder paths are refused for admin launch.
- A `ReadDirectoryChangesW` watcher on Start Menu roots debounces 750 ms, retries with backoff 10 s doubling to 300 s; 20 min safety TTL. Cache v3 (v2 loads and forces a refresh).
- Limits: Store installs are not watched; usage keys reset once (`app:<exe>` to `app:<.lnk>`).

### Matcher and usage (`matcher.rs`, `usage.rs`, `ui_state.rs`)
- Typo tolerance per word (OSA): 0 edits under 4 chars, 1 for 4-6, 2 for 7+ (char counts), title/alias only.
- Folding: lowercase + NFKD + strip combining marks for Latin/Greek bases, NFKC otherwise, with a char map so highlights index the original title. Limit: NFD non-Latin text does not match the composed form.
- Usage is stored `{"n","d"}` with a 30-day half-life, boost cap +80; old count-only entries migrate; `d` is clamped to today. `ui_state` validation accepts both shapes.

### Frontend
- Retry only after 600 ms of progress silence; cache-warm backoff 220/440/880/1760 ms. Fallback polling stops after a live event per open, re-arms per open and skips an unchanged sequence+phase+signature. A relay failure shows "Search unavailable" and retries the latest request once. Renderer reorder is removed; Rust order is final.

### IPC (`search/mod.rs`, `search/contracts.rs`, `search_panel.rs`, `topBarSearchEngine.ts`, `systemSearchState.ts`)
- `publish_search_panel` is async. New async top-bar-only `publish_search_panel_selection {sequence, index, recordKey?}` authorizes, validates, and updates the stored `selectedIndex` only when sequence and recordKey match, then emits `search-panel:selection` to the search panel label only. The top bar sends it when only the selection changed; the panel applies it only when sequence and the recordKey at that index match. The top bar serializes full publishes behind any in-flight full or selection publish. Known limit: when dead clipboard rows are dropped in the panel, row indexes shift, so a selection event is ignored (never applied to the wrong row) until the next full publish.
- `SearchEngineResponse.resultsDelivered` and `thin_final_response`: after a Complete progress payload is emitted and the request is not superseded, the final response omits rows; the runner keeps its rows and never blanks the list.
- The panel payload signature is built by field concatenation, not `JSON.stringify`; icon data URLs are signed by length plus an FNV-1a hash over the whole string (strings of 48 chars or fewer are used raw), in `src/lib/systemSearchState.ts`.
- Panel queries are accepted while top-bar search is closed (typing in the panel opens it), except within `CLOSE_STALE_QUERY_WINDOW_MS` (300 ms) after a top-bar-initiated `close()`; a native panel close does not suppress. Known limit: a relay delayed more than 300 ms can still reopen search. Stale relay retries are cancelled panel-side on hide, Escape or window blur.

### Reserve rows and ranking (`scoring.rs`, `everything.rs` `map_sdk_result`, `contracts.rs`, `search_panel.rs`, `src/lib/searchEngine.ts`)
- With limit 50, up to 15 extra rows per scope (apps, windows, settings, folders, commands, everything) are added flagged `SearchResult.reserve`. Only the centered panel under a non-All scope shows them; All, anchored and top bar hide them.
- An Everything app twin of an indexed app is dropped only when its path or resolved `.lnk` target matches; otherwise it takes a -300 penalty (floored above helpers). Helper exes score 1 unless the query equals the stem. Everything folder adjustment -100; the personal/important folder boost is removed. Prefolded fields are cached.

### Local folders and bookmarks
- Local folders (`providers/local.rs`): 30 s TTL cache, 10 s probe watchdog, at most 3 hung probes, a roots change chains a re-probe, and opening a folder revalidates (`Folder is not accessible: <path>`).
- Bookmarks (`providers/bookmarks.rs`): one background worker; profile scan every 60 s (2 s while no candidates).

### Removed
- Dead code removed: `search_sources/scoring.rs`, `query.rs`, `everything.rs`, `src/lib/searchCatalog.ts` and the merge helpers in `searchEngine.ts`. Five unlinked orphan files (`search_sources/apps.rs`, `files.rs`, `index.rs`, `provider.rs`, `windows_search.rs`) are not yet deleted.

## Tests

- Rust: `src-tauri/src/search/golden_query_tests.rs` (golden table through real provider constructors, top-1 16/16, MRR 1.000, plus adversarial cases) and `matcher_acc_tests.rs`.
- Node: `tests/searchHighlightRuns.test.mjs`, `tests/searchRowKeys.test.mjs`, `tests/searchStaleResults.test.mjs`, `tests/searchUxState.test.mjs`.
- Component: `tests/components/search-stale-while-revalidate.test.ts`, `tests/components/search-sequence-epoch.test.ts`.
- Browser fixture: `tests/browser/search-typing/` with `tests/browser/specs/search-typing.spec.mjs`.
- Live Tauri search smoke is not run (consent-gated).

Audit Phases 3-4 are implemented: see `docs/audits/2026-12-06-search-speed-accuracy-audit.md`.
