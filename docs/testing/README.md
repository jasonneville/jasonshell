# Testing strategy

Source, tests and observed behaviour are final authority (see `AGENTS.md`). This page is the map of the test
lanes, the policy for source-text tests, and the opt-in lanes that touch the desktop. The classification of
every Node test file and the removal record live in [text-test-ledger.md](text-test-ledger.md).

## Lanes

| Lane | Command | What it covers | Runs in CI |
|---|---|---|---|
| Types | `npm run check` | themes drift, `svelte-check` over `src/` **and** the component/browser/RAM test code (`tsconfig.tests.json`) | `check` |
| Docs lint | `npm run docs:check` | required docs exist, relative links in active docs resolve (no wording assertions) | `check` |
| Node contracts | `npm run test:node` | `tests/*.test.mjs`: compiled pure TypeScript (`dist-tests`), contract/ACL/lock invariants, harness unit tests | `node` |
| Text ratchet | `npm run test:text-ratchet` | count of source-text assertions may only go down (also part of `test:node`) | `check` |
| Component | `npm run test:component` | vitest + jsdom + Testing Library over real Svelte surfaces; role/label queries | `component` |
| Browser | `npm run test:browser` | real Chromium layout/pointer/forced-colors journeys over `tests/browser/*` fixtures (Playwright, system Edge then Chrome, headless) | `browser` |
| RAM | `npm run test:ram` | mounted-component retention/leak acceptance (`tests/runtime-ram`) | `ram` |
| Coverage | `npm run test:coverage` | vitest v8 coverage for the component lane; informational, no thresholds | no |
| Rust | `npm run cargo:test`, `cargo:fmt`, `cargo:clippy` | unit/integration tests, rustfmt check, clippy deny set | `rust-test`, `rust-fmt`, `clippy` (all blocking) |
| Fast gate | `npm run validate:fast` | check, docs, fmt, component, node; the pre-push loop (`npm run hooks:install` is opt-in) | no |
| Everything | `npm run validate` | all CI gates, serial, with durations | no |
| Native (opt-in) | `npm run test:native` | prints the native lane index; `-- --lane <name> --run` needs `JASONSHELL_NATIVE_TESTS_CONSENT=I_UNDERSTAND`, never in CI | no |
| Live shell (opt-in) | `npm run test:e2e:live -- --exe <jason-shell.exe>` | WebView2 CDP golden journeys against a real binary. NOT ISOLATED: uses your real profile; needs `JASONSHELL_LIVE_E2E_CONSENT=I_UNDERSTAND` and `JASONSHELL_LIVE_E2E_REAL_PROFILE=I_UNDERSTAND`; random free CDP port; graceful `request_shell_exit`, wait, then taskkill of its own pid | never |

Browser selection: `JASONSHELL_BROWSER_PATH` (executable) or `JASONSHELL_BROWSER_CHANNEL` (`msedge`, `chrome`) override
the default order (Edge, Chrome, then well-known paths). Failure traces and screenshots go to the git-ignored
`test-results/browser/<spec>/`. Run a subset with `npm run test:browser -- close-parity`.

## Source-text test policy (TST-01..06)

1. **Freeze.** `tests/textAssertionRatchet.test.mjs` counts, with the TypeScript compiler API, assertions whose subject is
   derived from reading a repository file (`assert.match/doesNotMatch`, `assert.ok(text.includes(..))`, regex `.test`,
   through variables, destructuring, call results, local helpers and the shared `tests/support` readers; `JSON.parse`
   output is exempt). Baseline: `tests/fixtures/textAssertionBaseline.json`. The total, any file's count, or a new file with
   a non-zero count may not rise. After deleting or converting tests, lower the baseline with
   `npm run test:text-ratchet -- --update` (refuses while anything is above the baseline).
2. **Never add** regex-over-source tests. Prefer, in order: a component/vitest test, a Rust unit test, a browser spec,
   a structured check (JSON parse, `syn`, TypeScript compiler API, generated-bindings drift).
3. **Delete** a source-text test only when, in the same change, a behaviour/structured test covers its intent (or it
   asserts pure prose). Record it in the ledger (old test -> replacement or reason).
4. **Shared helpers only.** Reading source goes through `tests/support/repoSource.mjs` (throws when missing; no empty-string
   fallbacks), extraction through `tests/support/sourceExtract.mjs` (literal- and comment-aware), CSS through
   `tests/support/cssRules.mjs`, Rust through `tests/support/rustSource.mjs`.
5. **Name tests after behaviour**, not plan phases. Evidence/handoff notes belong in `docs/evidence/`, not `tests/`.

Regenerate the ledger table after adding/removing test files: `npm run docs:ledger` (a test fails when a test file is
missing from it).

## Typed IPC mocks

`tests/support/mockIpc.ts` is the one factory (vitest and browser pages via `tests/browser/support/pageMockIpc.ts`).
It is strict: an unhandled command, or a command that is not in `IPC_COMMANDS`, throws, so renamed commands fail tests
instead of passing against a loose `vi.fn()`. When `src/ipc/bindings.ts` (tauri-specta) lands, swap `CommandTypes` in
that file for the generated argument/result types; see the comment at the top of the file.

## Browser harness notes

- One runner (`scripts/run-browser-tests.mjs`) drives `tests/browser/specs/*.spec.mjs` with the Node test runner and
  `playwright-core` (no browser download). Helpers: `tests/browser/support/{browser,servers,harness}.mjs`.
- Fixtures alias `@tauri-apps/api` to fixture-specific bridges, so each fixture keeps its own `vite.config.ts`; the shared pool
  starts them lazily on a free port and closes them together. Specs: `fixtures-smoke` covers every fixture;
  dedicated specs: forced-colors-focus, quick-command-notifications, close-parity, ui-audit-panels, graceful-exit,
  mock-ipc-contract.
- Converted specs: forced-colors-focus, quick-command-notifications, close-parity, ui-audit-panels, graceful-exit, mock-ipc-contract, stack-open-with, stack-drag (23 cases), system-info (header, metric strip), fixture-journeys (stack-mouse, stack-git-refresh, stack-external-refresh, task-preview-inset), bottom-bar-insets, task-gallery (review gate, bottom-bar alignment), custom-themes.
- Not yet converted (legacy scripts, smoke-covered only): task-gallery pixel runners (tight-seams, corner, glyph, chrome-comparison; need an async agent-browser shim and PNG diffing), bottom-bar-insets edge runner, ui-audit scripts, seven-hotkeys and search-scope (PowerShell/agent-browser), speech-theme-e2e. The planned opt-in flag for pixel specs is `JASONSHELL_PIXEL_SPECS=1`; not implemented yet.
- The former `todo` specs are resolved: the `custom-themes` journeys pass (the selection authority behind the old custom-id defect no longer exists; the Rust-owned UI state replaced it) and both `stack-open-with` "late response does not move chooser" cases pass.
- Fixture pages emulate the Rust UI state with `tests/browser/support/mockRustUiState.ts` (shared document in localStorage, commits announced over a BroadcastChannel, `window.__mockRust` switches for a failing save or a newer schema). Run from a git worktree whose `node_modules` is a junction into another checkout, Vite refuses the font files outside the serve allow list and `fixtures-smoke` reports 403s; that is environmental.

## Known gaps and findings handed to other lanes

- `npm run cargo:clippy` passes its deny set (`correctness`, `suspicious`, `await_holding_*`) and is a blocking CI job and validation stage.
- `tests/runtime-ram/icon-cache.test.ts` "late icon result from retired folder ..." is an `it.fails` RED acceptance (suite green; it flips and must lose `.fails` when production is fixed): after opening a slow folder and
  then another folder, `resolve_stack_item_icons` is never requested for the second folder while the first batch is pending.
  Probable production defect in Stack icon hydration (stale in-flight batch occupies the concurrency slots); the item 9 owner fixes it.
- Tests that read Rust/Svelte source stay brittle against refactors until converted; the ratchet only stops growth.
- `npm run test:coverage` (vitest v8, informational, `coverage/` is git-ignored) currently reports one extra failure that does not occur
  without instrumentation: `stack-lazy-panes` "editor import failure shows an alert with Retry". The report is still written
  (`reportOnFailure`). Treat the coverage numbers as indicative until that test is made instrumentation-safe.
- Live E2E isolation: Tauri resolves the data dir with a known-folder API that environment overrides do not redirect, so isolation is not claimed. Contract for the Rust lane: an opt-in `JASONSHELL_DATA_DIR` override in a `paths::app_local_data_dir(app)` helper; once it exists the harness can drop the real-profile acknowledgement.
- Clean-checkout `cargo test/check/clippy` need the git-ignored example frontends: `scripts/prepare-example-dists.mjs` (hooked to the `precargo:*` scripts) creates placeholders when missing. Verified by a unit test only; cargo was not run in this worktree.
- `stack-open-with` "late response does not move chooser" (2 cases) is marked `todo`: in Chromium 158 the chooser row shifts horizontally by several px when late candidates arrive.
