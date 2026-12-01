# Settings overhaul: hybrid outline

Status: implemented P0-P5 and P7; P6 extras deferred. Live Tauri smoke pending. Source mockups: [`docs/mockups/settings-overhaul-mockups.html`](../mockups/settings-overhaul-mockups.html).

## 1. Chosen mix

| Part | Concept | Source |
|---|---|---|
| Frame / navigation | **01 Atelier**: grouped sidebar, card rows, status badges, Exit in sidebar footer | user pick |
| Title bar search | **02 Spotlight**: search field in the title bar, results with breadcrumbs and inline controls | user pick |
| Appearance page | **04 Studio**: live-preview split, theme cards by family, Locate spotlight, contrast hints | user pick |
| Shortcuts page | **07 Keymap**: keyboard heat map plus unified list (Global / Custom / Terminal) | user pick |
| Narrow-window fallback | **09 Rail**: sidebar collapses to a 52px icon rail below ~720px | proposed |
| Clock + Shell bars page | **06 Fluent**: hero clock preview, expander cards, date-token chips | proposed |
| Search plugins detail | **03 Bento**: slide-over drawer with error, load-failure and loading-skeleton states | proposed |
| Updates & power page | **09 Rail** update-phase card + **08 Outline** Power & exit danger zone | proposed |
| Advanced (JSON) page | **05 Ledger**: compact rows showing stored keys | proposed |
| Shortcut list view | **05 Ledger** table as a toggle beside the Keymap view | proposed |

## 2. Information architecture

Sidebar groups (Atelier), each page built from today's section components:

- **Personalize**
  - Appearance: `AppearanceSection` + `ThemeEditor` + `ThemeUsageMap` (Studio layout)
  - Bars & clock: `ClockSection` + `ShellBarsSection` (Fluent layout)
- **Input**
  - Shortcuts: `HotkeysSection` + `CustomHotkeysEditor` + `TerminalKeybindingsSection` (Keymap layout)
  - Speech: `SpeechSection`
- **Search & automation**
  - Search: `SearchSection` (plugin rows open the Bento drawer)
  - Automation: `AutomationSection`
- **System**
  - Updates & power: `UpdatesSection` + `PowerSection`
  - Advanced: `JsonSettingsSection` (Ledger rows)
- **Sidebar footer:** Exit JasonShell (`ExitSection`; stays Settings-only, cancel-first dialog, separate from Power)

Title bar: `JasonShell / Settings` breadcrumb · Spotlight search field · close button.
Today's global footer (Reset / Done) goes away: **Reset** (presentation reset) moves into the Appearance page header, and **Done** becomes the title-bar close.

## 3. Save model (unchanged behavior, clearer presentation)

- Most settings still save immediately. Rows show a brief "Saved" tick, not a page-level Save.
- Only two draft zones get a sticky draft bar:
  - Shortcuts: global and custom hotkeys → **Save shortcuts / Cancel** (terminal keybindings still save immediately; the bar says so).
  - Appearance: theme draft → **Save & apply / Cancel / Reset colors**.
- Leaving a page that has an open draft: prompt with Keep editing / Discard. This is new and needs a decision (see §7).

## 4. Page-level specs

### 4.1 Frame (Atelier + Rail fallback)
- 2-column grid: 220px sidebar, then content. Below ~720px wide, the sidebar becomes a 52px icon rail with tooltips and badges.
- Status badges in the sidebar: update available, speech model state, plugin errors, shortcut conflicts, unsaved draft dot.
- Keyboard: Ctrl+F or `/` focuses search; arrow keys move through the sidebar; Escape order is **clear search → close drawer/dialog → close panel**. This must fit the existing `handleWindowKeydown` / `swallowRepeatedEscape` rules in `SettingsPanelSurface.svelte`.

### 4.2 Title bar search (Spotlight)
- Needs a **settings registry**: one static list of `{id, page, group, label, keywords, kind}` that sections register into. Search uses the registry, not a scan of the DOM, so it also finds settings on pages that aren't mounted.
- Results show `Group › Page › Setting`. Simple toggles and selects work inline in the result; anything else jumps to the page and highlights the row.
- States: empty (recent changes + browse tiles), live filter with result count, no results.
- This is a new feature: today's `SearchSection` configures shell search and isn't settings search.

### 4.3 Appearance (Studio)
- Left: controls (theme family filter, theme cards, fonts, backdrop, Stack editor font). Right: schematic shell preview that updates live from the draft tokens.
- Locate: picking a token spotlights the matching preview region with a callout (reuses the `themeTokenUsage` / `ThemeUsageMap` data).
- Contrast hints on the draft colour fields.
- Custom font install row (the Google Fonts specimen link flow) stays as it is.

### 4.4 Shortcuts (Keymap)
- Keyboard heat map: bound keys are tinted, reserved chords hatched, and conflicts get dots. Clicking a key filters the list.
- Scope chips: Global (8 standard) / Custom (max 16, includes voice) / Terminal (9).
- View toggle: Keymap ⇄ Ledger table (one merged table with Modified and Conflicts filters).
- Capture: existing `HotkeyCaptureButton` / `HotkeyController` rules (Ctrl/Alt + letter/number/Space/Backquote, Escape stops capture, capture stops on blur or hide).

### 4.5 Bars & clock (Fluent)
- Hero preview of the top-bar clock, date-preset expander, custom format field with token chips, 24-hour toggle.
- Shell-bar options in a second expander card.

### 4.6 Search (with Bento drawer)
- Clipboard history toggle plus plugin list. A plugin row opens a drawer with details, errors, load failures and a loading skeleton (`list_search_plugins`).

### 4.7 Updates & power
- Update card with a state for each phase: Current / Available / Downloading / Ready / Error, plus the existing install confirmation copy.
- Power actions with inline confirmation sit in a separate danger zone. Exit is not here; it stays in the sidebar footer.

### 4.8 Advanced (Ledger)
- JSON shell settings as compact rows with the stored key, value and a modified marker. Raw editor stays available.

### 4.9 Suggested extras (later phase, optional)
- Modified markers plus a "Show modified only" filter.
- Per-section reset.
- Cross-scope shortcut conflict view.

## 5. Technical constraints found in source

- **Window size is native.** `SETTINGS_PANEL_WIDTH_LOGICAL = 440`, `SETTINGS_PANEL_HEIGHT_LOGICAL = 520` in `src-tauri/src/shell_windows.rs`. `settings_panel.rs::place_and_show` anchors the panel under its top-bar button (`anchored_panel_x`). Atelier needs about 960×640, so this changes a Rust constant plus how the panel is placed, and needs native/Tauri sign-off.
- **Controllers already live in the surface.** `ShellSettingsController`, `HotkeyController`, etc. are created in `SettingsPanelSurface.svelte`, so pages can unmount without losing that state.
- **Theme draft does not.** `ThemeEditor` holds its draft internally (`bind:themeEditor`), and `ExitController` / `UpdatesController` call into it. Either keep the Appearance page mounted while hidden, or lift the draft into a controller first.
- **Hotkey capture lease.** Page switches must call `hotkeys.stopCapture()`, like blur and visibility changes do today. Hiding also retires the native capture (`retire_settings_capture`).
- **Theming contract.** Use only `--js-color-*` roles, status tokens, the 12–28 type ramp, 4/8/12 radius and the 4px grid (master_spec "Design system").

## 6. Phases

| # | Phase | Main work | Validation |
|---|---|---|---|
| P0 | Decisions + contract | Settle §7, write the settings registry contract, update master_spec "Settings" sections | review |
| P1 | Window + frame | Native size/placement change; Atelier sidebar, page routing, rail collapse, badges, Escape order, draft-leave guard | component tests for routing/Escape/capture stop; Rust tests for placement; E2E nav flow; live Tauri smoke (needs consent) |
| P2 | Title bar search | Settings registry, Spotlight results, inline controls, jump + highlight | unit (registry/match), component (inline toggle saves), E2E search → jump |
| P3 | Appearance Studio | Split layout, live preview, Locate callout, contrast hints | existing theme-editor tests stay green, new preview/Locate tests, E2E draft → save & apply |
| P4 | Shortcuts Keymap | Heat map, scope chips, Ledger toggle, conflicts | existing hotkeys/keybindings tests, new key-filter/conflict tests, E2E capture → save |
| P5 | Remaining pages | Fluent clock/bars, Bento plugin drawer, update phases, power danger zone, Ledger JSON | existing section tests updated for the new structure |
| P6 | Suggested extras | Modified markers, per-section reset, conflict view | per-feature tests |
| P7 | Docs | master_spec, README, changelog per policy | review |

P2–P5 can run in parallel once P1's frame and routing exist. They touch separate section files.

## 7. Open decisions

1. **Window size and placement:** a larger flyout still anchored to the top-bar button (clamped to the work area), or a centred settings window? Recommended: anchored flyout at 960×640, clamped, with the rail fallback when it doesn't fit.
2. **Leaving a page with a draft open:** prompt, auto-keep the draft, or block navigation? Recommended: keep the draft and show a dot on the sidebar item; prompt only on close/exit (Exit already guards drafts).
3. **Theme draft ownership:** keep Appearance mounted, or lift the draft into a `ThemeDraftController`? Recommended: lift it, because Exit and Updates already depend on it.
4. **Inline controls in search results:** toggles/selects only, or everything? Recommended: toggles/selects only.
5. **Suggested extras (P6):** in scope now or later?
