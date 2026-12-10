# Island News tab: implementation handoff

Status: implemented (P1 + P2; P3-A, P3-B and P3-C1 backend/model/controller done, P3-B Following UI done, P3-D pending). Where this document and the source differ, the source wins; see "Implementation reconciliation" at the end of section 13 and `docs/architecture/island-news.md`. Visual reference: `docs/mockups/island-news-tab-final.html`. Open it, use **Show component names**, and match the names in section 4. Earlier explorations, for history only: `docs/mockups/island-news-tab-mockups.html`, `-v2.html` and `-v3.html`.

This document is written for an agent with no prior context. Read it in full, then read the files in section 14 before editing. Runtime source and tests outrank this document. If they disagree, follow the source and fix this file.

---

## 1. Goal and scope

1.1 Add **News** as the third tab of the island panel carousel (Media, Weather, News) and as the third page of the top-bar island pill.

1.2 The tab shows a Google News-style feed from a fixed list of outlets:
- **Top stories**, clustered by event and the same for everyone.
- **For you**, ranked by a local, soft-personalisation model.
- **Local** and topic sections.
- **Full coverage** for a story cluster.
- **Following**, which holds topics, sources and the learning controls.

1.3 Phase 2 adds an in-panel article reader (R1). It opens by morphing out of the clicked row. Articles never open in a browser tab unless the user asks.

1.4 Phases (details and acceptance in section 12):

| Phase | Ships |
|---|---|
| P1 | Feed UI (G1 layout), Rust feed backend, clustering, personalisation, `news` UI-state section, pill page 3, carousel tab 3 |
| P2 | R1 reader: extraction backend, image proxy, reader UI, In short, text options, reader states |
| P3 | Extras: user-added outlets, extra regions, image thumbnails from outlet CDNs if deferred in P1, keyboard shortcuts beyond section 3.8 |

1.5 Out of scope:
- Accounts, sign-in, comments, notifications and push.
- Any server of ours: everything runs on this PC.
- AI summaries. "In short" is extractive and uses the article's own sentences (section 5.8).
- Opening remote pages inside an iframe or webview. The CSP forbids it, and so does this design.

## 2. Constraints carried from the codebase

These rules already apply to the Weather tab and must hold for News too.

2.1 **The renderer never touches the network.** `tests/components/island-source-guard.test.ts` scans `src/components/IslandPanelSurface.svelte`, `src/components/island/**`, `src/features/island/**`, `src/lib/islandPanel.ts` and `src/lib/panelGeometryIpc.ts`. It forbids all of the following:
- `fetch(`, `XMLHttpRequest`, `WebSocket`, `EventSource` and `sendBeacon`;
- any `http(s)://` URL except `icon.localhost`;
- direct `@tauri-apps/api/core` imports;
- the generic UI-state writer (`saveUiState` / `save_ui_state`);
- `localStorage`.

News code lives under those folders, so it is covered automatically. Section 9 extends the guard.

2.2 **Rust owns every request and every write.**
- Calls go through `invoke` from `src/ipc/invoke.ts`, with names from `src/ipc/commands.ts`, which is generated through `src/ipc/bindings.ts` from `src-tauri/ipc/commands.json`.
- The panel writes only its own section, through a dedicated command, as `save_weather_state` does.

2.3 **CSP.** `src-tauri/tauri.conf.json` allows `img-src 'self' data: asset: blob: icon: http://icon.localhost` and `connect-src 'self' ipc: http://ipc.localhost`. News images therefore travel as bytes over IPC and are shown as `blob:` URLs. This is the same pattern `src/components/island/radarMap.ts` uses for `jsmap://` map tiles through `weather_map_resource`. **No CSP change is needed.**

2.4 **Panel sizes.**
- The panel is resizable from 380x600 up to 1600x1200 (`src/features/island/panelLayout.ts`, which mirrors `src-tauri/src/panel_geometry/bounds.rs`).
- The layout tiers use **content** width, which is the window width minus 2px:

| Tier | Content width | Constant |
|---|---|---|
| compact | < 518 | (default) |
| medium | 518 to 677 | `TIER_MEDIUM_MIN = 518` |
| wide | 678 to 1037 | `TIER_WIDE_MIN = 678` |
| xwide | ≥ 1038 | `TIER_XWIDE_MIN = 1038` |

Use `@container island (min-width: 518px | 678px | 1038px)`, as `src/components/island/IslandWeatherTab.svelte` does. Add the News CSS to the same source guard that pins those thresholds (see `tests/islandPanelLayout.test.mjs`).

2.5 **The Esc rule is innermost first.** `handleKeydown` in `src/components/IslandPanelSurface.svelte` returns early when `event.defaultPrevented` is set. Children handle their own Escape and prevent the default; otherwise the surface closes its sheets and then hides the panel. News follows the same contract (section 3.9).

2.6 **Privacy.** Nothing about requests, stories read or reading behaviour is logged. The only things persisted are the `news` UI-state section (section 7) and nothing else. Follow the module doc comment at the top of `src-tauri/src/weather.rs`.

## 3. UX specification

The mockup is the visual source of truth. This section is the behavioural one.

### 3.1 Structure (component tree)

```
IslandCarousel (existing; gains a third tab)
NewsTab
 ├─ NewsHeader           date, "Updated 12:40", Refresh button
 ├─ NewsSectionPills     tablist: Home, For you, Following, Local, then topic pills
 ├─ feed (tabpanel)
 │   ├─ NewsFeedState    loading | empty | failed | offline banner
 │   ├─ NewsSectionHeading  (button: opens that section's pill)
 │   ├─ NewsClusterCard  lead NewsStoryRow + up to 2 related rows + "Full coverage"
 │   └─ NewsStoryRow     source, headline, age, reason, NewsCoverageChip, ⋮
 ├─ NewsFullCoverage     replaces header+pills+feed while open
 ├─ NewsFollowing        body of the Following pill
 ├─ NewsStoryMenu        ⋮ menu (role=menu)
 ├─ NewsToast            one at a time, with Undo
 └─ NewsReader (P2)      overlay over the News area (the carousel header stays visible)
     ├─ NewsReaderBar    Back, title (after collapse), Aa, Open in browser, NewsReaderProgress
     ├─ NewsReaderHero
     ├─ NewsReaderSummary   "In short"
     ├─ body blocks
     ├─ NewsReaderEnd    source note, More/Less like this, Up next, Back to News
     ├─ NewsReaderTextMenu  Aa popover
     └─ NewsReaderFallback  could not extract | paywall
```

### 3.2 Layout per tier

| Tier | Home layout |
|---|---|
| compact (380 default) | One column: Top stories (4 clusters), For you (5 rows), Local (2), then Tech, Science, World (2 each, chosen per section 6.9). 16px side padding. |
| medium | Same single column, 20px side padding. |
| wide | Two columns (1.2fr / 1fr, 28px gap, 1px rule). Left: Top stories. Right: For you, Local, then topics. The first heading of each column sticks as a compact uppercase label (the G4 borrowing). |
| xwide | Three columns (1.25fr / 1fr / 1fr). Left: Top stories. Middle: For you and Local. Right: topic sections. Each column's first heading is sticky. |

Full coverage uses two columns from wide up: Top coverage on one side, Timeline and Topic on the other. In the reader, the hero height is 220 / 260 / 260 / 300 per tier and the body max width is the text-options width (section 3.7).

### 3.3 Row anatomy (NewsStoryRow)

- **Source line:** outlet favicon (14px; served through `news_image`, or a monogram tile while missing) and the outlet name (11px, 600).
- **Headline:** 14px/1.32, 600, clamped to 3 lines. Lead rows in a cluster use 16px. Related rows use 13px, 500 weight and 2 lines.
- **Foot, left to right:**
  - age ("2 h ago");
  - reason (For you only, section 6.7);
  - coverage chip `+N`, on For you and topic rows only, when the cluster has more than one visible source. It opens Full coverage and is named "Full coverage: N+1 sources";
  - the ⋮ button, always last.
- **Thumbnail:** 76px square on the right; 92px for a cluster lead; 64px in secondary sections. In P1 it is a topic-tinted placeholder unless images ship (open decision 13.4).
- **Hit target:** the whole row is one `button` (absolute, behind the text). Its name is "{headline}. {outlet}, {age} ago", with ". Read" appended when read. The ⋮ button and the chip sit above it and are separate tab stops.
- **Read rows** use a dimmed headline (`--js-fg-4`).

### 3.4 Clusters and Full coverage

- **NewsClusterCard** shows:
  - the newest story as the lead, at large size;
  - up to 2 related rows behind a 2px left rule;
  - a "Full coverage" pill button (hidden when the cluster has one source).
- **NewsFullCoverage** replaces the header, pills and feed. It shows:
  - a "‹ News" back button and the title "Full coverage · N sources";
  - a hero card for the lead story;
  - **Top coverage**: every member, newest first;
  - **Timeline**: oldest first;
  - **Topic**: a Follow toggle.
- Opening Full coverage moves focus to Back. Closing it restores focus to the control that opened it.

### 3.5 Sections and pills

Pills: Home, For you, Following, Local, then topics in a fixed order (Tech, Science, Space, World, Business, Climate, Health, Sports). Muted topics are hidden from the pills.

| Pill | Content |
|---|---|
| Home | Section 3.2 |
| For you | Up to 30 ranked rows (section 6) with reasons and chips |
| Following | NewsFollowing (section 3.6) |
| Local | Stories tagged `local` for the region (open decision 13.3), newest first; the subtitle names the region |
| Topic | Heading plus Follow toggle; stories of that topic ranked by `base` only (no personal weight) and grouped by cluster |

A section heading is a button. It switches to that section's pill.

### 3.6 Following

- **Topics you follow:** pressed chips; clicking unfollows.
- **Suggested from your reading:** dashed chips for topics past the suggest threshold (section 6.8).
- **More topics:** the rest.
- **Sources:** one row per outlet with its name, "N stories today", "you read this often" when outlet weight ≥ 0.2, and Hide/Show.
- **Privacy box:**
  - the text "For you learns from what you open and read on this PC. It fades over about two weeks and never leaves this PC.";
  - **Pause learning** (toggle) and **Forget my reading**. Forget is undoable through the toast.

### 3.7 Story menu and toasts

**NewsStoryMenu** (role=menu, 236px, anchored to ⋮, flips up near the bottom, stays inside the panel) has these items:
1. More stories like this
2. Fewer stories like this
3. Hide stories from {Outlet}
4. Copy link (Rust writes the clipboard: see 5.10)

A note at the bottom reads "Tunes For you on this PC only".

**NewsToast** (role=status, polite) behaves as follows:
- One toast at a time; a new one replaces the old.
- It stays 6 s and pauses while hovered or focused.
- It carries Undo for changes to the model or the filters.
- Undo restores the exact previous `news` state with a revision-checked save.
- Messages: "Fewer stories about Sports", "More stories about Space", "Hidden: Northwind Daily", "Following Tech", "Unfollowed Tech", "Reading history forgotten", "Link copied".

After a menu change, For you re-ranks **only rows below the acted row**, so the row under the pointer never moves. Hide removes that outlet's rows at once.

### 3.8 Feed states (NewsFeedState)

| State | When | UI |
|---|---|---|
| loading | First open with no cache, or Refresh with no cache | Header shows "Updating…" and a spinning, disabled Refresh. Pills are disabled. Five skeleton rows, `aria-busy=true`. |
| offline banner | A fetch failed but a cached feed exists | Banner "You're offline. Showing stories saved at HH:MM." with Retry; the feed stays usable |
| failed | A fetch failed and there is no cache | Icon, "Can't load the news", the explanation and **Try again** |
| empty | Every outlet hidden, or nothing visible after filters | "No stories to show", with **Show all sources** (primary) and **Choose sources** (opens Following) |
| partial | Some outlets failed | No banner. Their stories are simply absent and Following lists them as "Couldn't update" |

### 3.9 R1 reader (P2)

**Open:**
- The reader is an overlay over the News area. The carousel header stays visible and usable.
- The morph is a `clip-path: inset(...)` animation from the clicked row's rect to the full area: 380 ms, `cubic-bezier(.2,.8,.2,1)`. With reduced motion it is a 120 ms opacity fade.
- Focus moves to Back. A polite live region says "Opened {headline}".
- The open sends the open signal (section 6.2).

**Layout:**
- **Hero:** the lead image, or a topic tint. It parallaxes at 0.4x and fades over 260px of scroll.
- **Bar:** floats over the hero with translucent buttons. Past 150px of scroll it turns solid and fades in the title.
- **Progress:** a 2px accent line under the bar, as `role=progressbar` with `aria-valuenow` from 0 to 100.
- **Article head:** source line, then the h1 (1.38 × body size), then "By X · age · N min read", then the serif dek.

**"In short" (NewsReaderSummary):**
- A disclosure button with `aria-expanded` and `aria-controls`, open by default, labelled "from the article".
- It shows up to 3 sentences extracted per section 5.8. It is absent when there are none.

**Body:** paragraphs, h2/h3, blockquote, lists and figures with captions, all in a serif at `--fs`.

**NewsReaderEnd:**
- A source note with a link-style button to the original page.
- "More like this" / "Less like this" chips (`aria-pressed`) that send signals and show a toast.
- An **Up next** card: the next unread For you story. It opens with a fade, not the morph.
- **Back to News**.

**Text options (NewsReaderTextMenu, the "Aa" button):**
- This is a non-modal popover (role=dialog).
- **Text size** is a radiogroup: S 15, M 17, L 19, XL 22 px.
- **Line width** is a radiogroup: Narrow 520, Normal 620, Wide 760 px. It is hidden below the medium tier, where a note says "Line width applies when the panel is wider".
- Arrow keys move within each group. Values persist in `news.reader` (section 7).

**Close:**
- Back, Esc or Back to News close the reader.
- The animation is the reverse clip into the row (300 ms), or a fade under reduced motion.
- Focus returns to that row's hit button, the row is marked read, and the live region says "Back to News".
- If the row is gone (for example its outlet is now hidden), focus goes to the feed tabpanel.

**Reader states:**

| State | UI |
|---|---|
| loading | Skeleton hero and lines, `aria-busy`, with the source and headline already shown |
| unsupported (couldn't extract) | Hero, source and headline, then NewsReaderFallback: "This story can't be shown here", "The reader can't show stories from {Outlet}. Open the original to read it." (one neutral wording for both policy and extraction failure). Buttons: **Back to stories** (primary) and **Open in browser** |
| paywall | Hero, head, dek and the first paragraph fading out (`aria-hidden`), then "{Outlet} keeps this story for subscribers". Same two buttons |
| error (offline or timeout) | Same card with "Couldn't load this story" and **Try again** in place of Back as the primary action |

**Open in browser** is the only way out of the island. It calls `news_open_original` (section 5.10) and shows no toast; the browser coming to the front is the feedback.

### 3.10 Keyboard map

| Where | Keys | Action |
|---|---|---|
| Pills (tablist) | ←/→, Home/End | Move and activate (automatic activation, like the carousel) |
| Feed rows | ↓/↑ on a row's hit button | Next or previous row hit in the feed; scrolls it into view |
| Row | Enter/Space | Open the reader (P2). In P1, open Full coverage for clusters, otherwise the original in the browser |
| ⋮ | Enter/Space/↓ | Open the menu and focus the first item |
| Menu | ↑/↓ wrap, Home/End, Enter, Tab | Move; activate; Tab closes and returns to ⋮ |
| Text options | ←/→ within a radiogroup | Change size or width |
| Carousel (existing) | Ctrl+PageUp/PageDown, 1/2/3 | Change tab. Digits are ignored in editable fields and while the reader is open |

### 3.11 Esc ladder (innermost first)

Each step calls `preventDefault()`, so the surface's handler does nothing.

1. Story menu open: close it and focus ⋮.
2. Text options open: close them and focus Aa.
3. Reader open: close it (reverse morph) and focus the row.
4. Full coverage open: close it and focus its opener.
5. Otherwise News does not handle Esc. `IslandPanelSurface` hides the panel, as today.

The mockup shows a toast at step 5, but only because it cannot hide a real window.

### 3.12 Accessibility

| Element | Role and name |
|---|---|
| Pills | `role=tablist` "News sections"; each `tab` has `aria-controls` pointing at the feed `tabpanel` (`aria-labelledby` the active tab) |
| Section | `section` with a heading; the heading button reads "{Section}, see all" |
| Cluster | `section` named "Story: {lead headline}"; related list is a `ul` named "More coverage" |
| Row | `article`; the hit is a `button` (see 3.3); ⋮ is "More options for: {headline}" with `aria-haspopup=menu` and `aria-expanded` |
| Chip | "Full coverage: N sources" |
| Full coverage | `region` labelled by its title |
| Reader | `region` labelled by the h1; bar buttons "Back to News", "Text options" (`aria-haspopup=dialog`, `aria-expanded`), "Open in browser" |
| Live regions | One polite region per panel for opened and closed reader, toasts with "Undo available", and "Stories updated" after Refresh |

- **Focus:** visible 2px focus rings on every control. The row ring is inset. The reader never traps focus, because it is not modal.
- **Reduced motion:** no morph (fade instead), no parallax, no shimmer, no toast rise.
- **Forced colors:**
  - borders on the panel and every popover;
  - art tiles become Canvas with a GrayText border;
  - selected pills, radios, pressed chips and the primary button use Highlight/HighlightText;
  - progress uses Highlight;
  - hero washes are hidden.

Check these against `tests/focusIndicatorForcedColors.test.mjs` patterns.

### 3.13 Pill glance and paging

- `ISLAND_TABS` in `src/features/island/carousel.ts` becomes `['media', 'weather', 'news']`. Digits 1 to 3 work automatically through `tabForDigit`.
- **Pill page 3:** a newspaper glyph, then the glance text, then 3 pips.
  - The glance is the top story headline from the **last fetched feed**, truncated by the existing 6.25rem glance cap. The pill stays within 12rem.
  - With no feed yet, the glance is "Top stories".
- **Accessible name:** "News, 3 of 3: {full headline}. Opens the island hub." This follows `islandAriaLabel()` in `src/features/island/island.ts`.
- **The glance never fetches.** `island-glance` gains `news: { headline, outlet } | null`, filled from the Rust feed cache (section 5.7). With no cache it is `null`.
- **Wash:** a neutral warm-to-cool gradient, clamped to the same contrast floor as the other washes (`src/features/island/pillWash.ts`).

### 3.14 Dialog name and lastTab

- **Dialog name.** The dialog in `IslandPanelSurface.svelte` (`aria-label="Media and weather"`) is renamed to **"Island hub"**, matching the pill's "Opens the island hub". Update everywhere the old name is pinned:
  - `tests/browser/specs/island-carousel.spec.mjs` (`dialog()` helper);
  - component tests under `tests/components/island-*.test.ts`;
  - `master_spec.md`.
- **lastTab:** `weather.lastTab` widens from `media|weather` to `media|weather|news`:
  - Rust: `WeatherTab` in `src-tauri/src/weather.rs` gains `News`.
  - Validation: `validate_weather` in `src-tauri/src/ui_state.rs` accepts `"news"` (currently `Some("media" | "weather")`).
  - Renderer: `openingTab` and `requestedTab` in `carousel.ts`, plus `weatherModel.ts` parsing.
  - The pill: `set_island_page` already takes `WeatherTab`.
  - The section keeps `version: 1`. Older builds reject `news` with the "Weather units or tab are not supported" error, which is an accepted forward-compatibility limit; note it in `master_spec.md`.

## 4. Component and module plan (renderer)

Mirror the Weather tab: a Svelte tab component, a controller class, and pure modules.

| File (new) | Role | Mirrors |
|---|---|---|
| `src/components/island/IslandNewsTab.svelte` | NewsTab: header, pills, states, home and section bodies, toast, Esc steps 1 to 4 | `IslandWeatherTab.svelte` |
| `src/components/island/NewsStoryRow.svelte` | Row, hit button, chip, ⋮ | — |
| `src/components/island/NewsClusterCard.svelte` | Cluster card | — |
| `src/components/island/NewsStoryMenu.svelte` | Menu with roving focus | the city picker's own key handling |
| `src/components/island/NewsFullCoverage.svelte` | Full coverage view | `WeatherCityManager.svelte` (a sub-view with its own Esc) |
| `src/components/island/NewsFollowing.svelte` | Following body | — |
| `src/components/island/NewsReader.svelte` (P2) | Reader overlay, morph, bar, progress, end block | — |
| `src/components/island/NewsReaderTextMenu.svelte` (P2) | Aa popover | — |
| `src/components/island/newsController.svelte.ts` | Section parse, optimistic save queue, in-memory feed and article caches, refresh timer while visible | `weatherController.svelte.ts` |
| `src/components/island/newsView.ts` | IPC result to view models; error kind mapping | `weatherView.ts` |
| `src/features/island/newsModel.ts` | `NewsState` type, `DEFAULT_NEWS_STATE`, `parseNewsState` (rejects, never clamps), topic and outlet ids | `weatherModel.ts` |
| `src/features/island/newsRank.ts` | Pure ranking (section 6): `decayed`, `applySignal`, `affinity`, `rankForYou`, `topStories`, `suggestedTopics` | — |
| `src/features/island/newsFormat.ts` | Age text, reason text, aria names, glance text | `island.ts` helpers |

**Rules:**
- Svelte 5 runes, matching neighbouring files. Load the `svelte-code-writer` and `svelte-core-bestpractices` skills before editing.
- Use design tokens only: `--js-*`. `tests/colorTokenGuard.test.mjs` and `tests/designSystemGuard.test.mjs` apply.
- Use no `{@html}` in any News component. Article blocks render from typed data (section 5.8). Add this to the source guard.
- Rows and clusters must be keyed (`{#each ... (story.id)}`) so the re-rank-below rule (3.7) does not remount the acted row.

**Surface changes (`src/components/IslandPanelSurface.svelte`):**
- Mount `IslandNewsTab` for tab `news`.
- Rename the dialog.
- Keep the Esc chain: News handles its own steps and prevents the default.

## 5. Backend plan (Rust)

### 5.1 Modules

| File (new) | Content | Modelled on |
|---|---|---|
| `src-tauri/src/news.rs` | Commands, the error enum, the shared client, the in-memory feed cache, `apply_news_state` | `src-tauri/src/weather.rs` |
| `src-tauri/src/news/outlets.rs` | The constant allowlist (5.3) | the host constants at the top of `weather.rs` |
| `src-tauri/src/news/feed.rs` | RSS 2.0 and Atom parsing into `NewsStory`; text sanitising | `parse_geocoding` / `parse_forecast` in `weather.rs` |
| `src-tauri/src/news/cluster.rs` | Clustering and topic tagging (5.5, 5.6), pure | `src-tauri/src/island_glance/policy.rs` (pure policy split) |
| `src-tauri/src/news/reader.rs` (P2) | Article fetch, extraction and paywall detection into `NewsArticle` | — |
| `src-tauri/src/news/image.rs` (P2, or P1 if thumbnails ship) | `news_image` byte proxy | `weather_map_resource` in `src-tauri/src/weather_radar.rs` |
| `src-tauri/src/news_tests.rs`, `src-tauri/src/ui_state_news_tests.rs` | Unit tests | `weather_tests.rs`, `ui_state_weather_tests.rs` |
| `src-tauri/tests/news_wiring.rs` | Wiring contract (5.9) | `src-tauri/tests/weather_wiring.rs` |

Register the modules in `src-tauri/src/main.rs` next to `mod weather;`.

### 5.2 Commands

All commands are `async`, and the `island-panel` window is the only caller. Each one:
- authorizes first with `crate::ipc::policy::authorize(&window, "<name>")?`;
- refuses once the exit is accepted (`crate::graceful_exit::while_running`; for writes, `admit_mutation`).

The pattern is exactly that of `weather_forecast` and `save_weather_state`.

| Command | Args | Returns | Notes |
|---|---|---|---|
| `news_feed` | `force: bool` | `NewsFeed { stories: Vec<NewsStory>, clusters: Vec<NewsCluster>, fetchedAtMs: i64, failedOutlets: Vec<String>, stale: bool }` | Serves the cache if it is younger than 10 min and `force` is false. `force` is honoured at most once per 60 s; sooner returns the cache. Feeds are fetched in parallel (at most 4 at a time). A failed outlet keeps its last stories for up to 1 h. Returns `stale: true` plus the cache when every fetch fails; returns `Offline` only when there is no cache. |
| `news_article` (P2) | `storyId: String` | `NewsArticle { status: "ok" \| "paywall" \| "unsupported", title, byline: Option, publishedMs: Option, readMinutes: u16, summary: Vec<String>, blocks: Vec<NewsBlock>, heroImageId: Option<String> }` | `storyId` must be in the current cache; otherwise `NotFound`. Only that story's link is fetched. |
| `news_image` (P2) | `imageId: String` | raw bytes via `tauri::ipc::Response` | Opaque id from the feed or an article, mapped in memory to a URL; never a URL from the renderer. Hand-typed in `src/ipc/rawCommands.ts`, like `weather_map_resource`. |
| `news_open_original` | `storyId: String` | `()` | Opens the cached link in the default browser through `crate::search_panel::open_search_url_blocking`, on the interactive worker. |
| `news_copy_link` | `storyId: String` | `()` | Writes the cached link to the clipboard. The renderer never sees or handles the URL beyond display. |
| `save_news_state` | `value: NewsState, expectedRevision: Option<u32>` | `u32` revision | Validates and writes only the `news` section. Retries `Stale` up to 3 times internally, like `apply_weather_state`. Calls `crate::ui_state::notify_changed`. |

Wire types are camelCase serde structs with `specta::Type`. Register them in `src-tauri/src/ipc/bindings.rs` beside `WeatherCity` / `WeatherState` / `WeatherForecast`, then run `npm run bindings:generate`. `npm run bindings:check` is part of `npm run check`.

### 5.3 Registration checklist (every place to touch)

1. **`src-tauri/ipc/commands.json`:**
   - one entry per command with `"windows": ["island-panel"]`, `"thread": "async"` and a privacy `note`;
   - `news_image` also needs a `raw_response` note;
   - the array **must stay sorted by name** (`build.rs` fails closed otherwise).
2. **`src-tauri/build.rs`** generates the handler macro, the `contracts::commands` constants (`src-tauri/src/contracts.rs` includes them) and `src-tauri/capabilities/generated/island-panel.json`. Rebuild and commit the regenerated capability file and the new `src-tauri/permissions/autogenerated/*.toml` files.
3. **`src-tauri/src/ipc/bindings.rs`:** the `.typ::<...>()` lines for the new types.
4. **`src/ipc/rawCommands.ts`:** the typed wrapper for `news_image`.
5. **`src-tauri/src/ipc/policy.rs`:** needs no edit. `authorize_label` reads `allowed_windows(command)` from the generated inventory. Do check `src-tauri/src/ipc/auth_guard_tests.rs` and `src-tauri/src/ipc/inventory_guard_tests.rs` for lists or counts that must grow.
6. **UI state:** add a `News` variant to `UiStateSectionName`, plus a `news` field in the document, the snapshot and the migrate request, and `validate_news` in `src-tauri/src/ui_state.rs`.
   - Renderer side: `UI_STATE_SECTIONS` and the first-paint key map in `src/lib/uiState.ts` (pattern: `weather: 'jasonshell.island.weather.v1'`).
   - Browser mock: the `SECTIONS` list and a `save_news_state` handler in `tests/browser/support/mockRustUiState.ts`.
7. **Feed topic:** `island-glance` gains a `news` field in `src-tauri/src/island_glance.rs` and `src-tauri/src/island_glance/policy.rs`. Keep it within the 2 KiB topic cap listed in `master_spec.md` (headline ≤ 120 chars, outlet ≤ 40).
8. **Wiring tests:** add `src-tauri/tests/news_wiring.rs` and `tests/newsWiring.test.mjs`, modelled on `src-tauri/tests/weather_wiring.rs` and `tests/weatherWiring.test.mjs`. Extend `src-tauri/tests/island_panel_wiring.rs` if it enumerates island-panel commands.

### 5.4 Fetching

- **Client:** a `OnceLock<reqwest::Client>` built like `weather::client()`, with the same settings except where noted:
  - `https_only(true)`;
  - `REQUEST_TIMEOUT` = 8 s;
  - `CONNECT_TIMEOUT` = 5 s;
  - `MAX_REDIRECTS` = 3, through the custom policy that allows a redirect only over https to the **same host** with no credentials. Reuse the logic; do not loosen it.
- **Size caps** are enforced on `Content-Length` **and** while streaming, as `weather::fetch` does:

| Resource | Cap | Note |
|---|---|---|
| Feed (RSS or Atom) | 512 KiB (`weather::MAX_RESPONSE_BYTES`) | |
| Article HTML (P2) | 3 MiB | Pages are large; parse with streaming limits |
| Image (P2) | 1.5 MiB | Plus a header-only dimension check: reject over 4096 x 4096 or over 16 MP. Content type must be `image/jpeg`, `png`, `webp` or `gif`; served bytes are unchanged. |
| Favicon | 64 KiB | |

- **User agent:** a fixed one, as the radar's `RADAR_USER_AGENT` is (`concat!("JasonShell/", env!("CARGO_PKG_VERSION"), " (island news)")`).
- **Allowlist** (`outlets.rs`): `struct Outlet { id: &'static str, name: &'static str, feeds: &'static [(Topic, &'static str)], article_hosts: &'static [&'static str], image_hosts: &'static [&'static str] }`.
  - Feed URLs are constants. The renderer can only name outlet ids.
  - A story whose link host is not in that outlet's `article_hosts` is **dropped** at parse time; this blocks SSRF through feed links.
  - Images are fetched only from `image_hosts` of the same outlet.
  - Which outlets go in the list is open decision 13.1.
- **Refresh:** only while the panel is open **on the News tab** and visible.
  - Fetch on open if the cache is older than 10 min (Weather's `FRESH_MS`).
  - Fetch every 15 min while open (Weather's `REFRESH_MS`).
  - Manual Refresh sets `force`.
  - No background refresh and no prefetch from the pill.
- **Cache:** in memory only. It is dropped 30 min after the last News view and on exit. Stories are never written to disk.

### 5.5 Parsing and sanitising

- **Formats:** RSS 2.0 and Atom. Pick the XML parser in review; `quick-xml` is common. A new crate is a `Cargo.toml` decision: note it in the PR and keep `default-features = false`.
- **Text fields** (title, description, author):
  - decode entities, strip all tags, collapse whitespace;
  - reject control characters;
  - cap at title 200 chars and description 600 chars;
  - drop items with an empty title or link.
- **Time:** parse `pubDate` or `updated`. Drop items older than 48 h or more than 1 h in the future.
- **Story id:** `sha256(outlet_id + canonical link)` truncated to 16 hex characters. `sha2` is already a dependency.
- **Caps:** at most 40 items per feed and 300 stories in total, newest first.

### 5.6 Clustering and topic tagging

- **Tokens:**
  - lowercase the title;
  - fold accents (the `unicode-normalization` crate is already used for search);
  - drop punctuation, stopwords (a small constant list) and tokens shorter than 3 characters;
  - strip a trailing `s`.
- **Similarity:** two stories join when all of these hold:
  - Jaccard(tokens) ≥ 0.35;
  - they share at least 2 tokens;
  - their publish times are within 36 h of each other.
- **Grouping:** union-find over all pairs, which is O(n²) on ≤ 300 items. Cap a cluster at 12 members; overflow becomes its own cluster.
- **Lead and order:** the cluster id is the lead story's id. The lead is the member with the highest summed similarity to the others, with ties going to the newest. Members are listed newest first.
- **Coverage breadth** = number of distinct outlets in the cluster. It feeds `pop` (section 6).
- **Topic:**
  - each allowlisted feed URL is bound to one topic in `outlets.rs`;
  - stories from general feeds get a topic from a constant keyword table, falling back to `world`;
  - `local` comes only from feeds bound to the chosen region (open decision 13.3).

### 5.7 Glance

After each successful feed build, store `{ headline, outlet }` of `topStories()[0]` (section 6.6) in the glance cache. Wake the `island-glance` refresher to re-notify. The glance never triggers a fetch.

### 5.8 Reader extraction (P2)

1. **Fetch** the story link: allowlisted host, 3 MiB cap, same redirect policy.
2. **Paywall checks** run before extraction:
   - HTTP 401, 402 or 403;
   - JSON-LD with `isAccessibleForFree: false` (ignored for outlets with `ignore_jsonld_paywall`, The Verge only; see section 15);
   - a per-outlet marker selector in `outlets.rs`.

   Any of these gives `status: "paywall"` with the title, byline and dek, and at most the first paragraph.
3. **Find the main content:**
   - try `<article>` first, then `[itemprop=articleBody]`;
   - otherwise pick the block element with the best text density, meaning text length divided by link-text length, with a minimum of 3 paragraphs.
4. **Emit typed blocks, never HTML.** This is the strict tag subset:
   ```rust
   enum NewsBlock {
       Paragraph { spans: Vec<Span> },
       Heading { level: u8 /* 2|3 */, text: String },
       Quote { text: String },
       List { ordered: bool, items: Vec<String> },
       Image { image_id: String, alt: String, caption: Option<String> },
   }
   enum Span { Text(String), Em(String), Strong(String), Link { text: String, href: String } }
   ```
   - Everything else is dropped: scripts, styles, iframes, forms, ads, share bars, nav and comments.
   - Links are kept only if they are `https`. They are shown with their host and opened only through `news_open_original`-style launching of that exact link; add a `linkIndex` variant if needed.
   - Images are kept only from `image_hosts` and become opaque ids.
   - Caps: 400 blocks, 20 images, 4000 characters per paragraph.
5. **Unsupported:** if fewer than 400 characters of paragraph text survive, return `status: "unsupported"`.
6. **"In short":** up to 3 sentences, taken in order from:
   - the article's `og:description` or `meta description`;
   - the first sentence of the first paragraph;
   - the first sentence after each of the first two `Heading` blocks.

   Deduplicate them and drop sentences under 40 or over 240 characters. This is extractive only, with no model and no network.
7. **Read time:** `readMinutes` = words / 230, rounded up, minimum 1.
8. **Cache:** at most 20 articles in memory (LRU), dropped with the feed cache.

### 5.9 Errors

`NewsError` mirrors `WeatherError`. Messages never contain a URL, a story id or a host.

| Kind | `IpcErrorCode` | Message |
|---|---|---|
| `offline` | `Unavailable` | "The news sources could not be reached" |
| `timeout` | `Timeout` | "The news sources took too long" |
| `badResponse` | `Unavailable` | "A news source sent an unusable answer" |
| `notFound` | `NotFound` | "That story is no longer available" |
| `invalidInput` | `Invalid` | "That news request is not valid" |
| `shuttingDown` | `Cancelled` | "The shell is closing" |

Attach the kind with `.with_detail("kind", ...)`; `src/components/island/weatherView.ts` `errorKind` shows the renderer side. Paywall and unsupported are **successful** results with a `status`, not errors. **Nothing is logged:** no `tracing` calls carrying URLs, titles, ids or timing per story.

### 5.10 Opening and copying links

`news_open_original` and `news_copy_link` read the link from the cache by `storyId`. The renderer cannot supply a URL. Opening reuses the existing ShellExecute path in `src-tauri/src/search_panel.rs` (`open_search_url_blocking`) behind the new command's own authorization.

## 6. Personalisation algorithm

Rust owns persistence. The ranking itself is a pure TS module (`src/features/island/newsRank.ts`) run in the renderer over the feed Rust returns, so it can re-rank instantly on feedback. A Rust mirror is not required.

### 6.1 State per topic and outlet

`{ w: number in [-1, 1], at: epoch ms of the last write }`. The effective weight decays with a 14-day half-life:

```
eff(w, at, now) = w * 0.5 ^ ((now - at) / 14 days)
```

Writes always start from the decayed value: `w' = clamp(eff(w, at, now) + delta, -1, 1)`, `at' = now`.

### 6.2 Signals

Signals are ignored while learning is paused.

| Signal | Topic Δ | Outlet Δ |
|---|---|---|
| Open a story (row, chip lead, Up next) | +0.12 | +0.036 |
| Reader dwell < 8 s (bounce) | −0.06 | −0.018 |
| Reader dwell 8 to 45 s | 0 | 0 |
| Reader dwell 45 to 120 s | +0.05 | +0.015 |
| Reader dwell > 120 s, or progress ≥ 90 % | +0.08 | +0.024 |
| More stories like this (menu or reader end) | +0.30 | +0.09 |
| Fewer stories like this | −0.30 | −0.09 |
| Follow topic | (flag, see 6.3) | — |
| Hide outlet | (filter) | — |

- Dwell is measured while the reader is visible and the panel focused. It is sent once, on close.
- In P1, with no reader, only open and More/Fewer apply.

### 6.3 Score (For you)

```
recency(s)  = 0.5 ^ (ageHours / 12)
pop(s)      = min(1, (distinctOutletsInCluster - 1) / 5)
base(s)     = recency * (0.4 + pop)
affinity(s) = 1 + clamp(0.8 * (effTopic + 0.4 * followed) + 0.3 * effOutlet, -0.6, +1.0)
score(s)    = base * affinity
```

### 6.4 Greedy selection with diversity

```
pool = leads(visible, non-local, topic not muted, cluster not shown above), sorted by score
out = []
while pool not empty and out.length < 30:
  slot = out.length + 1
  if slot % round(1 / EXPLORE) == 0:              # EXPLORE = 0.2 -> every 5th slot
    pick = best base() in pool where |effTopic| < 0.15, not followed, not muted
    if pick: mark "New for you"; take it; continue
  run = consecutive same-topic count at the end of out
  for s in pool:
    adj = score(s)
        * (outletCountInOut[s.outlet] >= 2 ? 0.5 : 1)        # outlet diversity cap
        * (s.topic == last.topic ? [1, .7, .5, .4][min(run, 3)] : 1)   # topic-run fade
  take max adj
```

Ties go to the newer story, then to the story id. The result is deterministic for a given feed and state.

### 6.5 Worked numbers

The state: Tech followed with w 0.45; Signal & Noise outlet 0.30; Northwind Daily outlet 0.10; Climate 0.20; Sports −0.25.

| Story | age | outlets | recency | pop | base | affinity | score |
|---|---|---|---|---|---|---|---|
| A Tech, Signal & Noise | 2 h | 3 | 0.891 | 0.4 | 0.713 | 1 + 0.8·0.85 + 0.3·0.30 = 1.77 | **1.262** |
| B Climate, Northwind | 1 h | 4 | 0.944 | 0.6 | 0.944 | 1 + 0.16 + 0.03 = 1.19 | **1.123** |
| C Sports, single source | 1 h | 1 | 0.944 | 0 | 0.378 | 1 − 0.20 = 0.80 | **0.302** |

- **Decay:** Tech 0.45 untouched for 14 days becomes 0.225; after 28 days, 0.1125. After 28 days Tech counts as explorable (below 0.15) unless followed.
- **"Fewer" on Sports** moves −0.25 to −0.55. Affinity becomes 1 − 0.44 = 0.56, so C scores 0.211 and sinks, but is not removed.
- **The clamp bounds affinity at ×2.0:** w 1.0, followed, and outlet 1.0 would give 1 + 1.42 before the clamp. It is never below ×0.4, which keeps the model soft.
- **Third story from Signal & Noise:** an A-like 1.262 becomes 0.631 at selection time.

### 6.6 Top stories are never personalised

Order is `base(s) * (1 + 0.15 * (clusterSize - 1))` over cluster leads. Explicit user filters still apply (hidden outlets, muted topics); learned weights and follows never do. Home shows 4; the "Top stories" pill shows 12.

### 6.7 Reasons on For you rows

Precedence:
1. "New for you" (exploration slot);
2. "You follow {Topic}";
3. "Because you read {Topic}" (effTopic ≥ 0.3);
4. no reason.

### 6.8 Suggested topics

- A topic is suggested when effTopic ≥ 0.35, it is not followed and not muted, and it is not in `dismissed` (dismissals expire after 30 days).
- The suggestion fades out once effTopic < 0.25 (hysteresis).
- Following a suggestion clears it.

### 6.9 Home topic sections

Pick 3 topics:
1. followed topics first, by effTopic;
2. then other topics by effTopic, excluding muted.

If fewer than 3 qualify, fill with Tech, Science and World. Each section shows 2 cluster leads ranked by `base`.

### 6.10 Pause and Forget

- **Pause** sets `learning: false`. Ranking keeps using the stored weights.
- **Forget** clears `topics`, `outlets`, `read` and `dismissed`. It keeps the explicit choices (`followed`, `muted`, `hiddenOutlets`, `reader`).
- Both are undoable through the toast.

## 7. Persistence: the `news` UI-state section

The section is owned by Rust and written only through `save_news_state`. It is modelled on the `weather` section (`validate_weather` in `src-tauri/src/ui_state.rs`, `MAX_WEATHER_BYTES = 16 KiB`, `MAX_WEATHER_CITIES = 10`).

```jsonc
{
  "version": 1,
  "learning": true,
  "topics":   { "tech": { "w": 0.45, "at": 1765190000000 } },  // keys ⊆ fixed topic ids (≤ 16)
  "outlets":  { "sn":   { "w": 0.30, "at": 1765190000000 } },  // keys ⊆ allowlist ids (≤ 32)
  "followed": ["tech"],                                       // unique, ⊆ topic ids, ≤ 16
  "muted":    [],                                             // unique, ⊆ topic ids, ≤ 16, disjoint from followed
  "hiddenOutlets": [],                                        // unique, ⊆ allowlist ids, ≤ 32
  "dismissed": [{ "topic": "space", "at": 1765190000000 }],   // ≤ 16
  "read": [{ "id": "9f1c2a7b3d4e5f60", "at": 1765190000000 }], // ≤ 200, id = 16 lowercase hex
  "reader": { "size": "m", "width": "normal" }                // size s|m|l|xl, width narrow|normal|wide
}
```

**Validation rejects; it never clamps.** Any of these returns `IpcError::invalid(...)` naming the rule:
- unknown keys at any level (`deny_unknown_fields`, as `WeatherState`);
- a weight that is non-finite or outside [−1, 1];
- an `at` that is negative or more than 1 day in the future;
- duplicates;
- an unknown topic or outlet id;
- a list over its cap;
- a serialized size over 16 KiB.

An `id` must match `^[0-9a-f]{16}$`. The renderer prunes `read` entries older than 72 h and keeps the newest 200 before saving. Rust only validates.

**Saves:**
- Saves carry `expectedRevision`. On `Stale` the controller re-reads the section from the `ui-state` feed, re-applies the pending change and retries, as `weatherController.svelte.ts` does.
- Saves are serialized one at a time and coalesced: rapid feedback within 500 ms becomes one write.
- A failed save keeps the optimistic state for the session and logs only `console.error('Island panel: news save failed', kind)`.

**Privacy:**
- The section is local only. No field is ever sent anywhere.
- It holds no URLs, titles or text, only ids and numbers.
- Forget (6.10) is the user-facing wipe.

## 8. Security

8.1 **Source guard.** Extend `tests/components/island-source-guard.test.ts`:
- It must also forbid `{@html` in `src/components/island/News*.svelte` and `IslandNewsTab.svelte`.
- It must forbid `innerHTML` in the same files.
- Its existing remote-URL pattern must still pass: outlet URLs live only in Rust.

8.2 **CSP.** No change (2.3). Add a check to the News wiring test that `tauri.conf.json` `csp` still has no remote `img-src` or `connect-src` origin.

8.3 **Threats and mitigations:**

| Threat | Mitigation |
|---|---|
| Malicious HTML in feeds or articles | Text-only feed fields; typed `NewsBlock` output; no `{@html}`; source guard |
| SSRF through feed links, redirects or image URLs | Constant feed URLs; links dropped unless the host is in the outlet's `article_hosts`; same-host https-only redirects (max 3); image ids not URLs; `image_hosts` check |
| Size bombs (huge feeds, pages, images, decompression) | Byte caps on header and stream; image dimension check before return; block, image and paragraph caps |
| XML entity expansion | Parser with DTD and external entities disabled; reject `<!DOCTYPE` with an internal subset |
| Tracking through images | Only allowlisted image hosts; images are fetched by Rust with no cookies (the client has no cookie store) and served as blobs |
| Privacy leak through logs | No logging of URLs, ids, titles or timing; a test greps `news*.rs` for `tracing::` macros carrying these fields, like the weather wiring test's privacy rules |
| Open-redirect through "Open in browser" | Only cached, allowlisted links; the renderer cannot pass a URL |

## 9. Testing

E2E is required for each phase. Live Tauri or Windows shell smoke needs **explicit human consent**; never run it unasked.

### 9.1 Unit (TS)

These go in new files, `tests/newsRank.test.mjs` and `tests/newsModel.test.mjs`, beside `tests/weatherModel.test.mjs`:
- decay;
- signal application and clamping;
- the `affinity` bounds;
- the worked numbers in 6.5, exactly;
- exploration slots;
- the outlet cap and topic-run fade;
- determinism;
- suggested-topic hysteresis;
- Top stories ignoring weights;
- `parseNewsState` rejecting each bad shape;
- format and aria helpers.

### 9.2 Unit (Rust)

**`src-tauri/src/news_tests.rs`:**
- RSS and Atom fixtures, including malformed items;
- entity and HTML stripping and the caps;
- off-host links dropped;
- the redirect policy: same host only, max 3;
- size caps on header and stream;
- clustering fixtures: same event across outlets, near-miss titles, the 36 h window, the cap of 12;
- topic tagging;
- extraction fixtures: article, density fallback, unsupported, the paywall signals, the "In short" rules;
- the image dimension check;
- error kinds and messages free of URLs.

**`src-tauri/src/ui_state_news_tests.rs`:** every validation rule in section 7, and the revision behaviour.

### 9.3 Wiring

**`src-tauri/tests/news_wiring.rs`:**
- every command is in `commands.json`, sorted, with windows `["island-panel"]`;
- every command is in `src-tauri/capabilities/generated/island-panel.json`;
- each command handler calls `authorize` first;
- the bindings are registered;
- the privacy and no-logging rules hold.

**`tests/newsWiring.test.mjs`:** the renderer uses `IPC_COMMANDS` names only, and the controller has no generic writer.

### 9.4 Component

These use vitest and live in `tests/components/island-news-*.test.ts`, styled on `island-weather-tab.test.ts`:
- pills roving and activation;
- section heading navigation;
- row names;
- chip opens coverage;
- menu keys, toast and Undo;
- feed states;
- the Following toggles;
- the Esc steps calling `preventDefault`;
- reader states and focus return (P2).

### 9.5 Browser E2E

`tests/browser/specs/island-news.spec.mjs` follows the style of `tests/browser/specs/island-carousel.spec.mjs`:
- the production `IslandPanelSurface` in real Chromium at 380x600, plus resized runs at 760x600 and 1200x720;
- IPC mocked in `tests/browser/island-panel/main.ts`, with new fixture flags for feed, offline and empty states and article statuses;
- run with `npm run test:browser`.

### 9.6 Acceptance criteria to tests

| # | Criterion | Test |
|---|---|---|
| A1 | News is tab 3; dots, neighbours, 1/2/3, Ctrl+PageUp/PageDown reach it; `lastTab: "news"` persists across reload | E2E island-news, carousel cases; `ui_state_weather_tests.rs` accepts `news` |
| A2 | Home renders the tier layout with no horizontal overflow at 380, 760 and 1200 | E2E (scrollWidth ≤ clientWidth on the feed); screenshots |
| A3 | Pills switch sections with arrows/Home/End; headings open their section | Component plus E2E |
| A4 | For you order matches `rankForYou` for a fixture state; reasons and "New for you" shown | Unit (6.5) plus component |
| A5 | ⋮ menu keys work; Fewer/More/Hide show a toast; Undo restores the exact prior state; the acted row does not move | Component plus E2E (`save_news_state` call args) |
| A6 | Full coverage opens from cluster and chip; Esc and Back return focus to the opener | Component plus E2E |
| A7 | Following toggles follow, hide, pause and forget, each persisted through `save_news_state` only | Component plus E2E plus `newsWiring` |
| A8 | Loading, offline banner, failed and empty states render and recover | Component plus E2E fixture flags |
| A9 | No network, storage or generic writer in the renderer; no `{@html}` | `island-source-guard.test.ts` |
| A10 | Commands authorize, are island-panel only, and refuse after exit | `news_wiring.rs`, `news_tests.rs` |
| A11 | Section validation rejects every bad shape | `ui_state_news_tests.rs` |
| A12 | Pill page 3 shows the cached headline, has the correct aria name, and never fetches | `top-bar-island-pill.test.ts`, `tests/browser/specs/top-bar-island.spec.mjs`, `island_glance` policy tests (`src-tauri/tests/island_glance_policy.rs`) |
| A13 (P2) | Row opens the reader with the morph (fade when reduced); focus goes to Back; Esc ladder 1 to 5 holds | E2E with `reducedMotion` both ways |
| A14 (P2) | Reader states ok, loading, unsupported, paywall and error render; Back to stories focuses the row | Component plus E2E |
| A15 (P2) | Text size and width persist; width is hidden below medium | Component plus E2E resize |
| A16 (P2) | Extraction emits only typed blocks; images only through `news_image` blobs | `news_tests.rs` plus E2E (no remote requests) |
| A17 | Forced colors: selections visible, washes hidden | E2E `forcedColors: 'active'` like the carousel spec |

### 9.7 Gates before "Complete"

- `npm run check`;
- `npm test`;
- `npm run test:browser` (the News and carousel specs);
- `cargo test` for the new tests;
- `npm run docs:check`;
- a QA or adversarial review pass.

## 10. Docs to update on landing

- **`master_spec.md`, section "Island pill and panel":**
  - tab 3, dialog name, `lastTab` values;
  - the commands and their callers;
  - the `news` section with its caps;
  - the `island-glance` payload;
  - the privacy rules.

  Keep each entry at most 1200 characters (`npm run docs:check`, `scripts/docs-check.mjs`). Move detail to the architecture doc.
- **`README.md`:** a user-facing News paragraph covering what it shows, that learning is local, Pause and Forget, and that outlets are fixed.
- **New `docs/architecture/island-news.md`** (sibling of `docs/architecture/island-weather-radar.md`): pipeline, allowlist policy, clustering, ranking with formulas, extraction, and threat table.
- **`changelog.md`:** per `CHANGELOG_POLICY.md`.

## 11. Implementation order (suggested)

1. Widen the tabs:
   - `ISLAND_TABS`, `WeatherTab::News`, `validate_weather`;
   - the dialog rename and its tests;
   - a News tab stub showing the loading state.

   Run the existing carousel E2E.
2. Add the `news` section: Rust validation and tests, `src/lib/uiState.ts`, the mock, and `save_news_state`.
3. Build the Rust feed: allowlist, client, parse, cluster, `news_feed`, the wiring test.
4. Write `newsRank.ts` and `newsModel.ts` with the unit tests (the worked numbers first).
5. Build the feed UI components, the menu, toasts, Following and Full coverage. Add the component tests and the E2E.
6. Add the glance and pill page 3.
7. P2: `news_article`, `news_image`, the reader UI and their tests.

## 12. Phases and acceptance

| Phase | Done when |
|---|---|
| P1 | A1 to A12 and A17 pass; docs updated; reviewer approves; manual shell smoke listed as pending if consent is not given |
| P2 | A13 to A16 pass; extraction fixtures cover each allowlisted outlet's page layout; the architecture doc covers extraction |
| P3 | Each extra feature ships with its own acceptance criterion added here before work starts |

In P1, before the reader exists, a row click opens Full coverage for multi-source clusters and otherwise opens the original through `news_open_original`. P2 switches row click to the reader.

## 13. Open decisions (need the user)

13.1 **Outlets and licensing.**
- Which outlets go in the allowlist?
- Each one needs a check that its RSS terms permit display in a third-party app, and, for P2, whether in-app extraction of the full article is permitted.
- Prefer outlets that publish full-text or explicit reuse terms.
- Some may allow headlines only. For those, the reader shows the "can't be shown here" card by policy, using an `extract: false` flag in `outlets.rs`.

13.2 **User-added outlets.**
- P1 says no. Adding them later needs URL validation, a per-outlet host allowlist created at add time, and a cap.
- It would weaken the constant-host SSRF story, so it needs its own threat review.

13.3 **Local region source.**
- The proposal is the Weather **default city** (`weather.defaultCityId`), mapped to a region feed table.
- Hide the Local pill and section when there is no city or no feed for it. The alternative is a separate region picker in Following.

13.4 **Images in the feed.**
- Thumbnails need `news_image` in P1, which brings the image proxy forward.
- The alternative is to keep topic-tint placeholders until P2.
- This affects network use: up to about 30 small images per refresh.

13.5 **Parser crates.** XML (for example `quick-xml`) and HTML (for example `html5ever` or `scraper`) are new dependencies; confirm them.

### Decisions taken and implementation reconciliation

- **13.1 taken:** allowlist is BBC News, NPR, The Guardian, Ars Technica, The Verge, NASA, ESPN. Licensing of each outlet's RSS and extraction terms is still a pending human check. **Overridden by the user's P3 decision (section 15):** `extract` is now `true` for every outlet (it was `false` for all until licensing was confirmed); the flag mechanism stays as the policy switch, and for an outlet with it off the reader offers only the feed summary and Open in browser. Paywalls are still never worked around.
- **13.2:** superseded by P3-B (section 15): the user may add up to five outlets by feed address.
- **13.3 taken:** Local uses the Weather default city (else the first saved city) mapped to a region feed; Local is hidden when none matches.
- **13.4 taken:** `news_image` and its proxy ship with the P1 backend.
- **13.5 taken:** `quick-xml` and `scraper` (html5ever) are the parser crates.
- **Toast:** NewsToast uses the panel's single polite live region; it has no separate `role=status` (this supersedes section 3.7).
- **Pause learning** keeps a fixed label ("Pause learning") and exposes state with `aria-pressed`.
- **No gradients:** repo policy forbids them; the pill wash and surfaces use solid fills and inset shadows (this supersedes the gradient wash in 3.13).
- **Caption floor:** the smallest text is 12px (the 11px source line in 3.3 is 12px).
- **Inline article links** are shown as label plus host and are not clickable; the address never reaches the renderer (this supersedes the link handling in 5.8).

## 14. Pointers

**Mockup:** `docs/mockups/island-news-tab-final.html`.
- Component names in its annotation layer: NewsTab, NewsHeader, NewsSectionPills, NewsSectionHeading, NewsClusterCard, NewsStoryRow, NewsCoverageChip, NewsStoryMenu, NewsToast, NewsFullCoverage, NewsFollowing, NewsFeedState, NewsReader, NewsReaderBar, NewsReaderProgress, NewsReaderHero, NewsReaderSummary, NewsReaderTextMenu, NewsReaderEnd, NewsReaderFallback, TopBarIslandPill, IslandCarousel (existing).
- Its inline `forYou()` is a simplified version of 6.4 for demonstration. This document is the contract.

**Read before editing:**

| Area | Files |
|---|---|
| Renderer pattern | `src/components/island/IslandWeatherTab.svelte`, `src/components/island/weatherController.svelte.ts`, `src/components/island/weatherView.ts`, `src/features/island/weatherModel.ts`, `src/features/island/carousel.ts`, `src/features/island/panelLayout.ts`, `src/features/island/island.ts`, `src/components/island/IslandCarousel.svelte`, `src/components/IslandPanelSurface.svelte`, `src/components/TopBarIslandPill.svelte`, `src/lib/uiState.ts`, `src/ipc/invoke.ts`, `src/ipc/commands.ts`, `src/ipc/rawCommands.ts`, `src/components/island/radarMap.ts` |
| Backend pattern | `src-tauri/src/weather.rs`, `src-tauri/src/weather_radar.rs`, `src-tauri/src/island_glance.rs`, `src-tauri/src/island_glance/policy.rs`, `src-tauri/src/island_panel.rs`, `src-tauri/src/ui_state.rs`, `src-tauri/src/ipc/error.rs`, `src-tauri/src/ipc/policy.rs`, `src-tauri/src/ipc/blocking.rs`, `src-tauri/src/ipc/bindings.rs`, `src-tauri/src/graceful_exit.rs`, `src-tauri/src/search_panel.rs`, `src-tauri/src/main.rs`, `src-tauri/src/contracts.rs`, `src-tauri/build.rs`, `src-tauri/ipc/commands.json`, `src-tauri/capabilities/generated/island-panel.json`, `src-tauri/tauri.conf.json`, `src-tauri/Cargo.toml` |
| Tests to copy | `tests/components/island-source-guard.test.ts`, `tests/components/island-weather-tab.test.ts`, `tests/components/island-panel-carousel.test.ts`, `tests/components/top-bar-island-pill.test.ts`, `tests/weatherWiring.test.mjs`, `tests/weatherUiState.test.mjs`, `tests/weatherModel.test.mjs`, `tests/islandPanelLayout.test.mjs`, `tests/browser/specs/island-carousel.spec.mjs`, `tests/browser/specs/top-bar-island.spec.mjs`, `tests/browser/island-panel/main.ts`, `tests/browser/support/mockRustUiState.ts`, `src-tauri/src/weather_tests.rs`, `src-tauri/src/ui_state_weather_tests.rs`, `src-tauri/tests/weather_wiring.rs`, `src-tauri/tests/island_panel_wiring.rs`, `src-tauri/tests/island_glance_policy.rs`, `src-tauri/src/ipc/auth_guard_tests.rs`, `src-tauri/src/ipc/inventory_guard_tests.rs` |
| Docs | `master_spec.md` ("Island pill and panel"), `README.md`, `docs/architecture/island-weather-radar.md`, `scripts/docs-check.mjs`, `scripts/bindings.mjs`, `scripts/run-browser-tests.mjs` |

---

## 15. P3 acceptance criteria (added before work starts, per section 12)

User decision (overrides 13.1 policy flags): articles must open in the in-panel reader. Extraction is enabled for every outlet. No paywall circumvention: paywalled pages still show the paywall card.

User decision (2026-12-10): The Verge stories must open in the reader. Its JSON-LD `isAccessibleForFree: false` is on nearly every page, so a per-outlet flag `ignore_jsonld_paywall` (`outlets.rs`, true for The Verge only) makes that one marker non-decisive for it. HTTP 401-403 and per-outlet marker selectors still give the paywall card; the marker on any other outlet still does; a Verge page with a body under the minimum text falls down the ladder (feed text, then summary). No cookie/header tricks or archive services.

| # | Criterion | Test |
|---|---|---|
| P3-A1 | Every outlet has `extract: true`. Reader tries, in order: page extraction, then article text embedded in the feed item (`content:encoded` or Atom `content`), then the feed summary shown as a short reader page with **Open in browser**. "Unsupported" is shown only when all three yield nothing | `news_tests.rs` fixtures per outlet layout (JSON-LD, `<article>`, density, JS shell with embedded feed content) |
| P3-A2 | Extraction survives real layouts: reader sends a plain browser-like `Accept`/`Accept-Language` and the fixed UA, follows only same-host https redirects, reads `__NEXT_DATA__` / JSON-LD `articleBody` when the DOM has no article text | Rust fixtures |
| P3-A3 | Row click opens the reader for every story in the browser fixture; the "can't be shown" card is rare and always offers Open in browser | E2E |
| P3-B1 | Following gets "Add an outlet": the user pastes an https feed URL. Rust (`news_add_outlet`) validates it: https, port 443, no userinfo, no IP literal, no localhost/private/link-local/loopback resolution (checked at add time and again at each fetch), feed parses within the 512 KiB cap. Article hosts = the feed host plus subdomains of its registrable domain; links elsewhere are dropped **Implemented 2026-12-09 (Rust, model, controller; the Following "Add an outlet" UI is done).** `src-tauri/src/news/custom.rs`, `news_custom_tests.rs`. The DNS check runs inside the client's resolver, so the address checked is the address connected to; residual risks are listed in the threat review. A feed needs at least one story from the last 48 hours on its own domain. | `news_tests.rs`, `news_wiring.rs`, component, E2E |
| P3-B2 | At most 5 custom outlets. `news_remove_outlet` removes one. Custom outlets live in the `news` section as `customOutlets: [{id, name, feedUrl}]` (id = `u` + 8 hex of sha256(feedUrl)); validation rejects bad shapes, over-cap and duplicates; the renderer never receives or sends another URL **Implemented 2026-12-09.** The renderer does read the saved entries (name and address) through the `ui-state` feed, as it does every section, but only `news_add_outlet` (the typed address) and `news_remove_outlet` (an id) change them: `save_news_state` keeps the saved list whatever it sends. Controller: `addOutlet(url)`, `removeOutlet(id)` (Undo re-adds the address). | `ui_state_news_tests.rs`, `newsModel` tests |
| P3-B3 | Threat review: recorded in `docs/architecture/island-news.md` (SSRF by DNS rebinding, redirect, size, XML, link host spoofing). Custom outlets use the same client, caps and DOCTYPE rejection **Implemented 2026-12-09** (`docs/architecture/island-news.md`, "P3-B threat review"). | doc + Rust tests |
| P3-C1 | Extra regions: region table extended (at least Canada, Australia, Ireland, India, Germany-English, plus existing UK nations and US); Local hidden when no city or no feed **Implemented 2026-12-09:** CBC (Canada), ABC News (Australia), RTE News (Ireland), The Hindu (India), Deutsche Welle (Germany, English) in `REGION_OUTLETS`; every feed URL was fetched live and answered 200 with a valid feed under 512 KiB. | `news_tests.rs` |
| P3-D1 | Keyboard shortcuts on the News tab, ignored in editable fields, with modifiers, and while a menu or popover is open: `j`/`k` next/previous row, `m` open the focused row's menu, `r` refresh, `[` / `]` previous/next pill. Listed in Following under "Keyboard" | component + E2E |
