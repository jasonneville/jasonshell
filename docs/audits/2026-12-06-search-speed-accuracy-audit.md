# Search speed and accuracy audit (2026-12-06)

Status update (2026-12-06): Phases 0-2 implemented. Done: FE-01, FE-02, FE-03, SB-01, SB-02, SB-13, ACC-01, ACC-02, ACC-03, ACC-04, ACC-05, ACC-09; partial ACC-10/ACC-11 (Unicode per-char lowercase and separator-free compare); ACC-14 glyph/build-number part. Status update (2026-12-07): Phases 3-4 implemented. Current contract: `docs/search-ranking.md`. The text below is the original audit, written before the implementation.

Status: read-only audit. No production code changed. Three parallel lanes (Rust backend latency, matching/ranking accuracy, Svelte frontend pipeline) plus leader spot-checks in source. No live timing was measured and no build/test was run; latency sizes are estimates, score examples are hand traces of the live ranker.

Spot-checked in source by the leader (confirmed): FE-01, FE-02, FE-04/ACC-07, SB-01, SB-02, ACC-01, ACC-09.

---

## 1. Verdict

The architecture is sound: a Local payload is sent before Everything, there are latest-wins guards at three layers, the app index is an `Arc` snapshot, icons travel as URLs, the safety tiers (calculator, URL, weak Quick Commands, final-only withholding) work as specced, and ordering is deterministic.

What makes search feel slow and sometimes wrong is a small set of specific defects, not the overall design:

| # | Problem | Effect the user sees | Area |
|---|---|---|---|
| 1 | The result list is cleared to `[]` on every keystroke (FE-01) | Rows and footer flash on each key | Frontend |
| 2 | Icon extraction (`SHGetFileInfoW` + PNG encode) runs on the query thread before the first payload (SB-01) | First search after launch and every cache expiry is slow | Backend |
| 3 | Stale searches are never aborted (SB-02) | Fast typing creates N full pipelines that compete for CPU and locks | Backend |
| 4 | A path or term word scores as an **exact title match** (ACC-01, ACC-02) | `windows` → Command Prompt first; `paint` → Spotify; `python` → IDLE above Python | Ranking |
| 5 | The +2000 app intent boost is larger than the whole match-tier gap (ACC-03) | A fuzzy app beats an exact Setting, folder or window | Ranking |
| 6 | The ranker drops valid substring/CamelCase/out-of-order matches that providers found (ACC-04) | `report` loses `Q3_FinalReport.xlsx`; `ps` doesn't find PowerShell | Ranking |
| 7 | Everything query has no timeout (SB-03) | A busy or hung Everything leaves the spinner on forever | Backend |
| 8 | Scope filtering runs after a 50-row global cut (FE-04/ACC-07) | Folders/Everything scope looks empty though matches exist | Both |

Fixing items 1–6 would deliver most of the "blazing fast + accurate" goal. Section 3 lists all findings in detail.

---

## 2. How a keystroke flows today

```
Panel input ──relay──▶ Rust ──event──▶ Top bar            (hop 1)
Top bar ── publish typing payload (results: []) ──▶ Rust ──▶ Panel   (hop 2, list blanks: FE-01)
Top bar ── invoke search_engine ──▶ Rust spawn_blocking   (hop 3, one thread per keystroke: SB-02)
   Rust, strictly sequential on that thread:
     clipboard → settings → apps (≤4000 entries, heavy alloc: SB-06, icon extract: SB-01)
     → local folders (fs stats: SB-10) → windows → calc → quick cmds → window actions
     → plugins → bookmarks snapshot → web
     → rank (score_row; path words = exact: ACC-01) → truncate(50) → emit Local
     → Everything health (every 30 s, spawns sc.exe: SB-08)
     → Everything_QueryW (blocking, no timeout, 2 mutexes: SB-03) → icons for ≤75 rows
     → emit Provider → bookmark first-index wait (≤1 s once) → rank → emit Complete
     → return the same rows again as the command response (SB-11)
Each progress event ──▶ Top bar ── publish ──▶ Rust ──▶ Panel     (hop 4+ per phase)
Panel: per-character highlight spans, index-based row keys (FE-02, FE-03)
```

Scoring formula (`search/scoring.rs:207-232`): matcher tier (Exact 2000, Prefix 1650, Acronym 1500, TokenPrefix 1200, Subsequence 920, EditDistance 760) + kind base + provider base + intent boost + window/folder boost + provider signal (0–50) + usage (0–80). Ties: score → provider → title (case-sensitive bytes) → record key.

---

## 3. Findings

Severity: **High** = clear speed/accuracy defect a user will notice; **Med** = notable but narrower; **Low** = polish or hygiene.

### 3.1 Speed and latency

#### FE-01 (High, confirmed): the result list is wiped on every keystroke
- `src/features/top-bar/topBarSearch.svelte.ts:309-323`: when the normalized query changes, it calls `setResults([], '')` and publishes `results: []`.
- `src/lib/searchPanelState.ts:38-40`: the panel keeps old rows only when the typing payload has the **same** query.
- What happens: on every character, rows and the footer disappear and every row's DOM node is destroyed, then everything comes back 2–3 IPC hops later. This is the biggest reason search *feels* slow, whatever the Rust speed.
- Fix: stale-while-revalidate. Keep the previous rows (optionally dimmed with `data-stale`) until the first non-typing payload of the new sequence arrives. Clear only when the query becomes empty. Recompute selection on the first interim payload.

#### SB-01 (High, confirmed): icons are extracted on the query thread
- `search/icons.rs:15-18` calls `icon_store::resolve(..., || shell_file_icon_png(path))`, which extracts inline on a cache miss. Callers: `providers/apps.rs:596` (≤50 rows), `providers/everything.rs:514` (≤75 rows, including 25 over-fetched rows that ranking may drop), `local.rs:225` and `open_windows.rs:91-97`.
- What happens: after a cold start, a 30-minute positive TTL expiry or a 30-second negative TTL expiry, a query like `c` can run about 50 Shell extractions before **any** row is shown. Failing paths re-extract every 30 s. Documents are extracted per path, not per extension.
- Fix: never extract on the query thread. Return `icon_url` only on a cache hit, queue misses to a background icon worker (single-flight already exists), and let the renderer pick up the icon when it is ready. Resolve icons only for the final top N. Key non-exe/lnk/ico files by extension with `SHGFI_USEFILEATTRIBUTES`.

#### SB-02 (High, confirmed): stale searches are not aborted
- `search/mod.rs:136` starts one `spawn_blocking` per keystroke. `is_latest()` is checked only at `mod.rs:506` and `:560` (bookmarks) and inside Everything. Every local provider, icon extraction, ranking step and 3–4 `on_progress` emits run for stale requests too, and stale requests also run Win32 window verification in `actions::register_results_since`.
- What happens: typing `visual` quickly creates 6 concurrent full pipelines. They compete for CPU and for the app-index, icon-store and Everything mutexes with the one search that matters, and flood the top bar with payloads it then discards. The spec's "latest-only dispatch" holds only at the Everything boundary.
- Fix: check `is_latest()` at worker start, between provider groups and before every `on_progress`, and return early when stale. Better: one dedicated search worker thread fed by a latest-value slot (watch-channel style), so only the newest request ever starts.

#### SB-03 (High): the Everything query has no timeout
- `search_sources/everything_ffi.rs:656` calls `Everything_QueryW(1)`, which blocks, while `EVERYTHING_SDK_LOCK` (`everything_ffi.rs:592-598`) and `EVERYTHING_QUERY_LOCK` (`providers/everything.rs:239-259`) are held.
- What happens: if Everything is loading its database after boot, rebuilding, or hung, the latest search never emits Provider/Complete, and final-only rows plus Enter-on-final wait forever. Nothing tells the user that Everything is slow.
- Fix: run the SDK on its own worker thread and wait on a channel with a deadline (250–400 ms). On timeout, emit Complete without Everything rows and mark health Degraded/Timeout. Optionally check a cached `Everything_IsDBLoaded` first, or use async SDK mode (`Everything_SetReplyWindow`) so stale queries can be dropped.

#### FE-07 (Med): retry timers restart slow queries instead of waiting
- `src/features/top-bar/topBarSearchEngine.ts:163-177`: if the status still says "Searching..." after 180 ms, a **new** full request is issued, which supersedes and discards the in-flight one. `:179-203` adds up to 8 × 220 ms re-queries while the app cache is warming.
- Fix: don't re-issue while progress events are still arriving for the in-flight sequence. Retry only after N ms of silence, and use exponential backoff for cache retries.

#### SB-06 (Med): app matching allocates heavily per entry on every keystroke
- `providers/apps.rs:600-610` builds `tokens.join(" ")` and a fresh `Vec<String>` (aliases + `path.display().to_string()`) for every entry. `matcher.rs:58-66, 100, 180-192` re-normalizes the query and every hidden value once per tier. With up to 4000 entries, that is hundreds of thousands of allocations per keystroke, multiplied by stale workers (SB-02).
- Fix: pre-normalize at index time (`title_norm`, `aliases_norm`, acronyms, word starts) and normalize the query once. Measure with the existing `local_providers` tracing span (`mod.rs:488-493`).

#### SB-08 (Med): Everything health check runs inline and spawns `sc.exe`
- `providers/everything.rs:19, 262-327` and `everything_install.rs:96-108`: every 30 s, one keystroke pays for a process snapshot plus spawning `sc.exe` (tens of ms, more under antivirus). Concurrent keystrokes can each run it.
- Accuracy side effect: Everything running without its service (portable or non-admin install) is permanently reported Degraded, and a zero-row result then becomes an **Error** phase (`mod.rs:539-547`). Health is never upgraded after a successful query.
- Fix: refresh health on a background timer or after an IPC error, use `OpenSCManagerW`/`QueryServiceStatusEx` instead of `sc.exe`, treat "process running, no service" as Ready, and mark health Ready after any successful query.

#### SB-09 (Med): the app index is a 60 s polling rescan with no watcher
- `providers/apps.rs:21, 134-138, 199-232, 717-734`: a full tree walk, COM init plus `IShellLink::Resolve` per `.lnk`, and a JSON rewrite run every 60 s while the user searches. A new install appears only after a search past the 60 s window. `Resolve` without `SLR_NOLINKINFO` can stall on dead network targets.
- Fix: use a `ReadDirectoryChangesW`/`notify` watcher on the Start Menu roots (debounced) with a 15–30 min safety TTL, initialize COM once per refresh, add `SLR_NOLINKINFO`, use `DirEntry::file_type()`, and skip the rewrite when nothing changed.

#### FE-02 (Med, confirmed): row keys include the array index
- `src/features/search/searchUxState.ts:533-535` builds keys as `${resultIndex}:${resultId}`, used by the keyed each at `SearchPanelSurface.svelte:641`. Each local → provider → complete insert shifts indexes, so every row below the insert is recreated: icons re-fetch and flash, and hover is lost.
- Fix: key by `recordKey ?? id`. Keep the index only in `domId`.

#### FE-03 (Med): one `<span>` per character, highlight work done twice
- `SearchPanelSurface.svelte:536-549, 659-675`: `highlightParts` runs twice per row and renders one span per character (thousands of nodes per payload). `iconSrc` is also evaluated twice.
- Fix: build contiguous highlighted runs once per row (`{@const}`) and render `<mark>` runs. Use plain text when there is no highlight.

#### FE-05 (Med): fallback polling never stops while results are visible
- `searchUxState.ts:324-330` and `SearchPanelSurface.svelte:166-207`: with the panel open and showing results, `getSearchPanelPayload()` runs every 2 s forever, replaces `panelState`, re-renders all rows, and calls `focusQueryInput` (which can steal focus).
- Fix: stop polling once the live event has been received, or skip `applyPayload` when sequence, phase and signature are unchanged.

#### SB-11 / FE-08 (Low–Med): extra IPC hops and duplicate serialization
- Each payload goes Rust → top bar → Rust (`publish_search_panel`, a **sync** command, so it runs on the main thread: `search_panel.rs:516-539`) → panel. The final rows are sent twice (`mod.rs:599-612`). Moving the arrow key republishes all 50 rows after a 2-hop round trip (`topBarSearch.svelte.ts:386-393`), plus a `JSON.stringify` signature (`systemSearchState.ts:46-79`).
- Fix: emit progress from Rust straight to both labels (or have the panel listen to the same event), make `publish_search_panel` async if it stays, return a thin final response, and send selection as a tiny `{index, sequence}` event.

#### SB-10 (Low): local folders stat the filesystem on every keystroke
- `providers/local.rs:42, 78, 176, 194-198, 128-141`: about 8 `is_dir()`/`exists()` calls before the Local payload. A workspace root on a disconnected network drive blocks the first payload for seconds.
- Fix: cache the rows and validate on activation.

#### SB-12 / SB-13 (Low)
- Bookmark refresh spawns a new OS thread and rescans profile directories every 2 s while typing (`bookmarks.rs:26, 179-206`). Fix: reuse one thread and lengthen profile discovery.
- Registry registration clones and verifies rows for stale sequences, and its comment wrongly says icons are "large data URLs" (`actions.rs:798-836`). Fix: return early on an old sequence and fix the comment.

### 3.2 Accuracy and ranking

#### ACC-01 (High, confirmed): a word anywhere in the path counts as an exact title match
- `search/scoring.rs:515-533` puts record_key + path + aliases + terms into one `hidden_values` list, and `matcher.rs:130-141, 163-174` gives a hidden hit the **full** tier score. App terms are `token_terms(title + target path)` (`apps.rs:584`). Everything adds the literal words `"everything voidtools local filesystem"` and highlight index numbers as terms (`everything.rs:500-502`). Window terms include the exe path (`open_windows.rs:116`).
- Hand-traced examples (live ranker):
  - `windows`: Notepad, Command Prompt and Paint (under `C:\WINDOWS\system32`) all become Exact and tie with "Windows Security". Alphabetical order then puts **Command Prompt first**.
  - `office`: Access and Excel tie with an app actually named Office and sort above it.
  - `python`: "IDLE (Python 3.12)" sorts above "Python 3.12".
  - `program`, `users`, `microsoft`, `exe` or your username: every app under such a path is Exact (4830) and outranks every exact Setting (3400) and folder (2880).
  - `local` or `everything`: **every** Everything row becomes Exact.
  - `code`: the window "jasonshell - Visual Studio Code" gets Exact plus the +900 exact-window boost.
- Fix: score per field with fixed penalties so a hidden or path hit can never reach a title-tier score (for example alias = tier − 200, path/term = tier − 700, or cap at TokenPrefix). Remove the synthetic Everything words and the numeric highlight indexes from `terms`. Use path tokens only when the query looks like a path (the existing folder-intent branch).

#### ACC-02 (High): fuzzy subsequence runs against full install paths
- `apps.rs:602-608`, `local.rs:261-276`, `settings.rs:517-537` (which also exposes ids, glyphs and build numbers), `matcher.rs:349-383` (greedy, no gap limit).
- Example: `paint` matches Spotify through `AppData\Roaming\Spotify\Spotify.exe` (p-a-i-n-t scattered). Score 3750 beats an exact "Paint" folder (2880) and any exact Setting (3400). Junk rows also fill the 50-row cap (ACC-07) and pay for icon extraction (SB-01).
- Fix: run Subsequence and EditDistance only on the title and aliases. Require matched runs to start at word boundaries or cap the gap.

#### ACC-03 (High): the app intent boost is larger than the match-tier gap
- `scoring.rs:346-358`: App gets +2000 whenever the query is not a settings or folder query. The whole Exact − EditDistance gap is only 1240.
- Examples: `vpn` puts the ProtonVPN app (Subsequence, 3750) above the exact "VPN" Setting (3400). `projects` puts a "Project" app (EditDistance, 3590) above the exact "Projects" folder (2880). `slack` with Slack already open puts the launch row above focusing the window.
- Intent flips while typing: `power` gives Settings +2200, so "Power & battery" leads; `powers` swings apps back. `monitor` buries Resource Monitor.
- Fix: keep intent boosts below one tier gap (≤300), so match quality decides first. Treat intent keywords as prefixes. Consider preferring a running window for an exact app-name match.

#### ACC-04 (High): the ranker drops valid matches that providers found
- `scoring.rs:336-344`: Everything, windows, bookmarks and plugins get no fuzzy matching. `matcher.rs:289-319`: TokenPrefix requires word starts **in order**. `matcher.rs:467-491`: no CamelCase or letter/digit split. There is no substring tier. A row that fails returns `None` and is silently dropped (`scoring.rs:85-87`).
- Examples:
  - Everything returns `Q3_FinalReport.xlsx` for `report`, and the ranker **drops** it. The same happens to `barcode.pdf` for `code` and `MyProject` for `project`.
  - The window "jasonshell - Visual Studio Code" for `shell` is dropped.
  - `plan quarterly` and `code visual` miss.
  - `ps` doesn't find PowerShell and `pt` doesn't find PowerToys.
- Fix: add a title-only Substring tier (about 850) for all providers. Allow tokens in any order with a small penalty. Split CamelCase and digit boundaries in `word_parts` and `app_aliases`. Trust Everything's SDK match (score by its highlight) instead of dropping rows.

#### ACC-07 / FE-04 (Med, confirmed): scope filtering runs after the global 50-row cut
- `topBarSearchEngine.ts:234` (`limit: 50`) → `scoring.rs:103` `truncate(limit)` across all kinds → `SearchPanelSurface.svelte:92-95` filters what is left. Everything files and folders score lowest (tier + 280 or + 880), so the Folders and Everything scopes can show few or no rows even when Everything matched many. The UI gives no sign of this.
- Fix (keeps the spec's no-requery rule): Rust returns the top N plus a per-kind reserve of K rows (flagged so All shows only the top N). Alternatively, pass the scope as a hint and filter before `truncate`. Either change requires a spec update.

#### ACC-08 (Med): the same program shows up as several rows
- Dedupe key is `kind:path` (`scoring.rs:497-513`). The Apps row path is the resolved `.lnk` target, while Everything returns the Start Menu `.lnk` itself, the Desktop `.lnk`, `chrome_proxy.exe` and `chrome_pwa_launcher.exe` as separate App rows (`everything.rs:460-463, 616-657`). Usage counts split between `everything:app:…` and `app:…` keys. These rows arrive in the Provider payload, so the top row can change under the user.
- Fix: dedupe App rows by canonical identity (resolved target, or title + target stem, as in `apps.rs:512-520`). Map Everything `.lnk` rows onto the indexed app. Demote helper exes (`*_proxy`, `*_launcher`, `crashpad`, `elevation_service`).

#### SB-04 (High for launch correctness): shortcuts lose their arguments
- `providers/apps.rs:428-446, 695-740` and `actions.rs:1168`: the index replaces each `.lnk` with its bare `GetPath` target (arguments, working directory and AUMID ignored) and dedupes on that target.
- What happens: Squirrel apps (Discord, Slack, GitHub Desktop: `Update.exe --processStart`) launch the updater, Chrome/Edge PWA and per-profile shortcuts open a plain browser, and same-exe shortcuts collapse into one row. The code path is confirmed; the per-app cases have not been checked live.
- Fix: launch the `.lnk` itself, keep the target only as a dedupe hint, and include arguments in the dedupe key.

#### SB-05 (Med): Store/MSIX apps are not indexed
- There is no AppsFolder or PackageManager enumeration (grep: 0 hits). Calculator, Photos, Windows Terminal by name, new Teams, Store Spotify and Snipping Tool are reachable only through an exe alias (titled e.g. "wt") or Everything.
- Fix: enumerate `shell:AppsFolder` (FOLDERID_AppsFolder) in the background refresh, store AUMID + display name, and launch with `shell:AppsFolder\<AUMID>`.

#### ACC-05 (Med): no ranking inside a tier
- Every row in a tier gets the same fixed score (`matcher.rs:28-37`), and ties fall to **case-sensitive** byte order (`scoring.rs:470-477`). So `pow` returns PowerPoint, PowerShell and PowerToys alphabetically, and "iTunes" and "draw.io" sort after "Zoom".
- Fix: add an in-tier refinement under about 150 points (coverage = query length / title length, match position, contiguity, word-start bonus, shorter title). Tie-break case-insensitively.

#### ACC-06 (Med): typo tolerance is whole-string with no transpositions
- `matcher.rs:385-434` runs Levenshtein over the whole compacted value, and its pre-check uses byte length. `chorme`, `slakc`, `termnial` → "Windows Terminal" and `studo` → "Visual Studio Code" all miss.
- Fix: use Damerau-Levenshtein (OSA) per query token against each title word: 0 edits below 4 characters, 1 for 4–6, 2 for 7 or more. Compare char counts, not bytes.

#### ACC-09 (Med, confirmed): the ranker overwrites Everything's highlight spans
- `scoring.rs:91-92` always replaces the provider spans with the matcher's spans. A hidden hit (common because of ACC-01) highlights the whole title. This breaks the spec contract that Everything's highlighted names reach the title spans.
- Fix: keep the provider's non-empty spans for Everything rows.

#### ACC-10 / ACC-11 (Med): Unicode and separators
- `matcher.rs:239, 364, 481` use `to_ascii_lowercase` while `normalize` uses full `to_lowercase`, and nothing folds diacritics. `édi` misses "Éditeur du Registre", `resume` misses "Résumé.pdf", `cafe` misses "Café".
- The Prefix tier stops at separators (`matcher.rs:223-257`): `wifi` vs "Wi-Fi" only reaches Subsequence, and `visual studio` vs "Visual Studio Code" falls to TokenPrefix for every provider except Apps.
- Fix: one `fold()` function (Unicode lowercase → NFKD → strip combining marks, using `unicode-normalization`) with a char-index map for highlights. Also try a compacted, separator-free comparison at the Exact and Prefix tiers.

#### ACC-12 (Low): usage boost never decays and ignores the query
- `usage.rs:16, 49-58` caps the boost at +80 after 32 uses, forever and globally. A new favourite needs 32 launches to catch up.
- Fix: store `(count, last_used_day)` with roughly a 30-day half-life. Optionally map a short query prefix (1–3 characters) to the chosen key, which stays within the hash-only privacy rule.

#### ACC-13 (Low): the renderer reorders Rust's ranking
- `searchUxState.ts:560-585` moves leading apps 5 and later below every non-app row. A strong 5th app can fall below weak files.
- Fix: remove it, or move it into Rust with a quality threshold.

#### ACC-14 (Low): hard-coded personal boosts and stray searchable fields
- `scoring.rs:373-397`: `c dev` gets +1000/+2200, `jasonshell` and `repo` get +900. `settings.rs:521-529`: glyphs and build numbers are searchable, so `22` matches Windows 11-gated settings.
- Fix: move pinned folders to config or usage, and remove glyphs and build numbers from hidden values.

#### FE-06 (Med, suspected): the top bar ignores the panel after a panel webview reload
- `topBarSearch.svelte.ts:93, 333-334`: `#lastPanelInputSequence` never resets, but the panel's counter restarts at 0 when its webview reloads, so every new query is silently dropped until restart. To verify: reload the panel webview after typing, then type again.
- Fix: reset the counter on close/open, or compare `(sessionId, seq)`.

#### FE-09 (Low): errors partly swallowed
- Publish and relay failures are only logged (`topBarSearch.svelte.ts:141-144, 254`, `searchPanelEmits.ts:8-9`). After an error the panel keeps stale rows, which stay activatable.
- Fix: show the error status, dim stale rows, and retry the latest relay once.

### 3.3 Hygiene and dead code
- `search_sources/scoring.rs` and `query.rs` (ACC-15) are a legacy scorer reachable only from tests, with **different** rules. Its tests look like ranking guarantees but never touch the live `search::scoring`. Delete it or port its useful cases.
- `src/lib/searchCatalog.ts` and `mergeSearchPanelResultsByStableKey` (FE-10) are dead in `src`.
- `search_sources/everything.rs` ships but nothing in `search/` imports it.
- Spec drift: `master_spec.md` says providers have "latest-only dispatch", but in practice only the Everything call is latest-only (SB-02).

---

## 4. Test coverage gaps (why these defects went unnoticed)
- Every `scoring.rs` ranking test uses a `row()` fixture with `terms = [title]` and a fake path (`scoring.rs:562-610`). None uses real `apps::app_result` or Everything `map_sdk_result` rows, so ACC-01, -02 and -08 can't appear in tests.
- `matcher.rs` has only 3 unit tests: nothing for non-ASCII, CamelCase, hyphens, transpositions or the byte/char threshold.
- There is no **golden-query table**. Recommended cases (top-1 / MRR): `windows`, `office`, `python`, `paint`, `vpn`, `chorme`, `termnial`, `ps`, `report` vs FinalReport, `plan quarterly`, `wifi`/`wi-fi`, `édi`/`resume`, `slack` with the window open.
- No tests for highlight survival (ACC-09), scope after the cut (ACC-07), the Apps + Everything `.lnk` duplicate (ACC-08), or interim → final top-row churn.
- No latency benchmark: the existing `local_providers` tracing span is a ready hook for a criterion bench or a p50/p95 log.

---

## 5. Recommended fix order

Each phase can ship on its own. Run a golden-query table and a latency baseline first, so every change is measured.

**Phase 0: measure (small)**
1. A golden-query ranking test built from real provider constructors with realistic paths (Section 4).
2. A p50/p95 timing log or bench for the Local and Complete phases using the existing tracing spans.

**Phase 1: instant feel (small, highest perceived win)**
3. FE-01: keep stale rows while typing.
4. FE-02: stable row keys. FE-03: highlight runs.
5. SB-02: early `is_latest()` exits (or a single worker with a latest slot).
6. SB-01: cache-hit-only icons plus a background extraction worker.

**Phase 2: correct top result (medium)**
7. ACC-01 + ACC-02: per-field scoring with penalties, no fuzzy matching on paths, synthetic terms removed.
8. ACC-03: intent boost ≤300.
9. ACC-04: substring tier, any-order tokens, CamelCase split, trust Everything hits.
10. ACC-05: in-tier refinement plus case-insensitive tie-break.
11. ACC-09: keep Everything spans.

**Phase 3: reliability (medium)**
12. SB-03: Everything deadline. SB-08: background health check and a correct service-less status.
13. FE-07: don't restart in-flight queries. FE-05: stop endless polling. FE-06: reset the sequence counter.
14. ACC-07: per-kind reserve so scopes are never falsely empty (needs a spec update).
15. ACC-08 + SB-04: canonical app identity; launch the `.lnk` with its arguments.

**Phase 4: coverage and polish (larger)**
16. SB-05: Store/MSIX apps via AppsFolder. SB-09: file watcher instead of 60 s polling.
17. ACC-06: per-word Damerau-Levenshtein. ACC-10/11: Unicode folding and separator-insensitive prefix.
18. ACC-12: usage decay. SB-06: pre-normalized index. SB-11: fewer IPC hops.
19. Delete dead scorers and catalog; fix the spec's latest-only wording.

---

## 6. What is already strong (keep it)
- Local payload before Everything; an Everything failure keeps local results.
- Latest-wins guards in the top-bar controller, the panel payload rules and the serialized relay lane.
- App index as an `Arc<[AppIndexEntry]>` snapshot with disk persistence and stale-while-revalidate.
- Icons as short `icon_store` URLs (not base64), content-deduped, single-flight.
- Hardened Everything DLL loading (Authenticode pin, restricted search) and highlighted names requested.
- `$state.raw` for result arrays, selection kept by identity across interim payloads, and an optimistic input draft so typing never lags.
- Safety tiers: calculator first, URL handling, weak Quick Commands never implicitly selected, final-only withholding, activation re-resolved by id + record key.
- Deterministic total ordering; usage privacy (hashed keys, capped).
- The scope categories themselves are a good UX model. The problem is only *where* the filtering happens (ACC-07).

## 7. Not covered
- No live timing, build or test run. The Everything run-count sort on large result sets (`everything.rs:377-443`) and the cost of `window_snap::previous_window` were not measured.
- Not inspected in depth: calculator, web, plugins, quick_commands, clipboard, window_actions internals (small in-memory providers); `scoring.rs:700-1230` (phase harness); `topBarSearchActivation/Actions.ts`; `SearchActionPanel`; CSS reflow.
- Live checks worth doing (need consent): launch Discord or Slack from search (SB-04); search right after boot while Everything loads (SB-03); `chrome` duplicates with the real Everything SDK (ACC-08).
