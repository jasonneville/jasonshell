# Top-bar panel resize consistency audit (2026-12-07)

Status: read-only audit. No source changed. Authority: source and tests over prose.
Scope: every interactive flyout/panel opened from a top-bar item, compared on sizing and resize behavior, to support converging on one design.

Confidence labels: **Confirmed** = read in source. **Suspected** = inferred from a dependency or not runtime-verified; the check that settles it is named.

---

## 1. What was found (summary)

There are **four different sizing/resize mechanisms** among top-bar panels, plus a fifth in the bottom-bar Stack popup:

| Mechanism | Panels |
|---|---|
| A. OS-native edge resize (window flagged `resizable: true`, undecorated, no visible affordance) | terminal-panel, command-panel |
| B. Renderer corner grip + Rust IPC, **reject** out-of-range | island-panel |
| C. Renderer corner grip + Rust IPC, **clamp** | search-panel (centered mode only) |
| D. Content-fit height (renderer reports content height, Rust sizes window) | network-card |
| E. Fixed size, never user-resizable | tray, audio, speech-history, calendar, notification-center, process-manager, settings (OS-fixed; settings only shrinks to fit work area) |

Persistence also splits four ways: none (terminal, fixed panels), session-memory (terminal window state, network-card fitted height), disk via settings.json (command-panel), disk via ui_state (island, centered search). The Stack popup (peer, not top bar) uses a fifth store (own JSON file).

The user's complaint ("some seem resizable, some aren't") is exactly explained: only two panels are resizable with **no visible handle** (terminal, command) and two with a **visible corner grip** (island, centered search); the other seven have no resize at all, and there is no rule that tells the user which is which.

---

## 2. Panel inventory and comparison table

Panels opened from a top-bar item (verified against `src/features/top-bar/topBarPanels.svelte.ts:33-37` anchored kinds audio/tray/terminal/command/calendar, `TopBar.svelte:139` process manager, plus settings, search, island, network card, notification center, speech history through their own top-bar controls). All lazy windows are built from `LAZY_SPECS` (`src-tauri/src/shell_windows.rs:265-404`) via `build_lazy_window` (`shell_windows.rs:451-498`); every one is `decorations(false)`, `always_on_top`, `maximizable(false)`, `minimizable(false)` (`shell_windows.rs:471-483`). Search is eager (`shell_windows.rs:160`, builder `:593-596`, `resizable(false)`).

Logical default sizes are `shell_windows.rs:69-108`.

| Panel (label) | OS resizable | Renderer grip | Default (logical) | Bounds, where enforced | Persistence | Anchor / fixed edge on resize | Work-area clamp |
|---|---|---|---|---|---|---|---|
| terminal-panel | **true** (`shell_windows.rs:337`) | None. Relies on tao undecorated hit-test (see 3.2). No cursor/handle CSS in `TerminalPanelSurface.css` | 860x520 (`:85-86`) | **No min, no max.** Width only clamped on reopen to top-bar width minus 2x8px (`terminal_panel.rs:192-195`); height never clamped | Session only: live window keeps size across hide/reopen (`terminal_panel.rs:58-62`); not on disk (master_spec L398) | Right edge aligned to anchor right at show (`:197-210`); native drag keeps top-left fixed, so right side grows. Top flush under bar (`MARGIN 0`, `:9,72`) | Width: top bar edges +/-8px. Height: **none** |
| command-panel | **true** (`shell_windows.rs:346`) | None for window (inner list-splitter grip `.command-list-resize-grip` is a different, in-pane control, `CommandPanelSurface.css:82`) | 460x420 (`:87-88`) | **No min/max in Rust.** Settings value not validated in `settings.rs` (no clamp match; `settings.rs:408-411,1630-1804` clamp other fields only). Work-area fit at show (`command_panel.rs:790-822`) | Disk, `settings.json` `ui.command_panel_{width,height}_logical`. Debounced 500 ms, flush on hide/blur/close (`command_panel.rs:538-589`, `main.rs:669-681`) | Right edge of anchor at show (`command_panel.rs:167-169`); below bar if fits else above (`:810-819`) | Full work area both axes, **0 edge padding** (`command_panel.rs:15`, `:790-822`) |
| tray-panel | false (`:328`) | None | 252x220 | n/a; never `set_size` at show (`tray_panel.rs`, only width read at `:95`) | n/a | Right-aligned to anchor, clamp +/-8px (`tray_panel.rs:187-189`) | Width only |
| audio-panel | false (`:355`) | None | 320x430 | n/a; no `set_size` at show (`audio_panel.rs:66-68`) | n/a | Right-aligned, +/-8px (`audio_panel.rs:132-134`) | Width only |
| speech-history-panel | false (`:364`) | None | 360x430 | n/a | n/a | Right-aligned, +/-8px (`speech_history_panel.rs:151-153`) | Width only |
| calendar-panel | false (`:373`) | None | 360x430 | n/a | n/a | Right-aligned, +/-8px (`calendar_panel.rs:138-140`) | Width only |
| notification-center | false (`:382`) | None | 380x520 | n/a | n/a | width from constant (`notification_center.rs:382`) | Width only (not re-read) |
| process-manager | false (`:291`) | None | 720x520 | Fits monitor minus 2x8px (`process_manager.rs:384-393`) | n/a | Right-aligned to anchor; 0/0 anchor parks at right monitor edge (`:403-407`); flush under bar (`:409`) | **Monitor size, not work area** (`:374-393`) |
| settings-panel | false (`:319`) | None | 960x640 | Rust: nominal clamped to work area minus 8px margins, min 360x400 (`settings_panel.rs:12-13,165-170`) | n/a | **Left**-aligned to anchor_left (`:178-190`), unlike all others (right) | Work area, 8px margin; may exceed it if below the min |
| search-panel anchored | false (`:596`) | None; always set to 420x320 on show (`search_panel.rs:332-348`), **ignores remembered size** | 420x320 (`:71-72`) | n/a | n/a | Right-aligned to anchor, +/-8px (`:850-862`) | Width only |
| search-panel centered | false | **Yes**, bottom-right 44px-ish (`--js-target-min`) button, `cursor:nwse-resize`, visible corner mark (`SearchPanelSurface.css:418-443`, `.svelte:787-797`) | 720x560 (`search_panel.rs:19-20`) | 420..1200 x 320..900, **clamp**, enforced in BOTH Rust (`:816-839`) and renderer (`searchPanel.ts:366-376`) | Disk via ui_state, Rust commit at pointer-up only (`search_panel.rs:446-`, `searchPanel.ts:396-402`) | Top-left fixed (anchored at 25% monitor height, `search_panel.rs:804-813`); grows right/down; client coords OK | Monitor size only at show; **resize path has no work-area/monitor clamp** (`:416-442`) |
| island-panel | false (`shell_windows.rs:391`) | **Yes**, 24x24 bottom-right button, `nwse-resize`, corner mark, size tag on hover/drag, keyboard arrows (20/100 step), Home reset, End max, dblclick reset, aria-live (`IslandPanelSurface.svelte:491-505`, CSS `:601-663`, `panelResizeController.svelte.ts:111-139`) | 380x600 | 380..760 x 600..900, enforced in Rust (`placement.rs:20-30`, reject in `island_panel.rs:195-199`) AND renderer **clamp** (`panelLayout.ts:42-58`) | Disk ui_state, commit at drag end / 400 ms after last key (`island_panel.rs:296-304`, `panelResizeController.svelte.ts:14,126-129`) | Centered on pill, top one 8px margin below bar (`placement.rs:63-143`); drag uses 2x dx to compensate (`panelLayout.ts:54-58`) | Work area; width shrinks to fit, height shrinks to bottom margin (`placement.rs:109-135`) |
| network-card (hover card) | false (`:400`) | None | 316x360 max | Height 24..360 **clamp** (`network_card/model.rs:44-59`); width fixed | Session memory of fitted height (`network_card.rs:75`) | `anchored_rect` with 2px margin (`:155-164`); height never changes while visible | Via `anchored_rect` |

Notes:
- Keyboard resize exists **only** for the island grip. Terminal/command OS-native edge resize has no keyboard path. Centered search grip is a `button` but has no key handler (`SearchPanelSurface.svelte:787-797`).
- DPI: terminal compares inner physical size in physical px (`terminal_panel.rs:59-63`); command stores physical on resize and converts via scale on persist (`command_panel.rs:538-550,532`); island/search persist logical. Scale used for placement is the **top bar's** (`island_panel.rs:82`, `search_panel.rs:323`, `audio_panel.rs:46`), while the window may sit on a different monitor DPI after being built (see 3.9).

---

## 3. Inconsistencies

### 3.1 No single rule for which panels are resizable (High, Confirmed)
Evidence: `shell_windows.rs:271-400` (only terminal and command `resizable: true`); island and search resize via IPC while `resizable:false`.
Ramification: Users cannot predict resizability; this is the stated complaint. Two panels resize but offer no signal at all; two others show a corner mark; seven never resize and the settings panel (960x640, largest and most dense) cannot be resized either.
Fix: adopt a stated policy (section 5).

### 3.2 Terminal and command resize rely on undecorated native edge hit-testing with zero affordance (High, Confirmed behavior, Suspected exact hit width)
Evidence: `shell_windows.rs:337,346` plus tao `WM_NCHITTEST` for undecorated resizable windows (`tao-0.34.8/src/platform_impl/windows/event_loop.rs:2178-2230`). Both windows have `shadow: true`, so tao handles **only the top edge** itself (`:2197-2208`); left/right/bottom come from the invisible system frame (SM_CXFRAME/SM_CYFRAME sized, DPI aware).
Ramification: No cursor change visible to CSS, no visible handle, thin invisible hit area (a few px), no keyboard support, no size tag. Users find it only by accident. The **top edge is also draggable**, but the panels sit flush under the top bar (margin 0), so a top-edge drag can move the window up under/over the AppBar region (Suspected). Edge-grab can be blocked by scrollbars/content at panel boundary.
Settling check: run the app, hover each of the four edges and corners of terminal and command panel at 100% and 150% DPI and record the cursor/hit width; try dragging the top edge.

### 3.3 Two different resize *engines* (OS-native vs. renderer-IPC) with different semantics (High, Confirmed)
Evidence: terminal/command native (`main.rs:669-681` observes `WindowEvent::Resized`); island/search renderer pointer capture (`panelResizeController.svelte.ts:143-176`, `SearchPanelSurface.svelte:560-597`).
Ramification: Different fixed edge (native keeps top-left, island keeps pill center, search keeps top-left), different feedback (native none vs. size tag/aria-live), different bounds enforcement, different timing of persistence. A shared design (visible grip, bounds, commit) is impossible while both engines coexist.

### 3.4 Bounds policy: unbounded vs. clamp vs. reject (High, Confirmed)
Evidence:
- terminal: no min/max at all (`terminal_panel.rs:183-195` only host width).
- command: no min/max in Rust or settings; `command_panel_work_area` only caps by work area and floors at 1 px (`command_panel.rs:804-805`). CSS `min-width:min(26rem,100%)` (`CommandPanelSurface.css:16`) and container queries (`:202-213,324-330`) show the intended floor ~400px but nothing enforces it at window level.
- island: Rust **rejects** out-of-range (`island_panel.rs:195-199`, comment `:185`), renderer **clamps** first (`panelLayout.ts:46-51`).
- search centered: Rust and renderer both **clamp**.
- network card: clamp (`model.rs:55-59`).
Ramification: A user can drag the terminal/command window to a few pixels wide; the persisted command size can then reopen the panel unusably small (a persisted tiny size is only fixed by hand-editing settings or the OS-level reset, there is no reset gesture). Island rejecting while search clamps means a future shared helper would need to choose. Reject is only safe when the renderer pre-clamps (as island does) - it is a belt-and-braces policy and should be explicit.

### 3.5 Persistence tiers differ and are unevenly documented (Medium, Confirmed)
Evidence: terminal session only (master_spec L398, `terminal_panel.rs:58`); command disk via settings.json (`command_panel.rs:538-589`); island and search disk via ui_state (`ui_state.rs:52-59,172,577,691`); network fitted height session memory (`network_card.rs:75`).
Ramification: After app restart, command/island/search return, terminal resets to 860x520. The terminal's saved size is also at risk when the window is destroyed/recreated by lazy_windows (the resize lives in the live window only; Suspected - confirm whether `lazy_windows` ever destroys the terminal window while sessions continue, which would silently reset size).
Two different persistence stores (settings.json vs ui_state) for the same user concept also doubles the migration/validation surface.

### 3.6 Placement/anchoring differs, and so does the gap to the bar (Medium, Confirmed)
Evidence: gap under top bar is **0** for terminal/command/audio/calendar/tray/settings/search/process-manager (`*_MARGIN_PHYSICAL: i32 = 0`), but **8 logical px** for island (`placement.rs:19`) and **2 logical px** for network card (`network_card.rs:35`). Alignment is right-edge-to-anchor for most (`anchor_left + anchor_width`), **left**-edge for settings (`settings_panel.rs:178-190`), **center** for island (`placement.rs:113-124`) and network card (same `anchored_rect`). Edge padding to host: 8 physical px for most, **0** for command (work area flush), 8 for process-manager measured against monitor not top bar.
Ramification: Visual mismatch, and a resize design cannot assume a common anchor geometry: "which edge stays put when the panel grows" has a different correct answer per panel. A converged model needs a documented rule (recommended: top edge fixed, anchored edge = same as open placement).

### 3.7 Clamp reference differs: top-bar width vs. work area vs. monitor (Medium, Confirmed)
Evidence: terminal and tray/audio/calendar/speech clamp horizontally to **top bar edges**; command/settings/island/network use **monitor work area**; process-manager uses **monitor size** (`process_manager.rs:374-393`); search resize path uses nothing (`search_panel.rs:416-442`).
Ramification: On secondary-bar or non-full-width top-bar configurations the references diverge. Process manager can overlap the taskbar (work-area ignored) since it subtracts only 2x8px from monitor height (Suspected - settle by opening process manager on a 100%-height-taskbar monitor). Terminal height is never clamped, so a tall saved/dragged terminal can extend past the work area bottom (Confirmed by absence in `terminal_panel.rs:183-195`).

### 3.8 Anchored search ignores the remembered size; only centered honors it (Medium, Confirmed)
Evidence: `search_panel.rs:332-348` always applies 420x320; centered path applies bounded remembered size (`:381-383`); grip rendered only if `presentation === 'centered'` (`SearchPanelSurface.svelte:787`, `beginResize` guard `:561`).
Ramification: Same window label and component with two sizing models. Intentional per master_spec L504 ("anchored search and live resizing retain existing placement") but a user resizing centered search and then using the top-bar search sees it snap back to 420x320, which reads as inconsistent.

### 3.9 DPI/monitor handling is ad hoc (Medium, Suspected)
Evidence: fixed panels (audio, calendar, speech, tray, notification) never call `set_size` at show; they only compute `panel_width` from top-bar scale (`audio_panel.rs:46,55`) and rely on the logical `inner_size` set at build time (`shell_windows.rs:479`). Island explicitly moves-then-sizes to survive cross-DPI rescale (`island_panel.rs:138-155`); network card does the same (`network_card.rs:165-185`); others do not.
Ramification: If the lazy window was built on a different-DPI monitor than the top bar currently on (or the top bar moves monitors), width and height of the fixed panels can disagree with the width used for anchoring, causing off-by-scale placement. Settle with: open audio panel with the top bar on a 150% monitor after creating it on a 100% monitor, compare outer_size to expected.

### 3.10 Accessibility and feedback parity (Medium, Confirmed)
Evidence: island grip has aria-label, keyboard arrows, aria-live, size tag (`IslandPanelSurface.svelte:85,488-505`); search grip has only an aria-label (`SearchPanelSurface.svelte:791`) and no keyboard; terminal/command have none.
Ramification: Keyboard/screen-reader users can resize one panel out of four resizable ones. Not required by a stated rule but the island set a higher bar than the rest.

### 3.11 Settings panel: largest surface, cannot resize (Low-Medium, Confirmed)
Evidence: `shell_windows.rs:319` `resizable:false`; `settings_panel.rs:143-176` computes size only from nominal and work area.
Ramification: On small displays (min clamp 360x400) users cannot get more room; on large displays they cannot shrink it. The user said "resizable consistency", so it is a candidate - but see policy: resizing may not be worth it for a form panel.

### 3.12 Duplicate hand-written resize implementations and constants (Medium, Confirmed)
Evidence: search and island both define bounds in three places (Rust const, ts const, ui_state const): `search_panel.rs:19-24`, `searchPanel.ts:366-369`, `ui_state.rs:52-55`; island `placement.rs:21-24`, `panelLayout.ts:6-9`, `ui_state.rs:56-59`. Two pointer-drag implementations: `panelResizeController.svelte.ts` (RAF throttled, inflight/queue, pointer capture, screenX) vs `SearchPanelSurface.svelte:560-597` (unthrottled `resizeSearchPanel` per pointermove, clientX) vs Stack popup `resizeController.svelte.ts` (third copy, clamps min only on renderer, Rust clamps to monitor `popup_window.rs:393-434`).
Ramification: Drift risk and uneven behavior: search fires one IPC per pointermove with no coalescing; island coalesces. A shared primitive is feasible: no shared grip component exists today (grep of `src/ui` and `src/lib` finds none; `src/lib/pointerReorderDrag.svelte.ts` is reorder only).

### 3.13 Tests do not cover resize uniformly (Medium, Confirmed)
Evidence: island has Rust unit tests (`island_panel_placement.rs`, `ui_state_island_panel_tests.rs`), wiring (`tests/islandPanelWiring.test.mjs`), component (`tests/components/island-panel-resize.test.ts`), browser spec (`tests/browser/specs/island-panel-resize.spec.mjs`). Search has `tests/components/search-panel-size.test.ts` and `centeredSearchSurface.test.mjs`. Command has size debouncer tier-1 tests and one wiring assertion pinning `resizable: true` (`tests/commandPanelWiring.test.mjs:39`). Terminal has only show-size unit tests (`terminal_panel.rs:283-340`). No test asserts the resizable flag of any other label, nor that fixed panels stay fixed, nor a native-resize hit test.

---

## 4. What is already consistent or reasonable

- All lazy windows share one builder with identical chrome (always-on-top, undecorated, non-activating, taskbar-less, dark) (`shell_windows.rs:469-488`). Resizable and size are the only per-window sizing knobs - an easy single place to enforce policy.
- Open placement is mostly uniform: below the top bar, anchored to the clicked item, clamped horizontally with 8px edge padding. Only the exceptions listed in 3.6 diverge.
- Island is a good model: Rust owns the window, renderer pre-clamps, Rust validates, move-then-size across DPI, single `SetWindowPos` (`island_panel.rs:238-259`), coalesced IPC, commit-on-end, keyboard and aria-live support, reset gesture, and tests at four levels. Reject-not-clamp in Rust is defensible given renderer pre-clamp.
- Command-panel persistence machinery (debounce, flush on hide/blur/close, backoff, exit bound, resize-save suppression when Rust itself sizes the window, `command_panel.rs:183-185,203-229,538-589`) is robust; the weakness is only the missing lower/upper bound.
- Terminal show-size logic correctly retains the live size and only narrows width to fit (`terminal_panel.rs:183-195`, tests `:283`).
- Network card height-fit is correctly a different category (content-driven, not user-driven) and should stay outside any user-resize contract.
- Fixed panels (tray, audio, speech history, calendar, notification center) are small, content-defined popovers where fixed size is a legitimate, consistent choice.
- Context-menu overlay (`context_menu_overlay.rs`, `resizable(false)` at `shell_windows.rs:240`) is a click-triggered transient menu sized to its content, not a top-bar flyout. **Out of scope.** Same for snip overlay, task preview/task gallery (bottom bar), and the speech indicator (non-interactive).

---

## 5. Candidate unified model

Goal: one visible, predictable resize contract.

### 5.1 Classification
Resizable (user content scales meaningfully): terminal-panel, command-panel, island-panel, centered search-panel, settings-panel (optional - decision for the user), process-manager (table, optional), speech-history-panel (list, optional).
Intentionally fixed (compact popovers, small fixed content): tray, audio, calendar, notification center, anchored search, network-card (content-fit).
Rule to state in `master_spec.md` and `docs/ui-consistency-matrix.md`: "A panel is user-resizable only if its content scales (terminal, lists, tables, editors). Popovers with fixed controls are fixed."

### 5.2 One mechanism: renderer corner grip, Rust-owned window (recommended)
- Set `resizable: false` for **every** lazy window (remove native resize for terminal/command). Reasons: the invisible native edge has no affordance, no keyboard path, undecorated-with-shadow only handles the top edge in tao, and the OS drag fights AppBar/always-on-top layering (see risks).
- Resize via a shared grip: 24px bottom-right button, `nwse-resize`, visible corner mark, size tag during drag, keyboard arrows/Shift/Home/End, double-click reset, aria-live (copy island's behavior).
- Fixed edges: top edge fixed under the bar; horizontal anchor = the panel's open anchor (right-aligned panels grow leftward, which requires the 1x dx rule; island's 2x rule applies only to centered anchoring). For terminal/command (right-aligned) the **right edge** should stay fixed, which means the grip should arguably be at the **bottom-left**, or the window should move left as it widens. This needs a design decision (open question 1).
- Bounds: renderer pre-clamps, Rust **clamps** (not rejects) to `[min, min(max, work area - margins)]`. Reject only for IPC integers that are clearly malformed. Provide per-panel min/max in one table.
- Persistence: one tier per panel, one store. Recommended: disk via `ui_state` (island/search precedent), debounced commit on pointer-up / key-burst end / hide. Migrate command panel's `settings.json` size to it (or at least add bounds validation and a reset). Terminal: decide session vs disk (open question 2).
- DPI: persist **logical** size; convert with the target monitor's scale after move (island order: move, size, re-move).

### 5.3 Where the shared pieces should live
- Renderer: new `src/ui/PanelResizeGrip.svelte` (or `src/lib/panelResize.svelte.ts` controller generalizing `src/components/island/panelResizeController.svelte.ts`, already panel-agnostic except the imported constants and sender). Pass `{min, max, default, anchor: 'center'|'right'|'left', send}`.
- Rust: one `resize_panel(label, w, h, commit)` command plus a table of `PanelBounds` beside `LAZY_SPECS` (`shell_windows.rs:265`); generalize `placement::anchored_rect` (`island_panel/placement.rs:89`), which network card already reuses. Keep `resize_island_panel` / `resize_search_panel` as thin wrappers during migration.
- Constants: define bounds once in Rust and export through specta bindings (`src/ipc/bindings.ts`) instead of three hand-copied sets (3.12).

### 5.4 Lower-risk alternative
If removing native resize is rejected, keep OS resize for terminal/command only, but (a) add min/max via `WebviewWindow::set_min_size`/`set_max_size` (no such calls exist today; grep of `src-tauri/src` for `set_min_size|min_inner_size` finds none), (b) add a visible grip glyph and a CSS hint, (c) clamp height to the work area at show, (d) add a reset. This fixes the worst gaps but leaves two engines.

---

## 6. Risks of convergence

- **AppBar/HWND:** the top and bottom bars are AppBars (`apply_no_alt_tab_shell_style`, `shell_windows.rs:530`); panels are separate popup HWNDs under them. Native resize of a flush-under-bar panel can drag across the AppBar; renderer-driven resize with `SetWindowPos` stays inside Rust-computed rects (the island approach, `island_panel.rs:238-259`).
- **WebView2 resize cost:** island uses single `SetWindowPos` to avoid half-applied frames; per-pointermove `set_size` as in centered search (`search_panel.rs:432-437`) can flicker and floods the UI thread. Any shared primitive must coalesce.
- **Terminal (xterm) reflow:** every resize triggers `resizeAllVisible` (`TerminalPanelController.svelte.ts:417,433,446`) which sends PTY resize; drag-time resizes must be throttled or deferred until pointer-up to avoid PTY/reflow churn.
- **DPI/multi-monitor:** cross-DPI order of operations (move before size) must be shared; persisted logical size is reapplied at the target monitor's scale; top-bar monitor can differ from panel monitor.
- **Tao behavior:** tao's `WM_NCHITTEST` special-casing (`event_loop.rs:2178-2230`) means flipping `resizable` or shadow flags changes hit testing; test after any flag change. `LazySpec.shadow:false` windows (transparent ones) behave differently from `shadow:true` ones.
- **Migration:** existing `settings.json` command sizes must be validated and, if moved, migrated; users with a tiny persisted size need a forced minimum on load.
- **Focus/dismiss:** many panels dismiss on blur. A grip drag with pointer capture inside the window is safe; native resize takes the non-client path and may not be treated as in-window by blur logic (Suspected; island's work shows renderer grips are tested against dismissal wiring `tests/overlayDismissalWiring.test.mjs`).

---

## 7. Test gaps

1. No test pins which labels are resizable besides command (`tests/commandPanelWiring.test.mjs:39`). Add a Rust/JS policy test: iterate `LAZY_SPECS`, assert resizable set equals the documented set.
2. Terminal and command have no min/max tests (none exist to test). Add bounds tests with whichever policy is chosen.
3. No test that a persisted too-small/too-large command size is repaired on load (`settings.rs` has no validation to test).
4. Terminal height vs work area never tested (`terminal_panel.rs` tests cover width only).
5. Search resize path (`search_panel.rs:416-442`) has no Rust test for work-area overflow; `search_panel.rs:1015` tests only the min/max clamp.
6. No cross-DPI/multi-monitor test for fixed panels' `set_size` omission (3.9).
7. No native resize test (OS edge) for terminal/command - requires a live Tauri/Windows smoke (needs explicit human consent per AGENTS.md).
8. Process manager monitor-vs-work-area behavior untested.
9. `docs/ui-consistency-matrix.md` has no resize column (0 matches for "resiz").

---

## 8. Open questions for the user

1. Is a **visible corner grip on every resizable panel** acceptable, and for right-aligned panels (terminal/command) should the grip sit bottom-left, with the window growing leftward, or bottom-right with the window repositioning?
2. Should terminal size persist to disk like command/island/search, or stay session-only?
3. Which of settings, process-manager, speech-history, notification-center should become resizable? Or should the rule be "only terminal, command, island, centered search"?
4. Should anchored search honor the remembered size, or stay fixed at 420x320 with only centered mode resizable?
5. Standardize the gap under the top bar (0, 2 and 8 px today)? And standardize the horizontal clamp reference (top bar edges vs work area)?
6. Reject or clamp out-of-range sizes at the Rust boundary? (Recommendation: clamp, validate malformed only.)
7. Is removing native OS-edge resize on terminal/command acceptable (lose edge drag, gain consistent grip)?

---

## Coverage

Inspected: `shell_windows.rs` (specs, builders, sizes), `terminal_panel.rs`, `command_panel.rs` (show/size/persistence/work-area), `main.rs` window event hook, `settings.rs` (size fields and clamps), `settings_panel.rs`, `search_panel.rs` (anchored/centered/resize), `island_panel.rs` and `island_panel/placement.rs`, `network_card.rs` and its model, `process_manager.rs` placement, audio/calendar/tray/speech-history/notification-center placement code, `stack_popup/popup_window.rs` resize, renderer `IslandPanelSurface.svelte`, `panelResizeController.svelte.ts`, `panelLayout.ts`, `SearchPanelSurface.svelte/.css`, `searchPanel.ts`, `TerminalPanelSurface.css`, `CommandPanelSurface.css`, `topBarPanels.svelte.ts`, tao 0.34.8 `WM_NCHITTEST`, grep-level test inventory.

Not inspected / not verified: any live behavior (hit width, cursor, flicker, DPI) - no native run was permitted; `notification_center.rs` and `speech_history_panel.rs` beyond the placement grep lines; `lazy_windows` destroy/recreate behavior (affects 3.5); `tray_panel.rs` hover preview path; context-menu overlay internals (out of scope: click-triggered transient menu sized to content); whether the Stack popup is opened from the bottom bar only (treated as a peer pattern); full tests content (counted, not read); `docs/` plans other than the matrix grep.

---

## Resolution (2026-12-08)

Answered by `docs/architecture/movable-panels.md`:

- Grip and native-edge inconsistency: replaced by one shared move/symmetric-resize controller; every lazy window is `resizable(false)`. A mockup-driven header-handle design replaced the corner grip (open question 1).
- Open questions 3-4: seven panels are movable (terminal, Quick Commands, settings, process manager, speech history, island, centered search); notification center and the other popovers stay fixed; anchored search stays 420x320.
- Open question 2: terminal size persists to disk like the rest (`panelGeometry` section; terminal had nothing to migrate).
- Open question 5: gap under the bar is 0 for the movable set (island was 8), horizontal clamp reference is the work area with an 8 px margin everywhere (process manager moved from monitor to work area). Network card keeps 2.
- Open question 6: Rust clamps and never rejects (`set_panel_geometry`); only malformed input (non-finite center, search while anchored) is `invalid`.
- Open question 7: native edge resize removal accepted.
- Persistence split (command debouncer, island queue, search commit, session-only terminal) collapsed into one latest-wins queue and one Rust-written section; the old command/island/search size settings are migrated once and left in place.

Still open: live Tauri smoke (screenX on mixed DPI, WebView2 Alt+Arrow/Alt menu, blur-dismiss during key bursts); fixed popovers (tray, audio, calendar, notification center, network card, anchored search) are unchanged and their gap/clamp differences remain; no per-monitor memory (center is relative to the top-bar monitor).
