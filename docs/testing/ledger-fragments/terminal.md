# Text-test ledger fragment: lane "terminal" (item 8b)

Replacement suites: `tests/components/terminal-panel-lifecycle.test.ts` (L), `terminal-panel-tabs.test.ts` (T),
`terminal-panel-interaction.test.ts` (I), plus pre-existing `terminal-panel-status.test.ts` (S), `terminal-theme.test.ts`, `terminal-retention.test.ts`.
Harness: `tests/support/terminalHarness.ts` (output transport seam: `deliverOutput`, `deliverOutputViaPoll`, `deliverExit`).
Assertion counts are `assert.*` calls (before -> after).

| Old test (file: title) | Removed | Replacement / reason |
|---|---|---|
| persistentTerminalPanel: terminal panel owns xterm, terminal-state notices, and poll fallback (90+6 stmts) | all `terminalPanel` source regexes except Alt+Backquote / window-keydown negatives, recentOutputText bound, CSS | L: lazy mount, 5 s prewarm + cancellation, shared startup, resize-before-input, FIFO writes, dedupe, poll fallback, xterm options, zoom/clamp/wheel, verbatim output/no scroll pin, input not blocked by poll; I: Ctrl+C/Ctrl+V, context menu, triple-click input select, tab-title no output leak (T/L) |
| persistentTerminalPanel: terminal tabs are backend-session authoritative... (11) | component asserts | T: adopts 5 backend sessions, no cap, list targetLabel; Rust `MAX_STACK_TERMINAL_SESSIONS` negative kept |
| persistentTerminalPanel: terminal tab plus creates whole-page tabs... (21) | component asserts | T: new tab / split right / split down IPC + UI; CSS asserts kept |
| persistentTerminalPanel: terminal recursive split panes... (14) | component asserts | T: split routing, Alt+Arrow focus, split layout survives tab switch; CSS asserts kept |
| persistentTerminalPanel: terminal tab close does not recreate a replacement session... | whole test | T: close tab / hidden tab / last tab / restart / stop pane; S: Stop/Restart stale settlement |
| persistentTerminalPanel: terminal split and tab lifecycle guards stale runtimes and DOM identity | whole test | T: stale split start stopped, restart-after-unmount, replay on switch; S: stale Stop settlement |
| persistentTerminalPanel: terminal tabs replay retained output and remember hidden-tab chunks | whole test | T: "switching tabs swaps visible output ... replays hidden output" |
| persistentTerminalPanel: phase 7 per-pane xterm runtimes (24) | component asserts | T/L: per-pane routing, resize IPC, close tab; CSS asserts kept |
| stackBrowserTerminal: persistent terminal retains truthful lifecycle state... | whole test | S (quiet startup, failed/exited notices); CSS `.terminal-panel-status` presence is covered by S rendering the notice |
| stackBrowserTerminal: terminal control-only output..., poll fallback keeps writing..., phase 1 output listener cleanup, phase 1 poll/resize serialize, TUI input low-latency, phase 3 push-first batched | whole tests | StackTerminalPane-only (mounted by nothing; deleted in item 9). Panel equivalents: L control-only, dedupe, poll serialisation, teardown, FIFO/low-latency. Pane behaviour stays in terminal-retention.test.ts until item 9 |
| stackBrowserTerminal: resize contract (7), phase 4 extracts pane (14), text metrics (7), cwd sync (4), assistive mirrors (4) | StackTerminalPane / panel source asserts | pane-only: obsolete (item 9); panel resize/options: L. IPC/Rust/CSS/stackPopupSurface asserts kept |
| stackBrowserTerminal: persistent terminal starts on delayed idle... (41), xterm selection and copy (16) | panel/pane source asserts | L startup, I copy/paste/context menu; CSS + stackPopupSurface negatives + package.json kept |
| terminalActions: menus close on outside pointer; cwd actions use effective cwd | whole tests | I: outside pointerdown close / inside keeps open, cwd actions IPC |
| terminalActions: registry/split/recent history (12 panel asserts) | panel asserts | I: recent commands + quoted cd, T: split bootstrap; registry/history module asserts kept |
| terminalQuickSelect: persistent terminal wires quick select overlay... | whole test | I: quick select list, URL/path/hash activation, Escape, label keys |
| terminalShellIntegration: visible terminal registers frontend OSC parser... | whole test | I: OSC 133/1337/633 registered and disposed, cwd marker wins (L), Alt+Arrow jump, Copy command output |

Kept deliberately (no behavioural replacement): `terminalActions: terminal action gating avoids scanning xterm buffer...` (perf property),
`persistentTerminalPanel` recentOutputText `slice(-20000)` bound, Alt+Backquote/window-keydown negatives, all CSS/Rust/wiring asserts.
