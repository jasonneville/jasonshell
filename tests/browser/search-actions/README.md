# Search action panel browser fixture (Tier 3 item 3, U1)

Production `SearchPanelSurface.svelte` + `app.css` behind the typed page mock IPC (`tests/browser/support/pageMockIpc.ts`). A tiny in-page
"Rust" answers `list_search_result_actions` and plays the top bar for `search-panel:action` relays (re-resolving id + record key +
sequence, two-step confirmation tokens), replying with `search-panel:action-result`. Nothing native runs. The spec
`tests/browser/specs/search-actions.spec.mjs` drives it with trusted keyboard input (Playwright `keyboard.press`).

`window.searchActionsFixture`: `missingCommands` (generated bindings the fixture needs but the build does not know yet),
`ledger` (every relayed event and every simulated native effect), `publish(partial)` (a streaming search payload),
`calls` (mock IPC calls).
