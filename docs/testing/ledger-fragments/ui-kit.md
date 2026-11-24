# Text-test ledger: design-system kit lane

Structured helpers: `tests/support/svelteControls.mjs` (svelte/compiler AST), `tests/support/designTokens.mjs` (postcss).
Behaviour replacements live in `tests/components/ui-kit.test.ts` unless named otherwise.

## Removed tests

| Test | Replacement or reason |
| --- | --- |
| `contextMenuVisualRegression`: bar overlay backplate overrides theme surface alpha to fully opaque | Merged into "menus are fully opaque over any theme surface" (postcss). VIS-43 made every menu opaque. |
| `contextMenuVisualRegression`: shared menu uses the established 8px backdrop blur | Intent reversed by VIS-43: blur over a transparent webview blurs nothing. The same postcss test asserts no `backdrop-filter`. |

## Rewritten tests (source regex to structured)

| Test | Now |
| --- | --- |
| `commandPanelCloseButton` (30 literal declarations of a red close button) | AST: shared `IconButton`, icon, handler. postcss: position contract only. |
| `contextMenuSpeechAcceptance`: shared app-owned menu provides rounded glass motion… | AST: item delegates to `MenuItem`; postcss: radius, animation. Behaviour: Menu suite. |
| `contextMenuVisualRegression`: translucent backplate; 16px icon cell; 30px rows | postcss over `src/ui/menu.css`. |
| `shellPreferences`: default font and bundled assets | postcss `@font-face` walk, file magic bytes, one file per weight axis (was: three regexes that accepted one static file faking three weights). |
| `globalCloseGlyphUniformity`, `meltMigrationWiring` (settings, control plane, process manager, anchored close) | AST control lookup by accessible name. |

## Assertions dropped inside kept tests

| Test | Dropped | Reason |
| --- | --- | --- |
| `audioAutoRefresh`, `audioControls`, `commandPanelTheme`, `commandPanelWiring`, `searchClearButtons`, `settingsPanelWiring`, `speechHistoryPanelUi`, `trayPanelRetention`, `trayPanelWiring`, `processManagerWiring`, `processManagerAccessibility`, `processManagerCloseButton`, `stackConfirmDialogKeyboard`, `taskPreviewRetention` | `MeltActionButton`/`ariaLabel`/`onClick` spelling | Same name, handler and disabled expression asserted through the AST. |
| `processManagerAccessibility`, `processManagerCloseButton`, `commandPanelTheme` | Per-surface button hover, focus and size declarations | Owned once by `Button`; focus is the app-wide outline (`focusIndicatorForcedColors`, `tests/browser/forced-colors-focus`). |
| `commandPanelWiring` | `.command-create-button`, `.command-*-icon` box declarations | Owned by `IconButton` and `AssetIcon`. |
| `meltMigrationWiring` | `MeltToggle` source assertions | Component deleted; `Switch` behaviour test covers toggling, `aria-pressed` and disabled. |
| `settings-speech-import` | Button style regexes | Owned by `Button`. |
| `trayPanelWiring` | `title={icon.label}` | Tooltip now comes from `IconButton`; name still asserted. |

Geometry assertions in `stackGitPanelRedContract`, `stackBrowserGitStatus`, `stackBrowserTerminal`, `stackBrowserToolbarIcons`, `stackPopupMarqueeWiring`, `taskPreviewBaseline` and `taskbarPreviewContract` are kept: they run over CSS whose scale tokens were resolved to their values. Four literals moved to the grid: Git diff drawer font 0.67rem to 12px and padding 0.45rem to 8px, diff line padding 0.35/0.45rem to 6/8px, Git file tree inset 10px to 12px.

## Follow-ups

| Test | Change |
| --- | --- |
| `quickLaunchReliability` | Two `ContextMenu` source regexes became AST lookups; menu behaviour (focus, Escape layering, Enter, stale close, removed origin) is in `tests/components/quick-launch-menu.test.ts`. |
| `tests/browser/ui-audit/quick-launch.mjs` | The menu takes focus when it opens (no Tab step) and an outside click dismisses it. |
| `taskbarLauncherReorder`, `taskbarLauncherReliability`, `quickLaunchReliability`, `contextMenuOverlayAcceptance`, `quickIcons` | Assertions on BottomBar's launcher drag, inline launch and launcher menu removed with that unreachable code (the bar renders no launcher buttons). Pure reorder functions, native launcher commands and the saved order keep their tests; Quick Launch behaviour is in `tests/components/bottom-bar-panels.test.ts`. |
