Removed in favour of behavioural component tests (role/label queries + IPC ledger):

| Removed source-text test | Replacement |
|---|---|
| `quickLaunchReliability` "quick launch panel exposes only admin right-click action" | `tests/components/quick-launch-panel.test.ts` "context menu offers run as administrator ..." (asserts exactly one menu item, nonce/path bound IPC) |
| `quickLaunchReliability` "quick launch opens admin context menu from keyboard menu keys" | same file, "keyboard context-menu key opens the menu for the focused row" (asserts menu keys never launch) |
| `quickLaunchReliability` "quick launch panel ignores stale closed nonce and clears state on valid close" | same file, "the closed event for the active nonce clears rows; a different nonce is ignored" |
| `audioAutoRefresh` "audio panel keeps a bounded polling fallback only while visible" | `tests/components/audio-panel.test.ts` "polls while visible and stops polling once the panel closes" |
| `audioControls` "audio panel surface owns usable dialog controls and immediate audio commands" | `audio-panel.test.ts` (master/app sliders, device selects, refresh, Escape/close) |
| `speechHistoryPanelUi` "fetches only on open and closes on Escape or focus loss" | `tests/components/speech-history-panel.test.ts` (open-only fetch, Escape, close button, blur) |
| `speechHistoryPanelUi` "semantic list with controlled outcomes and native row copy actions" | same file (list/outcome/copy nonce) |
| `trayPanelWiring` "renders icon-only grid with loading, error, and empty states" / "supports keyboard secondary action and Escape close" / "exposes visible close control" | `tests/components/tray-panel.test.ts` |
| `controlPlaneState` "control-plane component includes semantic settings and dashboard regions ..." | `tests/components/control-plane-surface.test.ts` |
