# Movable top-bar panels

Status: current reference (2026-12-08). Runtime authority is `src-tauri/src/panel_geometry.rs` (+ `panel_geometry/{math,bounds,store}.rs`), `src/lib/panelGeometry.ts`, `src/lib/panelGeometryIpc.ts` and `src/ui/movablePanel/**`. Design origin: `docs/mockups/resizable-panel-move-symmetric-mockups.html` section `m1` ("Whole header is the handle"); audit context: `docs/audits/top-bar-panel-resize-consistency-audit-2026-12-07.md`.

## Scope

Movable and symmetrically resizable (7): `terminal-panel`, `command-panel` (Quick Commands), `settings-panel`, `process-manager`, `speech-history-panel`, `island-panel`, and `search-panel` in centered mode only.

Fixed and unchanged: tray, audio, calendar, notification center, anchored search (420x320, no chrome) and the network card (gap stays 2 px).

Native OS resize is gone: every lazy window is built `resizable(false)` (`LazySpec.resizable` was deleted). Size changes only come from the renderer gesture through `set_panel_geometry`.

## Placement model

- Logical px; x is relative to the top-bar monitor's left edge. The frame is the top bar's `current_monitor().work_area()`; margin `M = 8`.
- Memory is an absolute `centerX`. Absent means docked, which follows the anchor.
- Dock = anchor center for every panel: the launcher/bar item center (island: the pill center; process manager with anchor width 0 parks right at the work-area edge). This changed the default placement of terminal, Quick Commands, speech history and process manager (previously right-aligned) and settings (previously left-aligned).
- Y is locked flush under the bar (gap 0; the island changed from 8). Centered search keeps its eye line (monitor top + 25% of monitor height) and docks to the work-area center (anchor label "screen center"). It is not flush.
- Math (`panel_geometry/math.rs`, std-only): `effW = max(1, workW - 2M)`; `w = clamp(req, min(minW, effW), min(maxW, effW))`; `effH = max(1, workBottom - top - M)`; `cx = clamp(req, workL + M + w/2, workR - M - w/2)`; docked when `|cx - dockCx| < 1`. Physical px use `round(x * scale)` with saturating i64.
- Sizes and centers are clamped, never rejected. Clamped values are not written back to storage.

Bounds (`panel_geometry/bounds.rs`; default equals `LAZY_SPECS` except search):

| label | default | min | max | anchor label |
|---|---|---|---|---|
| terminal-panel | 860x520 | 480x240 | 1600x1000 | Terminal |
| command-panel | 460x420 | 416x320 | 1200x900 | Commands |
| settings-panel | 960x640 | 560x400 | 1400x900 | Settings |
| process-manager | 720x520 | 520x360 | 1400x1000 | Processes |
| speech-history-panel | 360x430 | 320x280 | 720x900 | Mic |
| island-panel | 380x600 | 380x600 | 1600x1200 (work area clamps) | Island |
| search-panel (centered) | 720x560 | 420x320 | 1200x900 | screen center |

## Rust surface

- `set_panel_geometry {request: {centerX, width, height, commit}}` (`deny_unknown_fields`, sync main-thread command, authorizes first). The label comes from the calling window, never the payload; the 7 labels are the only callers. `search-panel` is refused (`invalid`) unless the last show was centered. Non-finite `centerX` is `invalid`. A hidden panel skips the native apply but still saves when `commit`. The reply is `PanelGeometry` (center, size, anchor/dock centers, work-area edges, bounds, anchor label, `docked`, `adjusted`).
- `place(panel, Anchor::{BarItem, WorkAreaCenter})` resolves size and center and applies them in show order (move, size, move-if-shifted), one `SetWindowPos` for live updates. Restore: absent `centerX` docks; a stored one is clamped and `adjusted` is true when the center moved by more than 1 px. After `show()` it emits `panel-geometry:placed` (`PANEL_GEOMETRY_PLACED`) to the panel label with the `PanelGeometry` payload.
- Commit saves go through a latest-wins per-label queue off the UI thread (`graceful_exit::admit_mutation`).
- Removed: `resize_island_panel`, `resize_search_panel`, `save_command_panel_size`, the command-panel size debouncer/saver, terminal live-size retention, and the island `LAST_ANCHOR`. `island_panel/placement.rs` keeps only `PxRect` and `anchored_rect` (shared with `network_card`).

## Persistence

`ui_state` section `panelGeometry` `{version: 1, panels: {<label>: {width, height, centerX?}}}`. Integer width/height within the label's bounds, `centerX` an integer within +/-100000 (omitted while docked), no other keys, at most 8 KiB. It has a Rust-only writer: `save_ui_state` refuses the section and no renderer grant exists. Reads are tolerant per entry (a bad entry is dropped, the rest survive). `UI_STATE_VERSION` is not bumped; the section is additive.

One-time migration (`store::migrate_once`, spawned from `main.rs` setup, only while the section revision is 0, skipped for a read-only store, idempotent): island from the saved `islandPanel` size, search from the saved search size, Quick Commands from `settings.ui.command_panel_{width,height}_logical` (finite values rounded and clamped; NaN skipped). The old sections and settings fields stay in place, are never written again, and the settings fields are deprecated. Terminal size was session-only and has nothing to migrate; it is now persisted like the rest.

## Renderer

- `src/lib/panelGeometry.ts`: pure mirror of the Rust clamps plus gesture math (`clampCenter`, `moveTo`, `resizeSymmetric`, `isDocked`, `relText`, `relSpoken`, `chipState`). Constants: edge margin 8, move threshold 4, key step 20, key commit delay 400 ms, flash 1100 ms, readout fade 1100 ms, key readout 900 ms.
- `src/ui/movablePanel/MovablePanelController.svelte.ts` is the single controller (replaces the island `panelResizeController`). Components: `MovablePanelChrome.svelte` (fixed overlay, readout, five rails, `aria-live` region), `PanelGrabDots`, `PanelStateChip`, `PanelHeaderStrip` (header-less panels), `movablePanel.css`.
- Surface integration: `{@attach m.root}` on the panel root, `{@attach m.handle}` plus grab dots and chip in the header, the chrome as a sibling of the root (never inside a transformed ancestor), `listenPanelGeometryPlaced`, and `flush()` on close. Island handle is `.island-carousel-header`, with grab dots but no state chip (its outer grid tracks are equal so the title centres over the tab dots); the old grip, size tag and arrow/End keys are gone. Search renders the chrome only when presentation is `centered`.

### Gestures

- Move: drag blank header space with the left button; it starts after 4 px of horizontal travel (less is a click, and the click after a started move is swallowed). Interactive targets never grab (buttons, links, inputs, `[role=tab|button|menuitem|slider|switch]`, `[data-no-drag]`). All deltas use `screenX/screenY`, not `clientX`. At most one request per frame (rAF), latest wins, a single commit at pointerup and only if something changed.
- Resize: rails `l`, `r`, `b`, `bl`, `br`. Side drags resize symmetrically around the current center, bottom grows downward, and the edge clamps at the work-area edge with the 8 px margin. Double-click a rail resets size. Header double-click does nothing.
- Esc or pointercancel restores the start geometry (`commit: false`), shows `cancelled` and commits nothing; Esc is captured only while dragging so a panel's close handler does not see it. A lost pointer capture without up/cancel finishes like pointerup.
- Terminal: `onSizeGesture` defers PTY resizes during a size gesture; once it ends the terminal calls `invalidateSize()` then `resizeAllVisible()` once.

### Keyboard

Ignored in editable targets and inside `.xterm`; a panel's own key handlers win. Alt+Shift+Left/Right move 20 px; Alt+Left/Right resize width by 20 (symmetric), Alt+Up/Down resize height by 20; Alt+Home resets size; Alt+Shift+Home re-docks. Commit is 400 ms after the last key (Alt+Home and Alt+Shift+Home commit at once).

### Feedback

- Chip states (order): Default (docked and default size), Adjusted, `Moved · x N`, Remembered. A commit flashes `Saved` for 1.1 s. The disk glyph shows for every state except Default.
- Readout pill: move `x N · <rel>` plus an edge hit marker; resize `W × H` plus hit marker plus `center N`. It fades 1.1 s after the gesture ends. `rel` is `on A`, `+D from A` or `−D from A` (U+2212).
- `aria-live=polite` announcements on each commit: `Center N, docked under A` / `D right|left of A`, or `Width W, height H`.
- The panel edge turns amber (`data-hitx|hitw|hith`) while clamped; focus shows an inset ring (`kbd-focus`). Shadows are insets so panels stay inside their window. Resize rails draw in `--js-color-text-muted` and the moving inset ring in `--js-color-text-subtle` (`src/ui/movablePanel/movablePanel.css`).

## Coverage

- Rust: `src-tauri/src/panel_geometry_tests.rs`, `src-tauri/src/panel_geometry/store_tests.rs`, `src-tauri/tests/panel_geometry_math.rs` (shared vectors), `src-tauri/tests/panel_geometry_wiring.rs`; `lazy_windows_*` policy tests pin `resizable(false)`; `ipc/auth_guard_tests.rs` covers the command inventory.
- TS: `tests/panelGeometry.test.mjs` with `tests/fixtures/panel-geometry-vectors.json` (every readout, chip and announcement string), `tests/movablePanelWiring.test.mjs`, `src/ui/movablePanel/*.test.mjs`.
- Components: `tests/components/movable-panel-{controller,settings,surfaces,terminal,source-guard}.test.ts`.
- Browser: `tests/browser/specs/movable-panel.spec.mjs` over `tests/browser/movable-panel/` with `tests/browser/support/fakePanelGeometry.ts` (a fake `set_panel_geometry` that clamps like Rust).

## Known risks and pending validation

Live Tauri/Windows smoke is pending and needs explicit human consent: `screenX` stability while the window moves, mixed-DPI monitors, WebView2 handling of Alt+Arrow (history navigation) and Alt (menu), and blur-dismiss during a keyboard burst or drag. Browser tests cannot establish native window geometry, DWM or foreground behavior. Fixed popovers (tray, audio, calendar, notification center, network card, anchored search) do not move or resize by design.
