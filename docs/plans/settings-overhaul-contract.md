# Settings overhaul: P0 contract

Status: P0 deliverable for [`settings-overhaul-hybrid-outline.md`](settings-overhaul-hybrid-outline.md). Binding for P1-P5 implementation and tests. Source and tests win once they exist.

## 1. Resolved decisions (outline §7)

| # | Decision | Resolution |
|---|---|---|
| 1 | Window size and placement | Anchored flyout under the top-bar Settings button, nominal 960×640 logical, clamped to the top-bar monitor work area (8px logical margin each side, minimum 360×400). The CSS rail fallback covers narrow results. Not a centred window. |
| 2 | Leaving a page with a draft | Navigation is never blocked or prompted. The draft is kept and the sidebar item shows an unsaved dot. Close/Exit keep their existing guards. |
| 3 | Theme draft ownership | **Keep every page mounted** and hide inactive pages with the `hidden` attribute instead of lifting the draft. Rationale: the ThemeEditor draft is coupled to the `themePreview` session lifecycle; keeping it mounted preserves Exit/Updates (`() => themeEditor`) and every controller with no refactor risk. A `ThemeDraftController` lift stays possible later. |
| 4 | Inline controls in search results | Toggles and selects only. Everything else jumps to the page and highlights the row. |
| 5 | Suggested extras (P6) | Later. Not in this implementation. |

## 2. Pages and registry

`src/features/settings/settingsPages.ts` (pure TS):

```ts
export type SettingsGroupId = 'personalize' | 'input' | 'search-automation' | 'system';
export type SettingsPageId = 'appearance' | 'bars-clock' | 'shortcuts' | 'speech' | 'search' | 'automation' | 'updates-power' | 'advanced';
export const SETTINGS_GROUPS: readonly { id: SettingsGroupId; label: string }[];
// labels: Personalize, Input, Search & automation, System
export const SETTINGS_PAGES: readonly { id: SettingsPageId; group: SettingsGroupId; label: string; icon: string }[];
// order + labels: Appearance, Bars & clock (personalize); Shortcuts, Speech (input);
// Search, Automation (search-automation); Updates & power, Advanced (system)
export const DEFAULT_SETTINGS_PAGE: SettingsPageId; // 'appearance'
```

`src/features/settings/settingsRegistry.ts` (pure TS, no DOM):

```ts
export type SettingKind = 'toggle' | 'select' | 'action' | 'field' | 'custom';
export interface SettingsRegistryEntry {
  id: string;            // unique, kebab-case, e.g. 'search.clipboard-history'
  page: SettingsPageId;
  label: string;         // visible row label
  keywords: readonly string[];
  kind: SettingKind;
  inline?: { control: 'toggle' | 'select'; key: string }; // only when kind is toggle/select
}
export const SETTINGS_REGISTRY: readonly SettingsRegistryEntry[];
export interface SettingsSearchResult { entry: SettingsRegistryEntry; breadcrumb: string; score: number }
export function settingsBreadcrumb(entry: SettingsRegistryEntry): string; // 'Group › Page › Label' (U+203A with spaces)
export function searchSettings(query: string, entries?: readonly SettingsRegistryEntry[]): SettingsSearchResult[];
```

Search rules: trimmed empty query returns `[]`; case-insensitive; every whitespace-separated term must match the label, a keyword, the page label or group label; ranking: exact label > label prefix > label word prefix > label substring > keyword/page match; ties keep registry order; at most 50 results. The group is derived from the page.

Invariants (tested): ids unique; every `page` exists in `SETTINGS_PAGES`; `inline` only on toggle/select kinds; every page has at least one entry; every registry id is rendered by the mounted Settings surface as an element with `data-setting-id="<id>"` (pages hidden or not).

Inline adapters live in `src/features/settings/settingsInlineControls.ts` (frame-owned): a map from `inline.key` to `{ get(): boolean | string; set(value): void; options?(): {value,label}[]; disabled?(): boolean }` built from the existing controllers. Inline writes go through the same controller methods the page rows use.

## 3. Frame DOM contract

- Title bar: `JasonShell / Settings` breadcrumb (keep `h1#settings-panel-title` "Settings"), `input type=search` with accessible name **Search settings**, IconButton **Close settings** (= old Done). No global footer; no **Done** button.
- Sidebar: `nav` named **Settings sections**; group headings; one button per page with the page label as accessible name and `aria-current="page"` on the active one. Footer holds **Exit JasonShell** (existing `ExitSection` controller, cancel-first dialog unchanged).
- Pages: each page is `section[data-settings-page="<id>"]` labelled by an `h2` with the page label; inactive pages carry `hidden`. All pages stay mounted.
- **Reset presentation** button (old footer Reset: `shell.resetPresentation()` + `themeEditor.resetPresentationTheme()`) sits in the Appearance page header.
- Badges (sidebar, text available to assistive tech): Updates & power when an update is available/ready; Speech when the model is missing or in error; Search when plugins report errors or load failures; Shortcuts when the hotkey draft has conflicts/errors. Unsaved-draft dot on Shortcuts (hotkey draft dirty) and Appearance (theme draft dirty), with accessible text "Unsaved changes".
- Rail: when the viewport is narrower than 720px the sidebar becomes a 52px icon rail; buttons keep their accessible names and get `title` tooltips; badges/dots stay visible.
- Keyboard: Ctrl+F, or `/` outside editable targets, focuses search. ArrowUp/ArrowDown/Home/End move focus and selection through sidebar page buttons. Escape order: (1) search field focused or results shown with a non-empty query → clear the query; (2) an open drawer/dialog (`[aria-modal="true"]`) handles its own Escape; (3) close the panel. Existing rules stay: repeated Escape swallowed, exit confirming → cancel, exiting → ignore.
- Every page switch calls `hotkeys.stopCapture()` (as blur/visibility do).
- Search results: `role=listbox` named **Settings results**, options show the breadcrumb; a result count ("1 result" / "N results"); no-match text "No settings match"; empty query shows browse tiles (one per page). Enter/click on a result activates its page, scrolls the `data-setting-id` row into view and marks it `data-highlighted="true"` for about 2s. Toggle/select results render the inline control in the option; changing it saves through the adapter.

## 4. Native

`SETTINGS_PANEL_WIDTH_LOGICAL = 960`, `SETTINGS_PANEL_HEIGHT_LOGICAL = 640` in `src-tauri/src/shell_windows.rs`. `settings_panel.rs::place_and_show` computes the physical rect with a pure, unit-tested function from the top-bar position/size, the monitor work area, scale factor and anchor; width/height clamp to the work area minus 8 logical px per side (minimum 360×400 logical); x uses the existing anchored rule with the clamped width; y stays below the top bar; height is also clamped to the space below the top bar. The window is resized before it is positioned on every show.

## 5. Theming

Only `--js-color-*` roles via `src/ui/tokens.css` semantic tokens, status tokens, 12/13/14/16/20/28 type ramp, 4/8/12 radius, 4px grid. `tests/designSystemGuard.test.mjs` and `tests/colorTokenGuard.test.mjs` must stay green.

## 6. Page contracts (P3-P5)

Each page lives in `src/features/settings/pages/<Name>Page.svelte` (created by the frame lane) plus its section components. Pages keep every `data-setting-id` row, existing control accessible names and existing IPC behavior unless listed here.

### 6.1 Appearance (Studio)
- Two-column split inside the page: controls left, `role=region` **Live preview** right (the existing `ThemeUsageMap` schematic, painted from the draft palette). Stacks vertically when the page is narrow.
- Theme family filter: radiogroup **Theme family** with All / Dark / Light / Custom. Theme cards: radiogroup **Themes**, one `role=radio` per theme (name = theme label, `aria-checked` on the selected theme), filtered by family. Selecting a card goes through exactly the same handler as today's theme select (including the draft-discard prompt). The existing theme select may stay as the accessible fallback.
- Locate keeps its current behavior and spotlights the Live preview region (existing `ThemeUsageMap` data).
- Contrast hints: each draft colour field for a text/foreground role shows an inline estimated ratio (`N.N:1`) with a pass/warn tone; the existing "Contrast guidance" summary stays.
- Theme draft bar: while the theme draft is dirty, a sticky `role=region` **Theme draft** holds the existing **Save & apply**, **Cancel**, **Reset colors** buttons.
- Custom font install row unchanged.

### 6.2 Bars & clock (Fluent)
- Hero `Clock preview` (existing label) shows `shell.timePreview` / `shell.datePreview` large at the top.
- Expander card **Date format** (disclosure button with `aria-expanded`) holding the date format input, the presets (`Date format examples`), and token chips: one button per token (`yyyy, yy, MMMM, MMM, MM, M, dd, d, EEEE, EEE`) named **Insert <token>** that appends the token to the date format (through `shell.handleDateFormatInput`-equivalent preference update).
- 24-hour time / Show seconds toggles stay (names unchanged).
- Expander card **Shell bars** holding `ShellBarsSection` controls.

### 6.3 Shortcuts (Keymap)
- Pure helpers in `src/features/settings/keymap.ts`: parse a canonical binding (`Ctrl+Alt+K`, `Alt+Backquote`, `Ctrl+Space`) into modifiers + key code; build per-key state `{ key, bindings: {scope, id, label, binding}[], reserved: boolean, conflict: boolean }` from global (8), custom (≤16) and terminal (9) bindings; reserved = refused chords (`Ctrl+A/C/V/X/Y/Z`, `Alt+Space`, terminal built-ins Ctrl+C/V/F, Ctrl+Shift+C); conflict = same chord bound twice across scopes.
- Scope chips: radiogroup **Shortcut scope** with All / Global / Custom / Terminal (counts in the label text allowed).
- View toggle: group **Shortcut view** with buttons **Keymap** and **List** (`aria-pressed`).
- Keymap view: group **Keyboard map**; each key is a button named `<Key label>` plus binding count text; bound keys `data-bound="true"`, reserved `data-reserved="true"`, conflicts `data-conflict="true"`; clicking a key (`aria-pressed`) filters the list to bindings using it; clicking again clears.
- List view: `table` named **Shortcut list** (columns Action, Shortcut, Scope, Status) with toggle filters **Modified only** and **Conflicts only**.
- Editing still uses the existing rows (`HotkeyCaptureButton` / `HotkeyController` / `CustomHotkeysEditor` / `TerminalKeybindingsSection`) — capture rules unchanged.
- Shortcut draft bar: while the hotkey draft is dirty, a sticky `role=region` **Shortcut draft** holds the existing **Save shortcuts** / **Cancel** buttons and the note "Terminal keybindings save immediately."

### 6.4 Search (Bento drawer)
- Clipboard history switch and Web search engine select on this page.
- Each plugin row has a button **Details for <plugin name>** opening a drawer `role=dialog aria-modal=true` labelled by the plugin name, with details, enable switch, per-file errors and load failures; a loading skeleton while `list_search_plugins` is in flight. **Close plugin details** button and Escape close it and return focus to the row button.

### 6.5 Updates & power
- Update card carries `data-update-phase` = `current` | `available` | `downloading` | `ready` | `error` | `disabled` (from `UpdatesController`), keeps the existing install confirmation copy and buttons.
- Power actions sit in a separate `role=region` **Power** marked as a danger zone; inline confirmation unchanged. Exit is not on this page.

### 6.6 Advanced (Ledger)
- The remaining JSON shell settings (Stack Browser terminal, Completion sound + Preview) as compact rows; each row shows its stored key in `code` (e.g. `stackTerminalProfile`, `quickCommands.completionSound`), the control, and a **Modified** marker when the value differs from its default.
