# Source-text test ledger

Policy (see [README.md](README.md)): a source-text (regex over source) test may be deleted only when, in the same
change, a behaviour/structured test covers its intent, or it asserts pure prose with no behavioural intent. New
regex-over-source tests are forbidden and enforced by the ratchet (`npm run test:text-ratchet`). This ledger records
every removal and classifies every `tests/*.test.mjs` file.

Classes:

- **invariant**: architecture/safety/build invariant (ACL, capability, lock boundary, workflow shape). Keep; convert to structured parsing (JSON, TS compiler API, `syn`, generated bindings) when touched.
- **behaviour**: no source-text assertions; exercises compiled production code or runs processes.
- **behaviour-candidate**: pins source spelling today; replace with a component, Rust unit or browser behaviour test, then delete.
- **obsolete**: asserts something that no longer has an owner; remove with the owning cleanup.

## Removals (old test -> replacement or reason)

| Removed | Replacement / reason |
|---|---|
| `productTruthDocs.test.mjs` (README/master_spec wording regexes, shortcut paragraph) | Pure prose (TST-04). Required docs existence and links: `npm run docs:check`. Control Plane "planning-only / not wired" copy is asserted behaviourally in `tests/components/control-plane-surface.test.ts`. |
| `changelogPolicy.test.mjs`, `changelogPolicyHygiene.test.mjs` | Pure prose over AGENTS.md / CHANGELOG_POLICY.md / changelog.md (TST-04). Required files existence: `npm run docs:check`. |
| `masterSpecSearchHygiene.test.mjs` | Prose over master_spec.md (TST-04). |
| `multiFixPhase6SpecValidation.test.mjs` | Prose over master_spec.md (TST-04); phase-named (TST-05). |
| `sourceContractIntentRegistry.test.mjs`, `testModernizationPolicy.test.mjs` | Meta-tests over test source and a hand-maintained registry. Superseded by the ratchet plus this ledger (completeness checked by `tests/docsAndLedger.test.mjs`). |
| `topBarMicControl.rendered.test.mjs` | Unconditional `t.skip` (TST-10); native behaviour is covered by the compiled Node tests and the mic component paths. |
| `speechContracts.test.mjs` "planned speech cap finalization reason ..." | Not removed: the field is implemented, so the stale RED-ready `t.skip` prelude was deleted and the test now asserts unconditionally (renamed "speech cap finalization reason ...") (TST-10). |
| `topBarMicControl.test.mjs` "planned cap finalization event ..." | Not removed: same as above; skip prelude deleted, test now unconditional (TST-10). |
| `searchOverhaulPhase0.test.mjs` three `todo` placeholders + commented-out bodies | Cited a removed `search_overhaul.md` (TST-10). |
| `stackBrowserTerminal.test.mjs` "durable docs mention persistent terminal panel ..." | Prose over master_spec/changelog (TST-04). |
| `bootstrapWindowsContract.test.mjs` "readme documents bootstrap script ..." | Prose over README (TST-04); the bootstrap script contract test remains. |
| `distTestsHygiene.test.mjs` master_spec wording assertions | Prose (TST-04); replaced by the structured `.gitignore` membership check. |
| 30 exact duplicate assertion statements in phase-named files (`searchTypingFreezePhase1` 14, `searchOverhaulPhase6` 4, `searchOverhaulPhase0` 3, `quickIconsPhase3` 3, `stackBrowserPhase1Safety` 2, `stackGitPanelRedContract` 2, `backendBlockingLockBoundariesP6` 1, `vscodeFolderOpenPhase4` 1) | Byte-identical statement is retained in a non-phase-named file (TST-05). |
| Local helper copies (`extractFunction` x12, `extractFunctionBody`, `readSource` x6, `stripRustTestBlocks` x2, `readSourceOrEmpty`, `readTopBar`) | One literal/comment-aware implementation in `tests/support/sourceExtract.mjs` (TST-02/03/06); a missing file or function now throws instead of returning an empty string. |

## Removal fragments

Records from parallel work streams (`docs/testing/ledger-fragments/*.md`), merged by `npm run docs:ledger`.

<!-- BEGIN FRAGMENTS -->

### bars.md

# bars lane (TopBar / BottomBar characterization)

Replacement tests: `tests/components/top-bar-search.test.ts`, `top-bar-pins.test.ts`, `top-bar-controls.test.ts`, `bottom-bar-windows.test.ts`, `bottom-bar-panels.test.ts` (fixtures: `tests/support/topBarHarness.ts`, `tests/support/bottomBarHarness.ts`); existing `top-bar.test.ts`, `top-bar-panels.test.ts`, `top-bar-mic-control.test.ts`, `taskbar-group-menu.test.ts`, `task-gallery-runtime.test.ts`, `search-providers-activation.test.ts` remain.

| Old test | Replacement / reason |
|---|---|
| searchCloseReset.test.mjs (whole file: shared active-search reset, explicit close publishes blank then hides, native closed event resets, activation closes through the reset path) | top-bar-search: "the panel closed event collapses the control and clears the state without hiding again", "the search hotkey toggles ... blanks then hides", "an engine response that arrives after Search was closed is never published", "Escape closes the panel with a blank publish before the native hide", "a successful activation resets the whole search state through the normal close path" |
| bottomBarPreviewRequestId.test.mjs (whole file: preview request ids come from the shared native allocator) | bottom-bar-windows: "the request id comes from the shared native allocator and is used verbatim for the show", "request ids strictly increase across successive previews and hides" |
| topBarPins.test.mjs "TopBar applyStackPins does not recursively reload pins during hydration" | top-bar-pins: "hydration lists the pins from the backend exactly once" |
| topBarFolderReorder.test.mjs "TopBar pinned folders wire drag reorder through existing persistence path" | top-bar-pins: "dragging past the threshold over a neighbour persists the new order ...", "dragging to the far end moves the pin last", "a rejected reorder reloads the real order from the backend" |
| topBarFolderReorder.test.mjs "TopBar keeps click and context menu behavior below drag threshold" | top-bar-pins: "movement under the drag threshold still counts as a click", "a press-release without movement opens the folder ...", context menu describe |
| topBarFolderReorder.test.mjs "TopBar holds stack popup focus while a pinned folder is pressed" | top-bar-pins: press/release hold ordering test, "Escape cancels a drag ...", "a pointer cancel releases the hold without acting", "unmounting during a press releases the popup focus hold" |
| topBarFolderReorder.test.mjs "TopBar ordinary pointerdown requests guarded popup close but pinned-folder pointerdown keeps switch path" | top-bar-pins: "pressing a pin while the stack popup is open switches folders instead of requesting a close"; top-bar-controls: "pressing elsewhere on the bar while the popup is open asks it to close; pressing the Stack button does not" |
| topBarControlReorder.test.mjs "TopBar wires six controls to pointer reorder and renderer persistence" | top-bar-controls "control reordering": default order written, saved order restored and healed, drag persists order, drag suppresses the release click, secondary button / cancel / below-threshold cases |
| topBarControlReorder.test.mjs "TopBar keeps stable popup anchors and all requested control renderers" | top-bar-panels (existing) anchors every panel to its button; top-bar-controls panel toggle/closed-event matrix over all five anchored controls |
| topBarControlReorder.test.mjs "captures a control pointer ..." source assertions (2 of 4 assertions; the pure `resolveTopBarControlPointerCaptureTarget` assertions stay) | top-bar-controls: "movement below the threshold is a normal click and keeps the order" |
| searchClearButtons.test.mjs "top-bar search renders icon-only button that opens centered search" | top-bar-search: "opens centered by default ..." (role/label query of the Open search button, aria-haspopup via top-bar-panels) |
| searchClearButtons.test.mjs "centered panel clear routes through query reset path and does not call provider directly" | top-bar-search: "an empty or whitespace query publishes a blank result set and never calls the engine" |

Not migrated (kept as text tests, reason): `searchPanelState`, `searchOverhaulPhase0/6`, `searchTypingFreezePhase1`, `contextMenuOverlayAcceptance`, `hotkeySystem`, `windowsKeyOverride`, `topBarCalendar`, `topBarMicControl`, `topBarTimeoutHygiene`, `taskbar*Contract`, `taskbarLauncherReliability`, `overlayDismissalWiring`, `panelToggleNativeContract`, `shellBarResize`: they mix Rust/CSS/markup text with TopBar/BottomBar wiring; the TopBar/BottomBar halves are now behaviour-covered (see report) but the per-assertion mapping and Rust-unit cross-checks were not completed in this pass.

### consolidation.md

# consolidation lane (Tier 2 item 10: one task runner, one git layer, Rust-owned UI state)

Behaviour replacements: `src-tauri/src/ui_state.rs` tests (compare-and-swap, concurrent writers, migration idempotence, corruption, newer schema, caps), `tests/uiState.test.mjs` (exactly-once delivery in every window, stale revisions dropped, first paint from the cache written only from confirmed state, offline use, migration, two-window conflict), `tests/themePersistence.test.mjs` / `themeRegistry.test.mjs` / `themePreview.test.mjs` / `shellPreferences.test.mjs` (rewritten against a faithful fake of the Rust store, `tests/support/fakeRustUiState.mjs`), `src-tauri/src/stack_popup/git_refresh_tests.rs` + `git_refresh.rs` tests (single-pass status equals the old sequential model in real repositories; warm refresh spawns at most three `git.exe`).

| Old test | Replacement / reason |
|---|---|
| controlPlaneRouting.test.mjs (whole file) | the Control Plane window, surface, commands and `src/lib/controlPlane.ts` were deleted (PRD-58); nothing left to route. The search row that used to open it now opens Settings: tests/components/top-bar-search.test.ts "command:open-settings" activation and tests/developerProviders.test.mjs "static settings command row opens Settings" |
| controlPlaneState.test.mjs (whole file) | pure view-state for the deleted Control Plane surface; surface and module removed |
| components/control-plane-surface.test.ts (whole file) | component deleted with the surface |
| devTools.test.mjs (whole file) | `src/lib/devTools.ts` and the Rust `dev_tools` task runner / tool plans / second git layer were unreachable (every command had no renderer grant) and were deleted (PRD-16, RS-17); Quick Commands is the single runner |
| workspaces.test.mjs (whole file) | the workspace activation-plan wrappers and commands were deleted; the persisted `workspaces` / `taskHistory` settings fields and their validation stay and keep their Rust tests in `workspaces.rs` / `settings.rs` |
| automationProviders.test.mjs (whole file) | `src/lib/automation.ts` and `providerContracts.ts` were renderer mirrors of the removed `parse_automation_cli`, `validate_automation_request`, `get_single_instance_forwarding_contract` and `resolve_provider_registry` commands; the CLI parser and validator stay native and are tested in `automation.rs` and `shell_lifecycle/forward.rs` |
| tier0GitHardeningContract.test.mjs "dev_tools git status runs git only through the hardened shared runner" | `dev_tools/git_status.rs` was deleted; the one git layer keeps its structured and unit coverage (`run_git_command builds argv through hardened_git_args...`, `git_tier0_tests.rs`) |
| tier0ConsoleWindowFlags.test.mjs row for `dev_tools/task_runner.rs spawn_task_child` | the module was deleted |
| themeSelectionCustomId.test.mjs (whole file) | the BroadcastChannel selection authority was deleted; selection is a compare-and-swap save in Rust, so there is no foreign-window request protocol left to validate. Unknown ids normalize to Base Dark in `persistThemeSelection` (themePersistence.test.mjs) |
| components/theme-selection-authority.test.ts (whole file) | same: the authority module and its discovery/offer/select protocol are gone |
| themePersistence.test.mjs "selection storage failure never applies a falsely successful new selection", "future schema refuses mutations...", "canonical write atomically publishes...", "compatibility mirror failure...", "stale envelope revision...", "editing retains baseline...", "inactive deletion..." | rewritten as behaviour tests against the Rust-store fake (same intents: failed save leaves selection, newer schema read-only, one write publishes collection and selection, cache failure does not negate a save, stale revisions rejected, baseline kept, atomic delete) |
| themeRegistry.test.mjs "theme sync listens for cross-webview updates and releases listeners" | replaced by "theme sync follows the Rust-owned selection, exactly once per change" and "a pushed snapshot older than the cache is dropped" (storage events and BroadcastChannel are no longer the transport) |
| ui_state.rs `migration_rejects_invalid_sections_without_partial_writes` | replaced by `migration_skips_an_invalid_section_and_still_commits_the_valid_ones` and `migration_with_only_invalid_sections_writes_nothing` (per-section migration) |
| shellPreferences.test.mjs "a lost compare-and-swap on preferences reloads and saves the same value once" | pinned whole-object replay; replaced by patch-level tests (stale reapplies only the patch, overlapping fields, rapid same field, typing while a snapshot arrives) |
| shellPreferences.test.mjs "preferences sync handles storage, BroadcastChannel updates, cleanup, and local listeners" | replaced by "preferences follow the Rust-owned value once per change, in every window, until cleanup" and "a lost compare-and-swap on preferences reloads and saves the same value once" |
| hotkeySystem.test.mjs `saveShellSettings ... broadcastShellSettings(saved)` assertion | the renderer no longer re-broadcasts settings; replaced by an assertion that listeners come from the native `settings:changed` event (row-for-row, no new text assertion) |
| contractsSettings.test.mjs / meltMigrationWiring.test.mjs / surfaceCodeSplitting.test.mjs entries for the Control Plane surface and the removed commands | parity tables lost the retired window; the generated-capability and surface-route parity checks themselves are unchanged |

### contracts.md

# contracts lane (generated bindings, typed errors, least-privilege capabilities, Rust relay)

Replacements: `tests/ipcContracts.test.mjs` (TypeScript-AST / JSON guards: single `invoke` import site, no renderer `emit`/`emitTo`, no event-name literal outside `src/ipc`, derived `IPC_COMMANDS`/`IPC_EVENTS`, bindings parity, error-code parity, capability matrix), `src-tauri/tests/shell_app_acl.rs` (exhaustive window x command matrix through the real `RuntimeAuthority`, unknown labels, remote origins, no default/emit permission, capability drift), `src-tauri/src/ipc/auth_guard_tests.rs` (`syn`: every granted command takes the window and authorizes first), `src-tauri/src/ipc/emit_guard_tests.rs` (`syn` no-broadcast guard + mock-runtime `emit_to(label)` proof), `src-tauri/src/ipc/relay.rs` tests (source/target/payload rules), `src-tauri/src/ipc/bindings.rs` (`bindings_are_current`).

| Old test | Replacement / reason |
|---|---|
| contractsSettings.test.mjs "frontend IPC contracts expose command, event, and surface constants for future wrappers" | registry parity is generated now: `IPC_COMMANDS`/`IPC_EVENTS` derive from `src/ipc/bindings.ts`; ipcContracts.test.mjs "generated command names match the inventory exactly" and "IPC_COMMANDS and IPC_EVENTS are derived from the generated inventory" |
| contractsSettings.test.mjs "event registry documents subset authority and excludes removed audio refresh event" | prose about a hand-maintained subset comment; the event list is generated, `removed events stay removed` is asserted by `contracts::tests::core_event_contracts_are_stable` |
| contractsSettings.test.mjs "Rust event contracts are authoritative and cover frontend event constants" | the frontend has no event literals: ipcContracts.test.mjs "no event-name literal outside src/ipc" |
| contractsSettings.test.mjs "backend settings and diagnostics commands are registered with hardened app config" (hand-listed capability `windows` arrays and the `control-plane` surface regex) | the exact capability inventory is `shell_app_acl.rs::capability_files_match_the_inventory_exactly`; the CSP assertions of the test stay |
| contractsSettings.test.mjs "shipped shell window surfaces have matching ..." (capability target per label) | adapted: capabilities are generated per window with grants; `control-plane` holds none by design |
| stackPopupPagingPhase4Wiring.test.mjs "stack popup emits visible-row window updates for virtualization-aware progressive loading" | `stack-browser:rows-window-changed` had no consumer and broadcast the folder path to every window; the emit was deleted |
| devTools.test.mjs capability description prose (four `capabilitySource` description regexes) and the `TASK_EVENTS` assertions | prose in hand-written capability descriptions; `task:started/output/completed` had no consumer and carried command output, so the events were removed |
| command_panel.rs `registered_size_save_authorizes_command_panel_before_settings_io`; process_manager.rs `kill_caller_policy_accepts_process_manager_only_and_redacts_denial`, `process_listing_requires_process_manager_caller_before_enumeration`, `termination_requires_caller_before_identity_or_termination_work`; quick_commands.rs `all_quick_command_handlers_authorize_the_invoking_panel_before_work`, `each_quick_command_policy_accepts_command_panel_only_and_redacts_denial`; quick_commands_tier1_tests.rs `search_launch_handler_is_top_bar_only_id_only_and_authorizes_first`; settings.rs `generic_settings_read_must_not_expose_quick_command_history_to_other_panels`, `generic_settings_save_must_reject_other_panels_before_any_settings_write`, `unrestricted_settings_routes_must_not_return_full_quick_command_bearing_settings`; stack_popup.rs `stack_phase1_matrix_commands_are_guarded_in_source` | regex-over-source "guard appears before storage" checks for the hand-written `authorize_stack_command` tables. Replaced by the structural `ipc::auth_guard_tests::granted_commands_receive_the_window_and_authorize_before_work` for every granted command, the generated policy (`ipc::policy`, exhaustive ACL matrix), and the existing behaviour tests of `settings_for_caller` (full settings only for the command panel) |
| `stack_popup::auth::STACK_GUARDED_COMMANDS` and `stack_folder_watch.rs` `watch_commands_are_popup_only_and_deny_other_surface_callers` (table lookup) | the dead test-only auth table was deleted; the same intent is asserted against the generated policy (`authorize_label`) |
| search_provider_acl.rs `search_activation_commands_have_autogenerated_permission_files_and_contract_constants` (contract-constant text half) | command constants are generated from the inventory; the permission-file half stays |
| `legacy-shell.toml` / `allow-legacy-shell-commands` assertions (hotkeySystem.test.mjs) | the legacy all-commands permission is gone; every grant is an individual `allow-<command>` in a generated per-window capability |
| tests reading hand-written `capabilities/<name>.json` (commandPanelWiring, contextMenuOverlayAcceptance, controlPlaneRouting, devTools, gracefulExitRouting, hotkeySystem, persistentTerminalPanel, settingsPanelWiring, snippingCapabilities, speechIndicator, stackBrowserPhase1Safety, stackBrowserTerminal, terminalPollingContract, trayPanelWiring) | path adapted to `capabilities/generated/`; assertions that required `core:default`, `core:event:allow-emit*` or a grant for a command with no renderer caller (`stop_terminal_panel_sessions`) now assert the opposite |
| text assertions on `authorize_stack_command(` / `.emit(` / `emit(TASK_PREVIEW_...)` in stackFileOperationProgress, stackPopupGitStatus, taskbarPreviewContract, taskbarGalleryContract, centeredSearchSurface, meltMigrationWiring, stackBasicTextEditorUi | intent kept, regexes adapted to `policy::authorize`, `ipc::emit::to_label` and the relay emitters |

<!-- classify: ipcContracts.test.mjs | structured | TypeScript AST, Svelte AST and JSON guards over the generated IPC contract -->

### git-panel.md

# git-panel lane (StackGitPanel characterization)

Replacement tests: `tests/components/git-panel-changes.test.ts`, `tests/components/git-panel-views.test.ts` (fixture: `tests/support/gitPanelHarness.ts`); existing `stack-git-push.test.ts` / `stack-git-mouse-navigation.test.ts` remain.

| Old test (tests/stackGitPanelRedContract.test.mjs) | Replacement / reason |
| --- | --- |
| destructive discard requires explicit confirmation and never targets untracked files | git-panel-changes: "discard asks for confirmation...", "untracked and staged-only rows offer no discard action", "failed discard..." (pure `confirmStackGitDiscard` still covered by the retained pure-state test) |
| stack git commit push leaves origin validation to native Git and preserves refresh warnings after success | git-panel-changes: "Commit & Push: push failure keeps the commit...", "commit success with a failing parent refresh...", stash default/untracked tests; stack-git-push.test.ts |
| StackGitPanel branch dropdown rows checkout and create branch from selected source ref | git-panel-views: "create branch sends name, checkout=true and chosen source", "clean checkout of a local branch..." |
| StackGitPanel marks local branches checked out in another worktree | git-panel-views: "dropdown groups local and remote branches..." (Other worktree label), "deleting a branch checked out in another worktree..." |
| stack git branches checkout prefers local branch for matching remote tail | git-panel-views: "checking out a remote branch uses the matching local branch name" |
| stack git checkout refreshes changed files and resets dropdown state to the checked out branch | git-panel-views: "clean checkout of a local branch runs immediately..." (status+branches refetch, label, dropdown closes) |
| stack git dropdown current branch uses the same live status source as the header label | git-panel-views: dropdown groups test (current disabled/no delete) + checkout label update |
| stack git dropdown confirms local branch deletion and protects current and remote branches | git-panel-views: "local branch delete confirms...", "failed delete reports the error...", "dropdown groups..." |
| linked-worktree branch deletion confirms once then removes optimistically and forces backend cleanup | git-panel-views: "deleting a branch checked out in another worktree warns and removes the worktree" |
| stack git create branch frontend contract forwards optional source branch | git-panel-views: create branch test asserts exact IPC request incl. sourceBranch |
| StackGitPanel shows sequential operation progress, detailed failures, and expandable output below header | git-panel-changes: commit/push/sync tests (labels, alert, Command output), git-panel-views: busy aria-busy/status test. Gap: transient "Pushing" label between commit and push is not asserted |

### non-giant-surfaces.md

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

### runes.md

# Runes lane (item 9): surfaces decomposed into feature modules

The assertions below matched the *spelling* of a Svelte surface (function names, `on:click`, `$:` lines, inline markup) that no longer exists after the split. They were removed one assertion at a time: a test that also asserted Rust, capability, CSS or IPC facts keeps that half. `tests/helpers/expandSurfaces.mjs` feeds the surface plus its modules to the tests that remain, so negative guards stay meaningful. Intents without a behaviour test were given one first: `command-panel-behaviour` (22), `settings-guards` (6), speech-history copy scoping, transcript zoom, `git-controllers`, `top-bar-controllers`.

| Old test (file: title) | Removed | Behaviour coverage |
|---|---|---|
| contextMenuPosition.test.mjs: stack popup wires computed context menu max-height CSS variables | 2 assertion(s) | context-menu, taskbar-group-menu, top-bar-pins, bottom-bar-windows |
| contextMenuOverlayAcceptance.test.mjs: overlay event listener has a capability target and a frontend IPC surface label | 1 assertion(s) | context-menu, taskbar-group-menu, top-bar-pins, bottom-bar-windows |
| centeredSearchSurface.test.mjs: top bar opens configured centered search from focus and typing without Ctrl+K reliance | 9 assertion(s) | top-bar-search, search-panel, search-providers-panel, top-bar-controls, settings-guards, settings-hotkeys |
| contextMenuOverlayAcceptance.test.mjs: overlay action transport retains authorized pin, task and launcher operations without trusting arbitrary requests | 2 assertion(s) | context-menu, taskbar-group-menu, top-bar-pins, bottom-bar-windows |
| contextMenuPosition.test.mjs: stack submenu stays attached to trigger and scrolls internally | 2 assertion(s) | context-menu, taskbar-group-menu, top-bar-pins, bottom-bar-windows |
| contextMenuOverlayAcceptance.test.mjs: unused transparent popup area dismisses on pointerdown while menu clicks remain interactive | whole test | context-menu, taskbar-group-menu, top-bar-pins, bottom-bar-windows |
| audioControls.test.mjs: top bar adds sound control left of time with immediate audio command calls | 5 assertion(s) | audio-panel |
| audioAutoRefresh.test.mjs: audio panel does not subscribe to removed refresh event contract | 4 assertion(s) | audio-panel |
| commandPanelCloseButton.test.mjs: command panel close button is accessible, uses the shared icon button and stays clear of the header text | whole test | command-panel, command-panel-behaviour |
| commandPanelTheme.test.mjs: quick commands keep compact icon controls and context-only history/edit actions | whole test | command-panel, command-panel-behaviour |
| contextMenuVisualRegression.test.mjs: overlay hides each new request until its measured placement commits | 2 assertion(s) | context-menu, taskbar-group-menu, top-bar-pins, bottom-bar-windows |
| commandPanelWiring.test.mjs: top bar command button is left of tray button and enforces popup exclusivity | 5 assertion(s) | command-panel, command-panel-behaviour |
| contextMenuOverlayAcceptance.test.mjs: opening overlay focuses first enabled menu action after Svelte renders it | 1 assertion(s) | context-menu, taskbar-group-menu, top-bar-pins, bottom-bar-windows |
| frontendUiPolicy.test.mjs: stack browser exposes editable path input and clickable segment navigation | 6 assertion(s) | surface component suites + structured guards (svelteRunesGuard, designSystemGuard) |
| hotkeySystem.test.mjs: Settings UI has accessible hotkey capture, conflict feedback, reset defaults, and no arbitrary action code | 1 assertion(s) | top-bar-search, search-panel, search-providers-panel, top-bar-controls, settings-guards, settings-hotkeys |
| centeredSearchSurface.test.mjs: top-bar direct input path publishes lightweight pending state and queues deferred search work | 3 assertion(s) | top-bar-search, search-panel, search-providers-panel, top-bar-controls, settings-guards, settings-hotkeys |
| globalCloseGlyphUniformity.test.mjs: global close glyphs use shared close icon and search icon is official | whole test | surface component suites + structured guards (svelteRunesGuard, designSystemGuard) |
| hotkeySystem.test.mjs: speech hotkey reaches same mic toggle command path as clicking control | 1 assertion(s) | top-bar-search, search-panel, search-providers-panel, top-bar-controls, settings-guards, settings-hotkeys |
| hotkeySystem.test.mjs: hotkey toggles reconcile native/manual search and Stack Browser close before reopening | whole test | top-bar-search, search-panel, search-providers-panel, top-bar-controls, settings-guards, settings-hotkeys |
| centeredSearchSurface.test.mjs: centered search surface targets top-bar explicitly for cross-window search intents | 7 assertion(s) | top-bar-search, search-panel, search-providers-panel, top-bar-controls, settings-guards, settings-hotkeys |
| frontendUiPolicy.test.mjs: stack browser sort headers expose active class helper and aria sort wiring | 3 assertion(s) | surface component suites + structured guards (svelteRunesGuard, designSystemGuard) |
| overlayDismissalWiring.test.mjs: stack browser delete confirmation stays inside stack popup webview | 6 assertion(s) | stack-popup-*, stack-* component suites; specs stack-*, fixture-journeys |
| meltMigrationWiring.test.mjs: shared JasonShell primitives wrap Melt builders | 17 assertion(s) | surface component suites + structured guards (svelteRunesGuard, designSystemGuard) |
| persistentSurfaceLifecycle.test.mjs: audio panel own close event stops visible polling state | whole test | top-bar-* suites; listener lifecycle: subscribeAll + per-surface unmount tests |
| hotkeySystem.test.mjs: eighth Quick Commands native dispatch pairs scoped top-bar event with existing launcher toggle handler | 2 assertion(s) | top-bar-search, search-panel, search-providers-panel, top-bar-controls, settings-guards, settings-hotkeys |
| persistentSurfaceLifecycle.test.mjs: audio panel open refreshes immediately before starting polling | whole test | top-bar-* suites; listener lifecycle: subscribeAll + per-surface unmount tests |
| centeredSearchSurface.test.mjs: centered search surface keeps a local optimistic query draft while backend search catches up | 3 assertion(s) | top-bar-search, search-panel, search-providers-panel, top-bar-controls, settings-guards, settings-hotkeys |
| persistentSurfaceLifecycle.test.mjs: stack popup documents the disposed guard reference pattern | whole test | top-bar-* suites; listener lifecycle: subscribeAll + per-surface unmount tests |
| persistentSurfaceLifecycle.test.mjs: ${componentName} guards async Tauri listener cleanup after destroy | whole test | top-bar-* suites; listener lifecycle: subscribeAll + per-surface unmount tests |
| persistentTerminalPanel.test.mjs: top bar terminal button sits before quick commands and toggles terminal panel | 10 assertion(s) | terminal-panel-lifecycle/tabs/interaction |
| persistentSurfaceLifecycle.test.mjs: ${componentName} uses guarded async listener lifecycle for persistent surface mount | whole test | top-bar-* suites; listener lifecycle: subscribeAll + per-surface unmount tests |
| centeredSearchSurface.test.mjs: centered search surface hides immediately on escape and only refocuses when panel focus is elsewhere | 1 assertion(s) | top-bar-search, search-panel, search-providers-panel, top-bar-controls, settings-guards, settings-hotkeys |
| persistentSurfaceLifecycle.test.mjs: command panel async callbacks return when disposed before mutating state | whole test | top-bar-* suites; listener lifecycle: subscribeAll + per-surface unmount tests |
| quickCommands.test.mjs: quick command output supports bounded transcript-only Ctrl keyboard and wheel zoom | 9 assertion(s) | command-panel, command-panel-behaviour |
| overlayDismissalWiring.test.mjs: stack browser exposes persisted resize grip and resize command wiring | 3 assertion(s) | stack-popup-*, stack-* component suites; specs stack-*, fixture-journeys |
| quickIcons.test.mjs: BottomBar keeps launcher order state but no longer renders inline launcher strip | 3 assertion(s) | bottom-bar-windows, bottom-bar-panels, task-gallery-runtime, taskbar-group-menu, quick-launch-*; specs task-gallery, fixture-journeys |
| audioControls.test.mjs: audio panel ignores stale failed commands and reverts current failures | 1 assertion(s) | audio-panel |
| overlayDismissalWiring.test.mjs: search panel has outside-dismiss and result-interaction handshake | 5 assertion(s) | stack-popup-*, stack-* component suites; specs stack-*, fixture-journeys |
| quickIcons.test.mjs: bottom bar quick launch button opens alphabetical upward list | 7 assertion(s) | bottom-bar-windows, bottom-bar-panels, task-gallery-runtime, taskbar-group-menu, quick-launch-*; specs task-gallery, fixture-journeys |
| searchAppCacheRefresh.test.mjs: top bar schedules app-cache warm retries from progress and complete provider timings | 3 assertion(s) | top-bar-search, search-panel, search-providers-panel, top-bar-controls, settings-guards, settings-hotkeys |
| overlayDismissalWiring.test.mjs: outside-pointer and native focus-loss search dismissal route through shared reset | whole test | stack-popup-*, stack-* component suites; specs stack-*, fixture-journeys |
| quickCommands.test.mjs: quick command transcript zoom re-tails only after effective size changes and preserves detached shells | whole test | command-panel, command-panel-behaviour |
| quickIcons.test.mjs: quick launch protocol source contracts keep camelCase payloads and scoped events | 2 assertion(s) | bottom-bar-windows, bottom-bar-panels, task-gallery-runtime, taskbar-group-menu, quick-launch-*; specs task-gallery, fixture-journeys |
| persistentTerminalPanel.test.mjs: terminal panel owns xterm, terminal-state notices, and poll fallback | 3 assertion(s) | terminal-panel-lifecycle/tabs/interaction |
| commandPanelWiring.test.mjs: command panel surface includes compact list actions, resize controls, and command-block editor flow | 41 assertion(s) | command-panel, command-panel-behaviour |
| quickLaunchReliability.test.mjs: quick launch button closes on pointerdown and suppresses the racing reopen click | 9 assertion(s) | bottom-bar-windows, bottom-bar-panels, task-gallery-runtime, taskbar-group-menu, quick-launch-*; specs task-gallery, fixture-journeys |
| searchOverhaulPhase6.test.mjs: phase 6 input handler updates query before any provider ranking storage filesystem or native show work | whole test | top-bar-search, search-panel, search-providers-panel, top-bar-controls, settings-guards, settings-hotkeys |
| searchOverhaulPhase0.test.mjs: top-bar input handler keeps forbidden work out of the direct input path | whole test | top-bar-search, search-panel, search-providers-panel, top-bar-controls, settings-guards, settings-hotkeys |
| persistentTerminalPanel.test.mjs: material symbol icon set keeps official 960-grid paths and equal inline sizing | 1 assertion(s) | terminal-panel-lifecycle/tabs/interaction |
| searchOverhaulPhase6.test.mjs: phase 6 top-bar publishes pending payload before deferred engine request and applies latest response only | whole test | top-bar-search, search-panel, search-providers-panel, top-bar-controls, settings-guards, settings-hotkeys |
| searchOverhaulPhase0.test.mjs: rapid typing publishes pending or current-best payload before provider resolution and gates stale responses | whole test | top-bar-search, search-panel, search-providers-panel, top-bar-controls, settings-guards, settings-hotkeys |
| searchOverhaulPhase6.test.mjs: phase 6 activation preserves window focus and control panel action contracts | whole test | top-bar-search, search-panel, search-providers-panel, top-bar-controls, settings-guards, settings-hotkeys |
| searchPanelState.test.mjs: top-bar defers expensive search render work out of the input handler | 19 assertion(s) | top-bar-search, search-panel, search-providers-panel, top-bar-controls, settings-guards, settings-hotkeys |
| persistentTerminalPanel.test.mjs: terminal tab close lives in the header and replaces the status dot on hover | 3 assertion(s) | terminal-panel-lifecycle/tabs/interaction |
| searchOverhaulPhase0.test.mjs: phase 6 removes TypeScript hot path legacy imports recorded by phase 0 | 1 assertion(s) | top-bar-search, search-panel, search-providers-panel, top-bar-controls, settings-guards, settings-hotkeys |
| searchOverhaulPhase6.test.mjs: phase 6 top-bar hot path imports new search engine and no legacy catalog ranking or system-search wrappers | 1 assertion(s) | top-bar-search, search-panel, search-providers-panel, top-bar-controls, settings-guards, settings-hotkeys |
| searchClearButtons.test.mjs: centered search panel renders independent clear button for non-empty displayed query | whole test | top-bar-search, search-panel, search-providers-panel, top-bar-controls, settings-guards, settings-hotkeys |
| searchOverhaulPhase6.test.mjs: phase 6 hot path does not use legacy source files or browser storage for visible result production | whole test | top-bar-search, search-panel, search-providers-panel, top-bar-controls, settings-guards, settings-hotkeys |
| searchOverhaulPhase0.test.mjs: top-bar import block has no legacy catalog ranking or legacy system wrapper import | 3 assertion(s) | top-bar-search, search-panel, search-providers-panel, top-bar-controls, settings-guards, settings-hotkeys |
| settingsPowerActionsPhase5.test.mjs: settings panel exposes three power actions behind in-panel confirmation | 4 assertion(s) | settings-guards, settings-exit, settings-hotkeys, settings-web-engine |
| shellBarResize.test.mjs: resize drags optimistically update local height and coalesce native IPC | whole test | top-bar-* suites; listener lifecycle: subscribeAll + per-surface unmount tests |
| shellOpenCloseEvents.test.mjs: audio panel surface listens for own close event and stops polling | 1 assertion(s) | stack-popup-*, stack-* component suites; specs stack-*, fixture-journeys |
| shellOpenCloseEvents.test.mjs: tray open event targets tray-panel and reloads icons on every show | 1 assertion(s) | stack-popup-*, stack-* component suites; specs stack-*, fixture-journeys |
| settingsPanelWiring.test.mjs: Stack editor font selector immediately follows app font and patches only editor preference | whole test | settings-guards, settings-exit, settings-hotkeys, settings-web-engine |
| speechHistoryPanelUi.test.mjs: copy settlement is row-scoped and stale-safe across close or reload | 2 assertion(s) | speech-history-panel, speech-indicator, top-bar-mic-control, top-bar-controls |
| stackBasicTextEditorUi.test.mjs: normal text files route to the directly mounted editor while unsupported files stay external | 3 assertion(s) | stack-popup-*, stack-* component suites; specs stack-*, fixture-journeys |
| settingsPanelWiring.test.mjs: settings panel keeps Stack Browser terminal profile inside JSON shell settings section | 1 assertion(s) | settings-guards, settings-exit, settings-hotkeys, settings-web-engine |
| shellBarResize.test.mjs: height persistence and locks use merge-safe backend commands instead of whole settings saves | 3 assertion(s) | top-bar-* suites; listener lifecycle: subscribeAll + per-surface unmount tests |
| shellBarResize.test.mjs: top and bottom bars gate visible resize handles behind unlocked settings | 10 assertion(s) | top-bar-* suites; listener lifecycle: subscribeAll + per-surface unmount tests |
| stackBrowserCloseButton.test.mjs: stack browser has an accessible token-styled close button wired to the surface close path | whole test | stack-popup-*, stack-* component suites; specs stack-*, fixture-journeys |
| stackBrowserMarginSelection.test.mjs: details pane owns pointerdown for full margin selection, rows and resize keep ownership | 5 assertion(s) | stack-popup-*, stack-* component suites; specs stack-*, fixture-journeys |
| stackBrowserPathAutocomplete.test.mjs: path autocomplete has IPC wrapper and stale-aware UI wiring | 9 assertion(s) | stack-popup-*, stack-* component suites; specs stack-*, fixture-journeys |
| stackBasicTextEditorUi.test.mjs: editor exposes loading, errors, file context, save controls, labelled CodeMirror host, and explicit close | 1 assertion(s) | stack-popup-*, stack-* component suites; specs stack-*, fixture-journeys |
| stackBrowserTerminal.test.mjs: stack terminal profile uses JSON shell settings from settings panel, not Stack Browser toolbar | 1 assertion(s) | stack-popup-*, stack-* component suites; specs stack-*, fixture-journeys |
| searchPanelState.test.mjs: top-bar cancels search work on native panel close and listens only to app index refreshes | whole test | top-bar-search, search-panel, search-providers-panel, top-bar-controls, settings-guards, settings-hotkeys |
| stackBasicTextEditorUi.test.mjs: save shortcuts leave an active parent-owned confirmation authoritative while staying available otherwise | 1 assertion(s) | stack-popup-*, stack-* component suites; specs stack-*, fixture-journeys |
| stackFileOperationProgress.test.mjs: one shared typed Stack file-operation event connects native emitter to popup-local listener | 1 assertion(s) | stack-popup-*, stack-* component suites; specs stack-*, fixture-journeys |
| stackGitIgnoreUi.test.mjs: shared confirmation focus trap discovers visible enabled descendants in DOM order | 1 assertion(s) | git-panel-changes/views, git-controllers, stack-git-* |
| stackBrowserPathAutocomplete.test.mjs: RightArrow accepting inline path completion keeps focus and caret for chained completion | 4 assertion(s) | stack-popup-*, stack-* component suites; specs stack-*, fixture-journeys |
| stackFileOperationProgress.test.mjs: paste reports planning, copy/move, refresh and completion or failure without guessing totals | 1 assertion(s) | stack-popup-*, stack-* component suites; specs stack-*, fixture-journeys |
| stackBasicTextEditorUi.test.mjs: save conflicts block stale retries and require a deliberate draft-discarding reload | 1 assertion(s) | stack-popup-*, stack-* component suites; specs stack-*, fixture-journeys |
| stackFileOperationProgress.test.mjs: native completion waits for frontend listing before reporting finished | 1 assertion(s) | stack-popup-*, stack-* component suites; specs stack-*, fixture-journeys |
| stackGitPanelRedContract.test.mjs: extracted StackGitPanel owns OpenChamber-like no-AI sections and controls | 2 assertion(s) | git-panel-changes/views, git-controllers, stack-git-* |
| stackBrowserPathAutocomplete.test.mjs: RightArrow accept immediately refreshes suggestions for committed path | whole test | stack-popup-*, stack-* component suites; specs stack-*, fixture-journeys |
| stackBasicTextEditorUi.test.mjs: every editor exit routes through one parent-owned dirty-draft guard | 14 assertion(s) | stack-popup-*, stack-* component suites; specs stack-*, fixture-journeys |
| stackMarkdownPreview.test.mjs: dirty Markdown Preview -> Edit -> Escape uses component dirty state, not remounted adapter baseline | 6 assertion(s) | stack-popup-*, stack-* component suites; specs stack-*, fixture-journeys |
| stackBrowserPathAutocomplete.test.mjs: Tab cycles through matching directory completions without opening the folder | 11 assertion(s) | stack-popup-*, stack-* component suites; specs stack-*, fixture-journeys |
| stackGitPanelRedContract.test.mjs: Stack Browser navigation shortcuts never capture Backspace from editable controls | 2 assertion(s) | git-panel-changes/views, git-controllers, stack-git-* |
| quickLaunchReliability.test.mjs: quick launch close handler leaves suppression for trailing click consumption only | 4 assertion(s) | bottom-bar-windows, bottom-bar-panels, task-gallery-runtime, taskbar-group-menu, quick-launch-*; specs task-gallery, fixture-journeys |
| stackGitPanelRedContract.test.mjs: StackGitPanel replaces the file grid instead of overlaying it | 4 assertion(s) | git-panel-changes/views, git-controllers, stack-git-* |
| searchPanelState.test.mjs: top-bar tracks and clears delayed rail scroll button updates | 9 assertion(s) | top-bar-search, search-panel, search-providers-panel, top-bar-controls, settings-guards, settings-hotkeys |
| stackBrowserPathAutocomplete.test.mjs: path blur timeout cannot reset draft during chained RightArrow accept flow | whole test | stack-popup-*, stack-* component suites; specs stack-*, fixture-journeys |
| stackGitPanelRedContract.test.mjs: StackGitPanel shared diff renderer owns one centered gutter for changes, history, and stashes | whole test | git-panel-changes/views, git-controllers, stack-git-* |
| stackPopupContextMenu.test.mjs: row context menu exposes Open with picker plus native association candidates only | 1 assertion(s) | stack-popup-*, stack-* component suites; specs stack-*, fixture-journeys |
| stackPopupContextMenu.test.mjs: Open with flyout is a sibling of the independently scrolling root menu | 4 assertion(s) | stack-popup-*, stack-* component suites; specs stack-*, fixture-journeys |
| stackPopupGitStatus.test.mjs: stack popup renders branch summary and minimal row git badges | 5 assertion(s) | git-panel-changes/views, git-controllers, stack-git-* |
| stackPopupMarqueeWiring.test.mjs: stack browser marquee starts only from details background and spacer surfaces | 3 assertion(s) | stack-popup-*, stack-* component suites; specs stack-*, fixture-journeys |
| searchPanelState.test.mjs: search-panel fallback fetches cannot overwrite newer event payloads | whole test | top-bar-search, search-panel, search-providers-panel, top-bar-controls, settings-guards, settings-hotkeys |
| stackPopupContextMenu.test.mjs: background context menu is available off rows and keeps selection actions | 4 assertion(s) | stack-popup-*, stack-* component suites; specs stack-*, fixture-journeys |
| stackPopupNativeDrag.test.mjs: outbound rows do not give HTML DataTransfer ownership of native file drag | 1 assertion(s) | stack-popup-*, stack-* component suites; specs stack-*, fixture-journeys |
| stackPopupMarqueeWiring.test.mjs: stack browser marquee preserves row drag and resize pointer ownership | 4 assertion(s) | stack-popup-*, stack-* component suites; specs stack-*, fixture-journeys |
| stackPopupNewTextFileFlow.test.mjs: new text file creation delegates rename behavior to the view-model helper | whole test | stack-popup-*, stack-* component suites; specs stack-*, fixture-journeys |
| stackPopupPagingPhase3Wiring.test.mjs: stack popup icon hydration queue is bounded and does not schedule unbounded work | 1 assertion(s) | stack-popup-*, stack-* component suites; specs stack-*, fixture-journeys |
| stackPopupContextMenu.test.mjs: stack browser starts drag via row press and window pointer motion, not HTML dragstart | 2 assertion(s) | stack-popup-*, stack-* component suites; specs stack-*, fixture-journeys |
| stackPopupNewTextFileFlow.test.mjs: new folder and ordinary rename still use the existing inline editor focus path | whole test | stack-popup-*, stack-* component suites; specs stack-*, fixture-journeys |
| stackPopupPagingPhase3Wiring.test.mjs: stack popup tracks icon hydration completion separately from metadata loading | 1 assertion(s) | stack-popup-*, stack-* component suites; specs stack-*, fixture-journeys |
| searchPanelState.test.mjs: centered search surface keeps local typing immediate without unconditional payload refocus | 5 assertion(s) | top-bar-search, search-panel, search-providers-panel, top-bar-controls, settings-guards, settings-hotkeys |
| stackPopupPagingPhase5Wiring.test.mjs: stack popup icon hydration tracks icon-cache hits and misses for completion diagnostics | 2 assertion(s) | stack-popup-*, stack-* component suites; specs stack-*, fixture-journeys |
| stackPopupPagingPhase4Wiring.test.mjs: stack popup progressive page handling uses a guarded focus helper instead of unconditional per-page focus | whole test | stack-popup-*, stack-* component suites; specs stack-*, fixture-journeys |
| stackPopupPagingPhase6Responsiveness.test.mjs: icon hydration prioritizes visible rows without restarting the whole folder queue | whole test | stack-popup-*, stack-* component suites; specs stack-*, fixture-journeys |
| stackPopupPagingPhase5Wiring.test.mjs: stack popup keeps stale guards around async icon diagnostics completion | whole test | stack-popup-*, stack-* component suites; specs stack-*, fixture-journeys |
| meltMigrationWiring.test.mjs: settings and control-plane surfaces consume Melt-backed controls without collapsing Tauri surfaces | whole test | surface component suites + structured guards (svelteRunesGuard, designSystemGuard) |
| searchPanelState.test.mjs: top-bar search uses icon button and centered open flow | 2 assertion(s) | top-bar-search, search-panel, search-providers-panel, top-bar-controls, settings-guards, settings-hotkeys |
| stackPopupPagingPhase6Responsiveness.test.mjs: visible-row priority and window telemetry use filtered visible entries | 3 assertion(s) | stack-popup-*, stack-* component suites; specs stack-*, fixture-journeys |
| searchPanelState.test.mjs: centered search query events cannot fall back to legacy anchored mode | whole test | top-bar-search, search-panel, search-providers-panel, top-bar-controls, settings-guards, settings-hotkeys |
| taskPreviewBaseline.test.mjs: inset lens geometry is border1 padding10 header36 zero gap and fine frame border | whole test | bottom-bar-windows, bottom-bar-panels, task-gallery-runtime, taskbar-group-menu, quick-launch-*; specs task-gallery, fixture-journeys |
| stackPopupPagingPhase6Responsiveness.test.mjs: folder search input refreshes filtered visible-row icon priority without scroll events | whole test | stack-popup-*, stack-* component suites; specs stack-*, fixture-journeys |
| searchPanelState.test.mjs: search panel renders a flat visibleRows model instead of grouped buckets | 1 assertion(s) | top-bar-search, search-panel, search-providers-panel, top-bar-controls, settings-guards, settings-hotkeys |
| searchPanelState.test.mjs: search panel keyboard and aria state follow visibleRows order | 3 assertion(s) | top-bar-search, search-panel, search-providers-panel, top-bar-controls, settings-guards, settings-hotkeys |
| meltMigrationWiring.test.mjs: search panel keeps pinning input-owned while safe buttons use Melt-backed controls | 6 assertion(s) | surface component suites + structured guards (svelteRunesGuard, designSystemGuard) |
| taskPreviewTextPolish.test.mjs: preview header separates primary title from secondary process text | 2 assertion(s) | bottom-bar-windows, bottom-bar-panels, task-gallery-runtime, taskbar-group-menu, quick-launch-*; specs task-gallery, fixture-journeys |
| taskPreviewRetention.test.mjs: preview outer root owns full-bounds hover retention handlers | 2 assertion(s) | bottom-bar-windows, bottom-bar-panels, task-gallery-runtime, taskbar-group-menu, quick-launch-*; specs task-gallery, fixture-journeys |
| taskWindowSnapshotPipeline.test.mjs: task window snapshots are producer-driven, not permanent frontend polls | 1 assertion(s) | bottom-bar-windows, bottom-bar-panels, task-gallery-runtime, taskbar-group-menu, quick-launch-*; specs task-gallery, fixture-journeys |
| taskbarAttentionModel.test.mjs: bottom bar binds attention only on the requesting tile, not the whole group | 2 assertion(s) | bottom-bar-windows, bottom-bar-panels, task-gallery-runtime, taskbar-group-menu, quick-launch-*; specs task-gallery, fixture-journeys |
| taskWindowSnapshotPipeline.test.mjs: taskbar snapshot consumers reject stale or equal sequences | whole test | bottom-bar-windows, bottom-bar-panels, task-gallery-runtime, taskbar-group-menu, quick-launch-*; specs task-gallery, fixture-journeys |
| stackPopupPagingPhase6Responsiveness.test.mjs: icon progress counts queued visible-priority rows as unresolved | 6 assertion(s) | stack-popup-*, stack-* component suites; specs stack-*, fixture-journeys |
| taskbarGalleryContract.test.mjs: capsule retains native gallery affordance and exposes shared group context menu | 3 assertion(s) | bottom-bar-windows, bottom-bar-panels, task-gallery-runtime, taskbar-group-menu, quick-launch-*; specs task-gallery, fixture-journeys |
| taskbarLauncherReliability.test.mjs: active task window context menu exposes PID lookup and taskbar pin actions | 1 assertion(s) | bottom-bar-windows, bottom-bar-panels, task-gallery-runtime, taskbar-group-menu, quick-launch-*; specs task-gallery, fixture-journeys |
| taskbarUxState.test.mjs: renders attentive task groups with neutral quantity, amber toast cue, and active suppression | 5 assertion(s) | bottom-bar-windows, bottom-bar-panels, task-gallery-runtime, taskbar-group-menu, quick-launch-*; specs task-gallery, fixture-journeys |
| taskbarPreviewContract.test.mjs: taskbar preview identity state stays safe without a visual seam connector | 11 assertion(s) | bottom-bar-windows, bottom-bar-panels, task-gallery-runtime, taskbar-group-menu, quick-launch-*; specs task-gallery, fixture-journeys |
| stackPopupPagingPhase6Responsiveness.test.mjs: icon hydration applies one merged state update per resolved batch | 2 assertion(s) | stack-popup-*, stack-* component suites; specs stack-*, fixture-journeys |
| taskbarGalleryContract.test.mjs: capsule hover opens gallery after a cancellable dwell | whole test | bottom-bar-windows, bottom-bar-panels, task-gallery-runtime, taskbar-group-menu, quick-launch-*; specs task-gallery, fixture-journeys |
| taskPreviewRetention.test.mjs: scheduled hide keeps preview alive until backend hide event arrives | 1 assertion(s) | bottom-bar-windows, bottom-bar-panels, task-gallery-runtime, taskbar-group-menu, quick-launch-*; specs task-gallery, fixture-journeys |
| taskbarWindows.test.mjs: task window activation updates active highlight before cached snapshot refresh | 2 assertion(s) | bottom-bar-windows, bottom-bar-panels, task-gallery-runtime, taskbar-group-menu, quick-launch-*; specs task-gallery, fixture-journeys |
| taskbarUxState.test.mjs: sizes task buttons as equal flex items without content-sized bounds | 1 assertion(s) | bottom-bar-windows, bottom-bar-panels, task-gallery-runtime, taskbar-group-menu, quick-launch-*; specs task-gallery, fixture-journeys |
| themeTerminalBoundary.test.mjs: persistent terminal constructors keep unchanged line geometry and gain the shared theme | 1 assertion(s) | terminal-panel-lifecycle/tabs/interaction |
| topBarCalendar.test.mjs: top bar time pill owns an Explorer-like scrollable calendar flyout | 5 assertion(s) | top-bar-* suites; listener lifecycle: subscribeAll + per-surface unmount tests |
| stackBasicTextEditorUi.test.mjs: folder, popup-request, editor-back, and surface-close routes use dirty-draft guard | 11 assertion(s) | stack-popup-*, stack-* component suites; specs stack-*, fixture-journeys |
| taskPreviewRetention.test.mjs: preview close button is accessible, token-styled, and does not activate preview | whole test | bottom-bar-windows, bottom-bar-panels, task-gallery-runtime, taskbar-group-menu, quick-launch-*; specs task-gallery, fixture-journeys |
| topBarMicControl.test.mjs: typed Tauri wrapper owns canonical invoke and listen contracts | 1 assertion(s) | top-bar-* suites; listener lifecycle: subscribeAll + per-surface unmount tests |
| topBarMicControl.test.mjs: component uses lifecycle-safe listener and accessible native-driven presentation | 1 assertion(s) | top-bar-* suites; listener lifecycle: subscribeAll + per-surface unmount tests |
| topBarTimeoutHygiene.test.mjs: top bar tracks and clears delayed rail scroll updates | 7 assertion(s) | top-bar-* suites; listener lifecycle: subscribeAll + per-surface unmount tests |
| taskbarGalleryContract.test.mjs: rapid capsule click opens focused gallery from captured pointer release without dwell | whole test | bottom-bar-windows, bottom-bar-panels, task-gallery-runtime, taskbar-group-menu, quick-launch-*; specs task-gallery, fixture-journeys |
| taskbarPreviewContract.test.mjs: stale task preview hide cannot clear a newer tile connector | whole test | bottom-bar-windows, bottom-bar-panels, task-gallery-runtime, taskbar-group-menu, quick-launch-*; specs task-gallery, fixture-journeys |
| taskbarGalleryContract.test.mjs: click-open guard survives native show resolution until nonce-matched gallery entry | 4 assertion(s) | bottom-bar-windows, bottom-bar-panels, task-gallery-runtime, taskbar-group-menu, quick-launch-*; specs task-gallery, fixture-journeys |
| trayPanelWiring.test.mjs: top bar exposes tray button left of sound and keeps popup state mutually exclusive | 5 assertion(s) | tray-panel, top-bar-controls |
| trayPanelRetention.test.mjs: tray invoke failure stores inline invoke error and keeps snapshot visible | 1 assertion(s) | tray-panel, top-bar-controls |
| vscodeFolderOpenPhase4.test.mjs: phase 4 stack browser context menus expose folder and current-path Open in VS Code | whole test | stack-popup-*, stack-* component suites; specs stack-*, fixture-journeys |
| windowsKeyOverride.test.mjs: TopBar listens for native-only standard hotkey events through existing panel paths | 6 assertion(s) | top-bar-search, search-panel, search-providers-panel, top-bar-controls, settings-guards, settings-hotkeys |
| meltMigrationWiring.test.mjs: stack-popup safe controls use MeltActionButton while risky grid/ref controls stay raw by design | 12 assertion(s) | surface component suites + structured guards (svelteRunesGuard, designSystemGuard) |
| trayPanelRetention.test.mjs: top bar only observes tray-panel closed event, never tray icon invoke outcome | whole test | tray-panel, top-bar-controls |
| taskbarGalleryContract.test.mjs: gallery close cancellation requires current gallery nonce but preserves preview entry | 1 assertion(s) | bottom-bar-windows, bottom-bar-panels, task-gallery-runtime, taskbar-group-menu, quick-launch-*; specs task-gallery, fixture-journeys |
| taskbarPreviewContract.test.mjs: floating task preview leaves source tile normal border and bevel untouched | 2 assertion(s) | bottom-bar-windows, bottom-bar-panels, task-gallery-runtime, taskbar-group-menu, quick-launch-*; specs task-gallery, fixture-journeys |
| taskbarGalleryContract.test.mjs: gallery lifecycle closes on escape and stale snapshot | 2 assertion(s) | bottom-bar-windows, bottom-bar-panels, task-gallery-runtime, taskbar-group-menu, quick-launch-*; specs task-gallery, fixture-journeys |
| taskbarPreviewContract.test.mjs: stale preview show cannot leave an unconnected native preview | whole test | bottom-bar-windows, bottom-bar-panels, task-gallery-runtime, taskbar-group-menu, quick-launch-*; specs task-gallery, fixture-journeys |
| taskbarGalleryContract.test.mjs: direct task buttons keep existing action semantics | whole test | bottom-bar-windows, bottom-bar-panels, task-gallery-runtime, taskbar-group-menu, quick-launch-*; specs task-gallery, fixture-journeys |
| taskbarPreviewContract.test.mjs: task preview surface gives native DWM thumbnails an unobstructed frame | 1 assertion(s) | bottom-bar-windows, bottom-bar-panels, task-gallery-runtime, taskbar-group-menu, quick-launch-*; specs task-gallery, fixture-journeys |
| windowsKeyOverride.test.mjs: Alt+Backquote uses explicit layout-sensitive virtual key and existing terminal event | 1 assertion(s) | top-bar-search, search-panel, search-providers-panel, top-bar-controls, settings-guards, settings-hotkeys |
| taskbarGalleryContract.test.mjs: gallery blur honors native context-menu focus hold | whole test | bottom-bar-windows, bottom-bar-panels, task-gallery-runtime, taskbar-group-menu, quick-launch-*; specs task-gallery, fixture-journeys |
| windowsKeyOverride.test.mjs: Alt+1 toggles Stack Browser from native hotkey and top bar wiring | 4 assertion(s) | top-bar-search, search-panel, search-providers-panel, top-bar-controls, settings-guards, settings-hotkeys |
| taskbarGalleryContract.test.mjs: closing a gallery preview retains the gallery until snapshot count leaves capsule mode | 2 assertion(s) | bottom-bar-windows, bottom-bar-panels, task-gallery-runtime, taskbar-group-menu, quick-launch-*; specs task-gallery, fixture-journeys |
| taskbarGalleryContract.test.mjs: hover-open gallery does not steal native focus | 2 assertion(s) | bottom-bar-windows, bottom-bar-panels, task-gallery-runtime, taskbar-group-menu, quick-launch-*; specs task-gallery, fixture-journeys |
| taskbarGalleryContract.test.mjs: inline gallery keeps pointer-crossing lifetime without separate preview dependency | 6 assertion(s) | bottom-bar-windows, bottom-bar-panels, task-gallery-runtime, taskbar-group-menu, quick-launch-*; specs task-gallery, fixture-journeys |
| windowsKeyOverride.test.mjs: top bar places Stack Browser toggle button between settings and pinned folders | 2 assertion(s) | top-bar-search, search-panel, search-providers-panel, top-bar-controls, settings-guards, settings-hotkeys |
| windowsKeyOverride.test.mjs: Settings hotkey controls stay disabled until settings load succeeds | whole test | top-bar-search, search-panel, search-providers-panel, top-bar-controls, settings-guards, settings-hotkeys |
| taskbarGalleryContract.test.mjs: snapshot closes gallery when its group leaves capsule mode | whole test | bottom-bar-windows, bottom-bar-panels, task-gallery-runtime, taskbar-group-menu, quick-launch-*; specs task-gallery, fixture-journeys |
| windowsKeyOverride.test.mjs: Settings Stack Browser terminal selector cannot persist before authoritative settings load | 7 assertion(s) | top-bar-search, search-panel, search-providers-panel, top-bar-controls, settings-guards, settings-hotkeys |
| meltMigrationWiring.test.mjs: top-bar action and pinned-folder controls use Melt-backed buttons without breaking shell flows | 11 assertion(s) | surface component suites + structured guards (svelteRunesGuard, designSystemGuard) |
| meltMigrationWiring.test.mjs: bottom-bar command buttons use Melt-backed action buttons without changing taskbar semantics | 17 assertion(s) | surface component suites + structured guards (svelteRunesGuard, designSystemGuard) |
| speechIndicator.test.mjs: indicator tracks only matching recording nonce and hides on every nonrecording state | 1 assertion(s) | speech-history-panel, speech-indicator, top-bar-mic-control, top-bar-controls |
| stackFileOperationProgress.test.mjs: delete refreshes after native success, and elapsed clock ticks between events | whole test | stack-popup-*, stack-* component suites; specs stack-*, fixture-journeys |
| speechIndicator.test.mjs: nonrecording status hides the indicator even when its nonce differs from the recording nonce | whole test | speech-history-panel, speech-indicator, top-bar-mic-control, top-bar-controls |
| stackPopupGitStatus.test.mjs: stack git status dialog is upgraded into a dense developer workbench | 1 assertion(s) | git-panel-changes/views, git-controllers, stack-git-* |
| stackFileOperationProgress.test.mjs: delete batch reports target failures at termination rather than retrying per target | whole test | stack-popup-*, stack-* component suites; specs stack-*, fixture-journeys |
| stackBrowserToolbarIcons.test.mjs: stack browser entire status sits inline after Pin before Search without footer reservation | 3 assertion(s) | stack-popup-*, stack-* component suites; specs stack-*, fixture-journeys |
| stackBrowserToolbarIcons.test.mjs: stack browser toolbar text buttons are Material Symbol icon buttons with accessible labels | 2 assertion(s) | stack-popup-*, stack-* component suites; specs stack-*, fixture-journeys |
| stackBrowserToolbarIcons.test.mjs: stack browser pins the current folder from a shared 1rem Material Symbol immediately after Reveal | 2 assertion(s) | stack-popup-*, stack-* component suites; specs stack-*, fixture-journeys |
| stackBrowserToolbarIcons.test.mjs: stack browser search wrapper uses icon-only chrome while context menus keep text labels | whole test | stack-popup-*, stack-* component suites; specs stack-*, fixture-journeys |
| stackBrowserToolbarIcons.test.mjs: stack browser search exposes a clear button only for a non-empty query | whole test | stack-popup-*, stack-* component suites; specs stack-*, fixture-journeys |
| stackBrowserToolbarIcons.test.mjs: Escape unfocuses stack browser search without closing or clearing it | whole test | stack-popup-*, stack-* component suites; specs stack-*, fixture-journeys |
| commandPanelWiring.test.mjs: artifact actions preserve panel lifecycle and settings mutation authority | 2 assertion(s) | command-panel, command-panel-behaviour |
| commandPanelWiring.test.mjs: quick command ordering uses versioned migration, authoritative arrays, and one mutation pipeline | whole test | command-panel, command-panel-behaviour |
| commandPanelWiring.test.mjs: quick command create action uses copied add icon while retaining accessible name and behavior | whole test | command-panel, command-panel-behaviour |
| commandPanelWiring.test.mjs: quick command saved-command actions use copied icons while retaining names and handlers | whole test | command-panel, command-panel-behaviour |
| commandPanelWiring.test.mjs: command panel transcript host remains a labelled read-only focusable log with copy and context handlers | 2 assertion(s) | command-panel, command-panel-behaviour |
| commandPanelWiring.test.mjs: quick command transcripts tail output until the user scrolls away from bottom | 15 assertion(s) | command-panel, command-panel-behaviour |
| commandPanelWiring.test.mjs: command panel keeps stopping run visible with disabled stop affordance | 3 assertion(s) | command-panel, command-panel-behaviour |
| commandPanelWiring.test.mjs: starting a quick command closes prior expanded runs for only that command | whole test | command-panel, command-panel-behaviour |
| commandPanelWiring.test.mjs: saved-command selection preserves Previous runs and refreshes the newly selected command history | whole test | command-panel, command-panel-behaviour |
| commandPanelWiring.test.mjs: context Edit command always opens Configuration without changing ordinary row selection behavior | 1 assertion(s) | command-panel, command-panel-behaviour |
| commandPanelWiring.test.mjs: context Previous runs selects its command and refreshes history exactly once | 5 assertion(s) | command-panel, command-panel-behaviour |
| commandPanelWiring.test.mjs: saved-command row left click selects except actions and suppressed post-drag click | whole test | command-panel, command-panel-behaviour |
| commandPanelWiring.test.mjs: command panel terminal events clear active quick command state immediately | whole test | command-panel, command-panel-behaviour |
| searchTypingFreezePhase1 (9 tests extracting TopBar functions by name) | removed by hand | top-bar-search |
| snippingStackVisibility fixture tests (8, executed functions cut out of TopBar source) | removed by hand | top-bar-controls, top-bar-panels |
| windowsKeyOverride: Settings terminal selector cannot persist before load | removed by hand | settings-guards |
| speechHotkeyPasteTarget: TopBar listener spelling | removed by hand | top-bar-controls (reservation and stale nonce) |
| stackFileOperationProgress: UI finish ordering loop | removed by hand | stack-popup-file-operations (progress) |

### rust-async.md

# rust-async lane (async commands, COM workers, settings cache, launcher removal)

Behaviour replacements live in Rust unit tests: `src-tauri/src/ipc/workers.rs` (worker queue, shutdown, interactive budgets, properties worker), `ipc/main_thread.rs` (UI hop claim/cancel), `ipc/lane.rs` (latest-wins lane, coalescer), `ipc/inventory_guard_tests.rs` (structured `syn` guard: thread class, blocking primitives, worker-held locks, UI-thread closures), `settings.rs` (cache coherence), `quick_launch_panel.rs` (generation tombstones), `task_preview.rs` (`ordering_tests`), `launchers.rs` (self-apartmented link resolution from a raw thread).

| Old test | Replacement / reason |
|---|---|
| backendBlockingLockBoundaries.test.mjs "task preview window operations happen after runtime guard is dropped" | task_preview.rs `ordering_tests`: "the_runtime_state_lock_is_never_held_across_a_window_call", "current_request_publishes_places_then_reveals_in_order" |
| taskbarPreviewContract.test.mjs "task preview publish path rechecks request freshness before emitting native state" | task_preview.rs `ordering_tests`: "superseded_request_touches_no_window", "a_hide_queued_before_the_final_closure_wins_over_a_slow_capture", "a_hide_after_the_final_closure_is_ordered_after_the_show" |
| taskbarPreviewContract.test.mjs "task preview publish path does not hold runtime mutex across Tauri window operations" (publish half; the hide-path half was kept as "task preview hide path releases the runtime mutex before touching the window") | task_preview.rs `ordering_tests`: "the_runtime_state_lock_is_never_held_across_a_window_call", "publish_failure_releases_the_live_thumbnail_of_the_current_request" |
| stackBrowserPhase1Safety / stackFileOperationProgress / backendBlockingLockBoundaries(+P6) assertions about `delete_stack_item` (assertion rows removed with the command; `delete_stack_items` rows stay) | the single-item command was deleted; `delete_stack_items` keeps its text assertions and the ACL test `delete_stack_items_is_stack_popup_only` |
| quickLaunchReliability.test.mjs "quick launch backend owns blur hold and release around native menu" | the native quick-launch context menu command and its focus hold were deleted (no component called it); focus-loss now acts only on a live session: quick_launch_panel.rs tests "hide_with_nothing_open_still_advances_the_generation", "late_completion_of_an_old_session_does_not_hide_the_new_one" |
| quickLaunchReliability.test.mjs "quick launch command surface is registered in native IPC and contracts" | removed command; registration parity is structural: `ipc::inventory_guard_tests::every_tauri_command_is_registered_and_every_entry_resolves` |
| quickIcons.test.mjs "quick launch protocol source contracts ..." (focus-hold assertion lines only) | assertions adapted to the generation/`hide_after_action` design; the rest of the test stays |
| taskbarGalleryContract.test.mjs "gallery menu resolves the clicked window pid natively" | the native gallery context-menu command was deleted (no component called it); the lock deadlock class it carried is covered by the inventory guard rule "main-thread body takes a lock that workers hold across window calls" |
| taskbarLauncherReliability.test.mjs "Explorer launcher context menu exposes Windows taskbar unpin only through validated lnk path" | `run_taskbar_launcher_action`, `unpin_pinned_taskbar_app` and the launcher overlay kind were unreachable and deleted |
| tier0ConsoleWindowFlags.test.mjs "launchers.rs copy_text_to_clipboard spawns with no_console_window" and "launchers.rs applies it ONLY to the clipboard helper" | `copy_text_to_clipboard` was deleted with the launcher menu actions; no console-spawning code remains in launchers.rs |
| quickIconsPhase3.test.mjs "frontend taskbar context menu wrapper exposes Explorer launcher and task-window menus only" (positive assertions inverted) | wrappers for the deleted popup-menu commands are gone; the test now asserts they stay gone |
| panelToggleNativeContract.test.mjs "both native task-menu PID routes explicitly disable toggling" | one route remains (`run_task_window_action`); count adjusted from 2 to 1 |
| contextMenuOverlayAcceptance.test.mjs launcher-fallback assertion | the overlay `launcher` kind was removed |
| hotkeySystem.test.mjs / overlayDismissalWiring.test.mjs / settings_owner_hotkey_save_contract.rs / quickIcons.test.mjs | renamed identifiers only (`save_unrelated_settings_locked`, `owner_raw`); intent unchanged |
| speechIndicator.test.mjs `getCurrentWindow().show/hide` assertion | inverted: native owns the indicator's visibility, the renderer's window show/hide is ACL-denied |

### search-tier3.md

Search hub (Tier 3 item 3): usage ranking moved to Rust and the renderer modules `searchRanking.ts` and `searchUsage.ts` were deleted.

| Old test (file: title) | Removed | Replacement / reason |
| --- | --- | --- |
| searchRanking.test.mjs | whole file | Module deleted. Usage scoring, caps, hashing and plain-key removal: Rust `search/usage_tier3_tests.rs`, `search/usage_tier3c_tests.rs` |
| searchUxState.test.mjs: ranking accepts injected usage; ranking caches usage map | 2 tests | Module deleted; same Rust usage tests |
| searchStateStorage.test.mjs: usage comes from Rust; usage reader returns a copy | 2 tests | Renderer no longer reads counts. Migration, mirror and panel-size cases are kept |
| searchOverhaulPhase0.test.mjs: `searchRanking.ts` path and legacy-import entries | 2 assertions | The module no longer exists; the remaining import bans still hold |

### stack-popup.md

# stack-popup lane (StackPopupSurface characterization)

Replacement tests: `tests/components/stack-popup-file-operations.test.ts`, `stack-popup-navigation-selection.test.ts`, `stack-popup-editor-lifecycle.test.ts` (fixture: `tests/support/stackSurfaceHarness.ts`); existing `stack-*.test.ts` remain.

| Old test | Replacement / reason |
| --- | --- |
| tests/stackFileOperationProgress.test.mjs "clipboard copy/cut gives immediate item-count feedback in accessible toolbar status" | stack-popup-file-operations: "Copy and Cut report item counts and send selected paths..." plus stack-toolbar-status "clipboard ... preserves immediate singular/plural count feedback" (role=status live region). The `doesNotMatch progressbar` half was stale (determinate operations legitimately render a progressbar, asserted in the progress test). |

Retained text assertions (not deleted): the other tests in the files listed in the dispatch mix Rust/top-bar/native source checks with UI intent in the same test, or assert Rust emitter/auth wiring with no Rust unit test named as replacement. UI-only intents now additionally covered by behaviour tests: operation-id scoping and stale-progress rejection, single batch delete + failure summary, dirty-editor guard on typed path / breadcrumb / open request / native close, unhandled-free hide failure, watch retire on close.

### state-feed.md

State feed (Tier 3 item 7, slices 1-4): the audio panel, tray panel, taskbar windows and launchers, stack pins and the UI state follow Rust-owned state-feed topics instead of events, pulls and renderer polls. Behaviour is covered by `tests/components/state-feed-store.test.ts`, `tests/components/state-feed-migration.test.ts`, `tests/components/audio-panel.test.ts`, `tests/components/tray-panel.test.ts`, the bottom-bar and top-bar component suites, `src-tauri/tests/state_feed_hub.rs` and `src-tauri/tests/state_feed_acl.rs`.

| Old test (file: title) | Removed | Replacement / reason |
| --- | --- | --- |
| audioAutoRefresh.test.mjs | whole file (3 tests) | The debounced refresh, 2 s renderer poll and `AudioRefreshReason` are gone (Rust polls the endpoints only while the panel is subscribed). Behaviour: `audio-panel.test.ts` "never polls", `state-feed-migration.test.ts` slice 3 audio cases |
| audioControls.test.mjs: audio panel ignores stale failed commands and reverts current failures | 1 test, 3 assertions | The `getAudioState()` re-read after a failed command no longer exists. Optimistic guard and revert: `audio-panel.test.ts` "keeps the optimistic slider value ..." and "a failed update reports the error ..." |
| audioControls.test.mjs: audio wrapper exposes stable command constants | 1 assertion | `getState: 'get_audio_state'` removed from `AUDIO_COMMANDS` (the command is retired) |
| persistentSurfaceLifecycle.test.mjs: audio panel stays idle on hidden persistent mount; audio refresh events do not schedule hidden-panel work | 2 tests | The refresh timers and polling they pinned are gone. A hidden panel costs Rust nothing: `state-feed-migration.test.ts` "slice 3: the audio panel shows current state on first open ..." |
| persistentSurfaceLifecycle.test.mjs: tray panel async callbacks return when disposed | `loadTrayIcons` guard assertion | `loadTrayIcons` no longer exists (the list is the `tray-icons` feed); the `triggerTrayIcon` guard is kept |
| shellOpenCloseEvents.test.mjs: audio panel surface listens for own close event and stops polling | adapted | Same intent: closed event releases the feed; no timers in the surface |
| quickIcons.test.mjs: bottom bar renders only Explorer taskbar pins | 1 assertion | `listPinnedTaskbarLaunchers` retired; the launcher list is the `taskbar-launchers` feed (`bottom-bar-panels.test.ts`) |
| trayPanelWiring.test.mjs: tray panel contracts and wrappers | 1 assertion | `listSystemTrayIcons()` retired |
| stackBrowserPhase1Safety.test.mjs: auth matrix | 2 entries | `list_pinned_stack_folders` retired (the `stack-pins` feed) |
| taskWindowSnapshotPipeline.test.mjs: two tests | adapted | Producer-driven and last-snapshot-fallback intent kept; the event and the sequenced payload are replaced by `state_feed::notify` and the feed key |
| speechIndicator.test.mjs: late hydration cannot replay recording after a newer status event | 1 test | The hydration revision counter existed because the indicator raced an event listener against a `get_speech_status` pull. Both are gone: the first frame of the `speech-status` feed IS the current state and the store drops any frame whose `(epoch, version)` is not newer (`state-feed-store.test.ts`: stale, duplicate and out-of-order frames; `speech-indicator.test.ts`) |
| speechIndicator.test.mjs: hidden speech-indicator webview ...; indicator tracks only matching recording nonce ...; indicator hydrates the current speech status ... | adapted | `listenSpeechStatus` and `getSpeechStatus()` assertions now name the feed (`stateFeed('speech-status')`, `statusFeed.onSnapshot`, the first-frame replay of `statusFeed.value`), and the retired pull and listener are asserted absent. The indicator capability additionally must hold the three feed commands and not `allow-get-speech-status` |
| speechIndicator.test.mjs: native speech lifecycle owns hidden indicator visibility ... | 1 assertion, adapted | The single `ipc::emit::to_labels(... SPEECH_STATUS_CHANGED ...)` count is replaced by: no status event constant or `to_labels` remains in `speech_runtime.rs`, `emit` applies the indicator visibility then notifies the feed, and `notify_status` has exactly the three call sites (emit, busy notice begin and end) |
| speechContracts.test.mjs: command and event names; managed runtime; planned fallback IPC names | 4 assertions | `get_speech_history`, `get_speech_status` and the `speech:status-changed` event / `speechStatusChanged` constant are retired: now asserted absent from Rust contracts, `commands.ts`, `events.ts` and the handler list (`contracts.rs` is cut at its test module, which still lists retired commands: reported as a production defect) |
| speechModelImportContracts.test.mjs: registered native model commands ...; import/capture admission ... | 2 assertions | `get_speech_model_status` is retired (the `speech-model` feed, Settings only); asserted absent. The admission regex gains the `state.notify_model()` that now follows `reset_unready()` inside the same admission block (intent unchanged: admission ends before picker side effects) |
| topBarMicControl.test.mjs: component uses lifecycle-safe listener ... | 1 assertion, adapted | The `resolvedUnlisten` guard belonged to `listenSpeechStatus`. Same intent for the feed: `disposed` guards a late frame, `stateFeed.start()` is released with the listener on unmount; the retired listener and pull are asserted absent |
| hotkeySystem.test.mjs: startup and successful settings saves ... | 1 assertion | `addShellSettingsChangeListener` / `IPC_EVENTS.settingsChanged` are retired: `followShellSettings` over `stateFeed('settings')`, retired names asserted absent |
| contractsSettings.test.mjs: settings wrapper declares versioned schema ... | 1 key | `SETTINGS_COMMANDS.load` removed (the `settings` feed; `load_shell_settings` stays for the command panel alone) |
| centeredSearchSurface.test.mjs, stackBrowserTerminal.test.mjs | 1 assertion each | `loadShellSettings` in TopBar / Settings is `followShellSettings` / `stateFeed('settings')`; the retired pull is asserted absent |
| commandPanelWiring.test.mjs: command panel surface includes compact list actions ... | 4 assertions | `listQuickCommandHistory` and its 1.1 s poll are gone: the panel follows `stateFeed('quick-command-history')` and reads a fresh list with `readQuickCommandHistory`; retired names asserted absent |
| quickCommands.test.mjs: quick command run request validates id ... | 1 assertion, 1 import | `IPC_COMMANDS.listQuickCommandHistory` retired; the wrapper is `readQuickCommandHistory` over the feed |
| trayPanelRetention.test.mjs, trayPanelWiring.test.mjs | 1 assertion each | The focus-loss close publishes through `tray_panel::emit_tray_panel_closed` (top bar and tray panel) instead of an inline `emit_to`; same ordering and suppression intent |
| speech_streaming_tdt_fallback_contract.rs: start_emit_failure_rolls_back_live_capture_and_wakes_worker_for_model_return; stop_emit_failure_closes_extracted_capture_intake_before_recovery_return | 2 tests | `emit` is infallible now (`notify` is O(1), never fails), so the `if let Err(..) = emit(..)` rollback branches they pinned no longer exist. Judged against the source: stop closes the extracted intake (`first_close(Finish)`) before any later return, start has only the `workers.enter()` error after the capture is installed (shutdown only: the drain closes the intake and drops the capture under the commit gate), and `shutdown_after_commit_closes_capture_intake_before_dropping_capture` stays |
| speech_streaming_tdt_fallback_contract.rs: terminal_reset_emit_rechecks_shutdown_generation_under_lifecycle_gate | retargeted | The body moved to `schedule_terminal_reset_after` (the two wrappers pick the delay); the generation and shutdown re-check under the commit gate is asserted there |
| updater_machine.rs: full_happy_path_with_exact_status_shapes | adapted + 1 test | Downloading, readyToInstall and installing carry `currentVersion`; new `every_rendered_status_carries_the_running_version` pins the self-sufficient status frame |
| tests/speech-theme-e2e/tauri-boundary.mjs | adapted | The boundary serves `subscribe_state` / `ack_state` / `unsubscribe_state` over a `Channel` stand-in for `speech-status`, `speech-model`, `updater` and `settings` instead of the retired events and pulls (manual visible-browser evidence only, not part of `npm test`) |
| commandPanelWiring.test.mjs: command panel surface includes compact list actions ... | 1 assertion | `window.setInterval(` pinned the 1.1 s run-history poll. Inverted to "no interval timer": runs arrive on the `quick-command-history` feed (`state-feed-migration.test.ts` slice 4 asserts no further IPC as fake time advances) |

### terminal.md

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

### transport.md

# Text-test ledger fragment: lane "transport" (Tier 2 item 6: icon protocol and terminal Channel)

Replacement suites: Rust `src-tauri/src/icon_store/*` (store, LRU, protocol, preview, HICON), `process_manager::icon_cache_tests`,
`stack_popup::terminal_stream` and `stack_popup::terminal` unit tests; renderer `tests/terminalChannelTransport.test.mjs`,
`tests/terminalChannelContract.test.mjs` (structured: JSON inventory, generated capability and bindings), `tests/iconUrl.test.mjs`,
`tests/components/taskbar-group-glyph.test.ts` (img error and stale `data:` fallback), and the terminal component suites driven through
`tests/support/terminalHarness.ts` (Channel frames, replay on attach, CLOSED after final output).

| Old test (file: title) | Removed | Replacement / reason |
|---|---|---|
| backendBlockingLockBoundaries: process manager icon extraction is outside cache mutex guard | whole test | `process_manager::icon_cache_tests` (hit is available while a miss extracts; one extraction per executable) and `icon_store::tests::cache_hit_is_available_while_a_miss_extracts`; the helper it pinned (`BoundedStringCache` users) no longer exists |
| backendBlockingLockBoundaries: bounded icon cache helper enforces ttl and lru-like capacity | whole test | `BoundedStringCache` deleted; `icon_store::lru::tests`, `icon_store::tests::{positive_ttl_*, negative_results_*, source_index_is_count_capped_per_namespace, evicted_blob_*}` |
| stackPopupPagingPhase6Responsiveness: icon cache miss resolves shell icon outside the cache mutex | whole test | `icon_store::tests::{cache_hit_is_available_while_a_miss_extracts, concurrent_misses_for_one_key_share_one_extraction}` |
| stackPopupPagingPhase6Responsiveness: stack/search/process icon caches are bounded by ttl and capacity constants | whole test | per-namespace policy and TTLs are asserted by behaviour in `icon_store::tests` (30 min positive, 20 s window / 30 s other negatives) |
| terminalSequenceRetention.test.mjs (5 tests: lossless tracker, range bridging, exceptional numerics, contiguous intervals, fragmentation) | file deleted | `TerminalSequenceTracker` is gone (the Channel is ordered and exactly-once); ordering, overlap and duplicate handling: `terminalChannelTransport.test.mjs` and `terminal_stream::tests::output_is_exactly_once_and_ordered_across_threads_and_sizes` |
| terminalPollingContract.test.mjs (2 tests: poll command wiring, legacy read shape) | file deleted | commands removed; `terminalChannelContract.test.mjs` asserts attach/ack/detach grants and the absence of poll/read structurally |
| stackBrowserTerminal: stack terminal output chunks require sequenced dedupe identity | whole test | `StackTerminalOutputChunk` removed; frame offsets are the identity (`terminalChannelTransport.test.mjs`) |
| stackBrowserTerminal: terminal reader never blocks on an undrained fallback output queue | whole test | `terminal_stream::tests::a_slow_consumer_bounds_memory_and_gets_a_gap_instead_of_blocking_the_reader` |
| stackBrowserTerminal / stackBrowserPhase1Safety / persistentTerminalPanel: read/poll command asserts | asserts re-pointed | attach/ack/detach take the same `StackCommandAuth::TerminalSessionTarget` guard; authorization is also a Rust test (`terminal_attach_authorizes_the_caller_against_the_session_target`) |
| terminal-retention.test.ts (component, 8 tests: poll adapter, push/poll dedupe, exceptional sequence identity, stale poll settlement) | file deleted | mounted behaviour now covered by terminal-panel-lifecycle/status/tabs through the Channel harness: exactly-once, replay on re-attach, gap marker, CLOSED ordering, no polling timers |
| tests/fixtures/terminalRetention*.mjs (baseline scripts for the tracker and poll adapter) | files deleted | they executed the removed `terminalSequenceTracker.ts` / `pollStackTerminal` sources; the historical measurements stay in docs/evidence |
| systemTray.test.mjs, taskbar/gallery/preview wiring tests | edited, not removed | `iconDataUrl` -> `iconUrl`, `data:` fixtures -> icon-protocol URLs; the tray test now also pins that stale `data:` URLs are dropped |
| terminalChannelTransport / terminal component harness (review round) | tests extended, none removed | owner-token stale detach, ack-after-write, throwing handler, bounded closed memory; the backend mock replays the ring and CLOSED for exited sessions like the real registry |

### ui-kit.md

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

<!-- END FRAGMENTS -->

## File classification

<!-- BEGIN GENERATED TABLE -->

_Generated by `npm run docs:ledger`. Do not edit by hand._

Total test files: 275. Total source-text assertions (ratchet metric): 3691.

| Class | Files | Source-text assertions |
|---|---:|---:|
| behaviour | 143 | 0 |
| behaviour-candidate | 105 | 3383 |
| invariant | 25 | 285 |
| obsolete | 1 | 23 |
| structured | 1 | 0 |

| File | Class | Source-text assertions | Test cases | Note |
|---|---|---:|---:|---|
| audioControls.test.mjs | behaviour-candidate | 17 | 3 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| backdropContrast.test.mjs | behaviour | 0 | 6 |  |
| backdropPreference.test.mjs | behaviour | 0 | 4 |  |
| backendBlockingLockBoundaries.test.mjs | invariant | 27 | 4 | Lock/spawn_blocking boundaries; move to clippy await_holding_* plus Rust unit tests (TST-02). |
| backendBlockingLockBoundariesP6.test.mjs | invariant | 40 | 5 | Lock/spawn_blocking boundaries; move to clippy await_holding_* plus Rust unit tests (TST-02). |
| bootstrapWindowsContract.test.mjs | behaviour-candidate | 29 | 1 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| bottomBarCssNoRawColors.test.mjs | behaviour | 0 | 2 |  |
| browserHarness.test.mjs | behaviour | 0 | 3 |  |
| browserHeadlessGuard.test.mjs | behaviour | 0 | 7 |  |
| builtinThemesParity.test.mjs | behaviour | 0 | 3 |  |
| centeredSearchSurface.test.mjs | behaviour-candidate | 72 | 11 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| colorTokenGuard.test.mjs | behaviour | 0 | 10 |  |
| commandPanelCloseButton.test.mjs | behaviour | 0 | 0 |  |
| commandPanelTheme.test.mjs | behaviour-candidate | 8 | 1 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| commandPanelWiring.test.mjs | behaviour-candidate | 180 | 13 | IPC/name wiring; replaced by the generated bindings drift check once src/ipc/bindings.ts lands. |
| completionSounds.test.mjs | behaviour | 0 | 5 |  |
| componentThemeSlots.test.mjs | behaviour | 0 | 20 |  |
| contextMenuNativeDefaults.test.mjs | behaviour | 0 | 2 |  |
| contextMenuOverlayAcceptance.test.mjs | behaviour-candidate | 41 | 11 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| contextMenuPosition.test.mjs | behaviour-candidate | 9 | 7 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| contextMenuSpeechAcceptance.test.mjs | behaviour-candidate | 9 | 5 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| contextMenuVisualRegression.test.mjs | behaviour-candidate | 12 | 7 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| contractsSettings.test.mjs | invariant | 11 | 7 | Safety/ownership/build invariant; keep and convert to structured parsing where possible. |
| customThemeFocusColor.test.mjs | behaviour-candidate | 3 | 3 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| designSystemGuard.test.mjs | behaviour | 0 | 9 |  |
| developerProviders.test.mjs | behaviour | 0 | 4 |  |
| distTestsHygiene.test.mjs | invariant | 4 | 3 | Safety/ownership/build invariant; keep and convert to structured parsing where possible. |
| docsAndLedger.test.mjs | behaviour | 0 | 7 |  |
| duotone.test.mjs | behaviour | 0 | 11 |  |
| explorerTaskbarSuppression.test.mjs | behaviour-candidate | 5 | 1 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| focusIndicatorForcedColors.test.mjs | behaviour | 0 | 5 |  |
| folderDrag.test.mjs | behaviour | 0 | 6 |  |
| frontendUiPolicy.test.mjs | behaviour-candidate | 8 | 4 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| gitFilterNeutralizationContract.test.mjs | behaviour | 0 | 0 |  |
| gitHooksInstaller.test.mjs | behaviour | 0 | 2 |  |
| globalCloseGlyphUniformity.test.mjs | behaviour | 0 | 0 |  |
| gracefulExitRouting.test.mjs | behaviour-candidate | 9 | 5 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| harnessGuards.test.mjs | behaviour | 0 | 3 |  |
| hotkeySystem.test.mjs | behaviour-candidate | 81 | 12 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| iconUrl.test.mjs | behaviour | 0 | 2 |  |
| ipcContracts.test.mjs | structured | 0 | 15 | TypeScript AST, Svelte AST and JSON guards over the generated IPC contract |
| islandFormat.test.mjs | behaviour | 0 | 19 |  |
| islandPanelLayout.test.mjs | behaviour | 0 | 14 |  |
| islandPanelWiring.test.mjs | behaviour | 0 | 10 |  |
| islandPillWash.test.mjs | behaviour | 0 | 3 |  |
| keymap.test.mjs | behaviour | 0 | 7 |  |
| liveE2eHarness.test.mjs | behaviour | 0 | 10 |  |
| loadingSpinnerConceptsPage.test.mjs | obsolete | 23 | 2 | Asserts the content of a design-experiment concept page (public/loading-spinner-concepts.html); remove together with the experiment (BLD-10). |
| media.test.mjs | behaviour | 0 | 21 |  |
| mediaWidgetPreference.test.mjs | behaviour | 0 | 4 |  |
| mediaWidgetRegistry.test.mjs | behaviour | 0 | 3 |  |
| meltMigrationWiring.test.mjs | behaviour-candidate | 80 | 6 | Pins import spelling; component tests assert role/label behaviour. |
| missingSourceGuard.test.mjs | invariant | 1 | 3 | Safety/ownership/build invariant; keep and convert to structured parsing where possible. |
| motionTokens.test.mjs | behaviour | 0 | 10 |  |
| movablePanelWiring.test.mjs | behaviour | 0 | 5 |  |
| nativeLanes.test.mjs | behaviour | 0 | 3 |  |
| networkCardWiring.test.mjs | behaviour | 0 | 9 |  |
| networkDetails.test.mjs | behaviour | 0 | 40 |  |
| newsCustomOutlets.test.mjs | behaviour | 0 | 8 |  |
| newsFormat.test.mjs | behaviour | 0 | 5 |  |
| newsModel.test.mjs | behaviour | 0 | 20 |  |
| newsRank.test.mjs | behaviour | 0 | 29 |  |
| newsView.test.mjs | behaviour | 0 | 11 |  |
| newsWiring.test.mjs | behaviour | 0 | 7 |  |
| notificationCenterWiring.test.mjs | behaviour | 0 | 7 |  |
| overlayDismissalWiring.test.mjs | behaviour-candidate | 42 | 4 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| panelBlurActualSource.test.mjs | behaviour | 0 | 1 |  |
| panelGeometry.test.mjs | behaviour | 0 | 11 |  |
| panelToggleNativeContract.test.mjs | behaviour-candidate | 22 | 5 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| performanceBaselineContract.test.mjs | behaviour-candidate | 126 | 27 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| persistentSurfaceLifecycle.test.mjs | behaviour-candidate | 17 | 3 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| persistentTerminalPanel.test.mjs | behaviour-candidate | 105 | 15 | Terminal panel wiring; terminal-panel-status / terminal-retention component tests cover part of it. |
| popupAnchorAttachment.test.mjs | behaviour-candidate | 22 | 6 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| prepareExampleDists.test.mjs | behaviour | 0 | 2 |  |
| processManagerAccessibility.test.mjs | behaviour-candidate | 10 | 3 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| processManagerCloseButton.test.mjs | behaviour-candidate | 11 | 1 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| processManagerSortAllocation.test.mjs | behaviour | 0 | 7 |  |
| processManagerState.test.mjs | behaviour | 0 | 13 |  |
| processManagerUxState.test.mjs | behaviour | 0 | 12 |  |
| processManagerWiring.test.mjs | behaviour-candidate | 55 | 1 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| quickCommandInputs.test.mjs | behaviour | 0 | 8 |  |
| quickCommands.test.mjs | behaviour-candidate | 71 | 33 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| quickIcons.test.mjs | behaviour-candidate | 33 | 11 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| quickIconsPhase3.test.mjs | behaviour-candidate | 18 | 3 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| quickLaunchReliability.test.mjs | behaviour-candidate | 15 | 5 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| releaseBuildDryRun.test.mjs | behaviour | 0 | 13 |  |
| releaseChecksumsManifest.test.mjs | behaviour | 0 | 12 |  |
| releaseInstallerHooks.test.mjs | behaviour | 0 | 13 |  |
| releaseOverlay.test.mjs | behaviour | 0 | 17 |  |
| releaseSizeReport.test.mjs | behaviour | 0 | 8 |  |
| releaseTauriConfig.test.mjs | behaviour | 0 | 13 |  |
| releaseUpdaterDefaults.test.mjs | behaviour | 0 | 23 |  |
| releaseUpdaterFeed.test.mjs | behaviour | 0 | 14 |  |
| releaseVersionSync.test.mjs | behaviour | 0 | 13 |  |
| releaseWorkflow.test.mjs | behaviour | 0 | 23 |  |
| releaseWorkflowShipReady.test.mjs | behaviour | 0 | 18 |  |
| releaseYamlLite.test.mjs | behaviour | 0 | 5 |  |
| runtimeSmokeHarnessContract.test.mjs | behaviour-candidate | 24 | 5 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| rustSourceHelper.test.mjs | behaviour | 0 | 3 |  |
| rustcBuildScriptWrapper.test.mjs | behaviour-candidate | 2 | 1 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| searchAppCacheRefresh.test.mjs | behaviour-candidate | 3 | 3 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| searchClearButtons.test.mjs | behaviour-candidate | 5 | 2 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| searchContracts.test.mjs | behaviour | 0 | 6 |  |
| searchEngineContracts.test.mjs | behaviour-candidate | 4 | 12 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| searchHighlightRuns.test.mjs | behaviour | 0 | 8 |  |
| searchImplicitSelection.test.mjs | behaviour | 0 | 14 |  |
| searchOverhaulPhase0.test.mjs | behaviour-candidate | 85 | 18 | Phase-named; split by feature into search ranking/state behaviour tests when touched. |
| searchOverhaulPhase6.test.mjs | behaviour-candidate | 1 | 2 | Phase-named; merge into search behaviour tests. |
| searchPanelClipboardRows.test.mjs | behaviour | 0 | 6 |  |
| searchPanelPlacementContract.test.mjs | behaviour-candidate | 9 | 4 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| searchPanelState.test.mjs | behaviour-candidate | 60 | 24 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| searchProvidersTier1.test.mjs | invariant | 6 | 10 | Safety/ownership/build invariant; keep and convert to structured parsing where possible. |
| searchRowKeys.test.mjs | behaviour | 0 | 5 |  |
| searchSelectionIpcSlim.test.mjs | behaviour | 0 | 2 |  |
| searchSettings.test.mjs | behaviour | 0 | 11 |  |
| searchStaleResults.test.mjs | behaviour | 0 | 4 |  |
| searchStateStorage.test.mjs | behaviour | 0 | 11 |  |
| searchTypingFreezePhase1.test.mjs | behaviour-candidate | 5 | 4 | Phase-named; the controller behaviour is already covered by compiled searchUxState tests. |
| searchUxState.test.mjs | behaviour | 0 | 25 |  |
| secondaryBarsWiring.test.mjs | behaviour | 0 | 5 |  |
| securityBuildConfig.test.mjs | behaviour | 0 | 13 |  |
| settingsPanelWiring.test.mjs | behaviour-candidate | 32 | 6 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| settingsPowerActionsPhase5.test.mjs | behaviour-candidate | 21 | 3 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| settingsRegistry.test.mjs | behaviour | 0 | 10 |  |
| settingsSecretGuardAcceptance.test.mjs | behaviour | 0 | 1 |  |
| shellBarResize.test.mjs | behaviour-candidate | 24 | 8 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| shellOpenCloseEvents.test.mjs | behaviour-candidate | 22 | 5 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| shellPopupLayoutScrollPhase1.test.mjs | behaviour-candidate | 28 | 4 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| shellPreferences.test.mjs | behaviour-candidate | 2 | 22 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| snipSelection.test.mjs | behaviour | 0 | 4 |  |
| snippingCapabilities.test.mjs | behaviour | 0 | 2 |  |
| snippingDeviceEventFilterContract.test.mjs | behaviour-candidate | 10 | 2 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| snippingEscapeOverlayNative.test.mjs | behaviour | 0 | 1 |  |
| snippingNativeJourney.test.mjs | behaviour | 0 | 1 |  |
| snippingProductContracts.test.mjs | behaviour | 0 | 5 |  |
| snippingStackVisibility.test.mjs | behaviour-candidate | 6 | 2 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| sourceExtract.test.mjs | behaviour | 0 | 6 |  |
| speechContracts.test.mjs | behaviour-candidate | 31 | 6 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| speechHistoryPanelUi.test.mjs | behaviour-candidate | 17 | 3 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| speechHotkeyPasteTarget.test.mjs | behaviour-candidate | 57 | 15 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| speechIndicator.test.mjs | behaviour-candidate | 111 | 21 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| speechIndicatorMeter.test.mjs | behaviour | 0 | 4 |  |
| speechModelDownloadSync.test.mjs | behaviour | 0 | 2 |  |
| speechModelImportContracts.test.mjs | behaviour-candidate | 51 | 6 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| stackBasicTextEditorUi.test.mjs | behaviour-candidate | 118 | 27 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| stackBasicTextFileContract.test.mjs | behaviour-candidate | 26 | 2 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| stackBrowserCloseButton.test.mjs | behaviour | 0 | 0 |  |
| stackBrowserContextActions.test.mjs | behaviour | 0 | 8 |  |
| stackBrowserGitStatus.test.mjs | behaviour-candidate | 30 | 3 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| stackBrowserMarginSelection.test.mjs | behaviour-candidate | 3 | 3 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| stackBrowserPathAutocomplete.test.mjs | behaviour-candidate | 15 | 8 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| stackBrowserPhase1Safety.test.mjs | invariant | 27 | 9 | Safety/ownership/build invariant; keep and convert to structured parsing where possible. |
| stackBrowserTerminal.test.mjs | behaviour-candidate | 166 | 17 | Terminal wiring; covered progressively by terminal component tests. |
| stackBrowserToolbarIcons.test.mjs | behaviour-candidate | 29 | 8 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| stackBrowserTopBarPinFlow.test.mjs | behaviour | 0 | 1 |  |
| stackBundleGraph.test.mjs | behaviour | 0 | 5 |  |
| stackConfirmDialogKeyboard.test.mjs | behaviour-candidate | 10 | 1 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| stackExternalRefreshContract.test.mjs | behaviour-candidate | 15 | 3 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| stackFileOperationProgress.test.mjs | behaviour-candidate | 37 | 7 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| stackGitIgnoreBackend.test.mjs | behaviour-candidate | 9 | 3 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| stackGitIgnoreUi.test.mjs | behaviour-candidate | 13 | 4 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| stackGitPanelRedContract.test.mjs | behaviour-candidate | 107 | 30 | Largest single file; panel behaviour belongs in component tests (stack-git-*.test.ts). |
| stackMarkdownPreview.test.mjs | behaviour-candidate | 18 | 5 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| stackOpenWithAsyncBoundary.test.mjs | invariant | 37 | 7 | Safety/ownership/build invariant; keep and convert to structured parsing where possible. |
| stackPopupContextMenu.test.mjs | behaviour-candidate | 24 | 6 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| stackPopupDiagnosticsWiring.test.mjs | invariant | 9 | 1 | Safety/ownership/build invariant; keep and convert to structured parsing where possible. |
| stackPopupGitStatus.test.mjs | behaviour-candidate | 175 | 19 | Rust git status contract; replace with Rust unit tests over porcelain fixtures. |
| stackPopupMarqueeWiring.test.mjs | behaviour-candidate | 11 | 3 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| stackPopupNativeDrag.test.mjs | behaviour-candidate | 37 | 7 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| stackPopupNewTextFileFlow.test.mjs | behaviour | 0 | 1 |  |
| stackPopupPagingPhase1Wiring.test.mjs | behaviour-candidate | 5 | 2 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| stackPopupPagingPhase2Wiring.test.mjs | behaviour-candidate | 8 | 3 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| stackPopupPagingPhase3Wiring.test.mjs | behaviour-candidate | 6 | 3 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| stackPopupPagingPhase4Wiring.test.mjs | behaviour-candidate | 3 | 1 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| stackPopupPagingPhase5Wiring.test.mjs | behaviour-candidate | 9 | 3 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| stackPopupPagingPhase6Responsiveness.test.mjs | behaviour-candidate | 8 | 4 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| stackPopupState.test.mjs | behaviour | 0 | 39 |  |
| stackPopupViewModel.test.mjs | behaviour | 0 | 13 |  |
| stackTextEditorAdmission.test.mjs | behaviour | 0 | 5 |  |
| stackTextEditorFingerprint.test.mjs | behaviour | 0 | 1 |  |
| stackTextEditorFoldControlsA11y.test.mjs | behaviour-candidate | 16 | 2 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| stackTextEditorHarness.test.mjs | behaviour | 0 | 8 |  |
| stackTextEditorJsonFolding.test.mjs | behaviour | 0 | 3 |  |
| stackTextEditorP02RunnerContract.test.mjs | behaviour-candidate | 8 | 6 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| stackTextEditorProjection.test.mjs | behaviour-candidate | 1 | 9 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| stackTextEditorProtocol.test.mjs | behaviour | 0 | 10 |  |
| stackTextEditorResults.test.mjs | behaviour | 0 | 5 |  |
| stackTextEditorXmlStructure.test.mjs | behaviour | 0 | 3 |  |
| stackTextEditorXmlTagEditing.test.mjs | behaviour-candidate | 5 | 5 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| surfaceCodeSplitting.test.mjs | behaviour-candidate | 8 | 2 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| surfaceVisualsSeam.test.mjs | behaviour | 0 | 2 |  |
| svelteRunesGuard.test.mjs | behaviour | 0 | 2 |  |
| systemInfoContract.test.mjs | behaviour-candidate | 19 | 6 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| systemStatus.test.mjs | behaviour | 0 | 9 |  |
| systemTray.test.mjs | behaviour | 0 | 6 |  |
| taskGalleryLayout.test.mjs | behaviour | 0 | 4 |  |
| taskGalleryNativeRuntimeContract.test.mjs | behaviour-candidate | 38 | 7 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| taskPreviewBaseline.test.mjs | behaviour-candidate | 3 | 2 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| taskPreviewRetention.test.mjs | behaviour-candidate | 32 | 5 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| taskPreviewTextPolish.test.mjs | behaviour-candidate | 21 | 4 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| taskWindowSnapshotPipeline.test.mjs | behaviour-candidate | 38 | 5 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| taskbarAttentionModel.test.mjs | behaviour-candidate | 74 | 9 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| taskbarGalleryCloseContract.test.mjs | behaviour-candidate | 22 | 5 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| taskbarGalleryContract.test.mjs | behaviour-candidate | 80 | 14 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| taskbarGalleryUxState.test.mjs | behaviour | 0 | 3 |  |
| taskbarGesturePermissions.test.mjs | behaviour | 0 | 1 |  |
| taskbarGroupDisplayMode.test.mjs | behaviour | 0 | 12 |  |
| taskbarGroupMenuContract.test.mjs | behaviour-candidate | 16 | 3 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| taskbarGroups.test.mjs | behaviour | 0 | 30 |  |
| taskbarLauncherReliability.test.mjs | behaviour-candidate | 49 | 12 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| taskbarLauncherReorder.test.mjs | behaviour | 0 | 3 |  |
| taskbarPreviewContract.test.mjs | behaviour-candidate | 42 | 9 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| taskbarRuntimeDiagnostics.test.mjs | behaviour | 0 | 3 |  |
| taskbarSmokeScript.test.mjs | invariant | 30 | 2 | Smoke-script argument/consent gating; keep, convert to parsing the script params. |
| taskbarTilePointer.test.mjs | behaviour | 0 | 8 |  |
| taskbarUxState.test.mjs | behaviour-candidate | 21 | 6 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| taskbarWindows.test.mjs | behaviour-candidate | 9 | 4 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| terminalActions.test.mjs | behaviour-candidate | 25 | 5 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| terminalAutocomplete.test.mjs | behaviour | 0 | 15 |  |
| terminalChannelContract.test.mjs | behaviour | 0 | 3 |  |
| terminalChannelTransport.test.mjs | behaviour | 0 | 20 |  |
| terminalKeybindings.test.mjs | behaviour | 0 | 36 |  |
| terminalPaneNavigation.test.mjs | behaviour | 0 | 8 |  |
| terminalPromptGap.test.mjs | behaviour | 0 | 0 |  |
| terminalQuickSelect.test.mjs | behaviour-candidate | 15 | 2 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| terminalRegistryRetention.test.mjs | behaviour | 0 | 1 |  |
| terminalScreenReaderCss.test.mjs | behaviour | 0 | 2 |  |
| terminalShellIntegration.test.mjs | behaviour-candidate | 18 | 2 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| terminalTabTitle.test.mjs | behaviour | 0 | 6 |  |
| terminalTheme.test.mjs | behaviour-candidate | 2 | 11 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| terminalWorkbenchState.test.mjs | behaviour | 0 | 4 |  |
| textAssertionRatchet.test.mjs | behaviour | 0 | 4 |  |
| themeContrastGate.test.mjs | behaviour-candidate | 2 | 8 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| themePalette.test.mjs | behaviour | 0 | 15 |  |
| themePaletteFreshness.test.mjs | behaviour | 0 | 4 |  |
| themePersistence.test.mjs | behaviour | 0 | 20 |  |
| themePreview.test.mjs | behaviour | 0 | 19 |  |
| themePreviewFlash.test.mjs | behaviour | 0 | 13 |  |
| themeRegistry.test.mjs | invariant | 3 | 5 | Safety/ownership/build invariant; keep and convert to structured parsing where possible. |
| themeTerminalBoundary.test.mjs | invariant | 2 | 1 | Safety/ownership/build invariant; keep and convert to structured parsing where possible. |
| themeTokenUsage.test.mjs | behaviour | 0 | 4 |  |
| tier0AppbarFullscreenLockScope.test.mjs | invariant | 11 | 7 | Safety/ownership/build invariant; keep and convert to structured parsing where possible. |
| tier0ConsoleWindowFlags.test.mjs | invariant | 6 | 4 | Safety/ownership/build invariant; keep and convert to structured parsing where possible. |
| tier0EverythingSdkLoading.test.mjs | invariant | 9 | 4 | Safety/ownership/build invariant; keep and convert to structured parsing where possible. |
| tier0GalleryPreviewCloseRow.test.mjs | invariant | 3 | 1 | Safety/ownership/build invariant; keep and convert to structured parsing where possible. |
| tier0GitHardeningContract.test.mjs | invariant | 7 | 4 | Safety/ownership/build invariant; keep and convert to structured parsing where possible. |
| tier0TaskCloseRequestOnly.test.mjs | invariant | 10 | 5 | Safety/ownership/build invariant; keep and convert to structured parsing where possible. |
| tier0TaskbarCrashSafety.test.mjs | invariant | 11 | 8 | Safety/ownership/build invariant; keep and convert to structured parsing where possible. |
| tier0WindowsSubsystem.test.mjs | invariant | 1 | 1 | Safety/ownership/build invariant; keep and convert to structured parsing where possible. |
| tier1BuildHygiene.test.mjs | invariant | 9 | 6 | Safety/ownership/build invariant; keep and convert to structured parsing where possible. |
| tier1BuildHygieneIndex.test.mjs | behaviour | 0 | 2 |  |
| topBarCalendar.test.mjs | behaviour-candidate | 30 | 14 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| topBarControlReorder.test.mjs | behaviour | 0 | 10 |  |
| topBarFolderReorder.test.mjs | behaviour | 0 | 4 |  |
| topBarMicControl.test.mjs | behaviour-candidate | 27 | 20 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| topBarPins.test.mjs | behaviour | 0 | 5 |  |
| topBarTimeoutHygiene.test.mjs | invariant | 1 | 1 | Safety/ownership/build invariant; keep and convert to structured parsing where possible. |
| topBarWidgetsPreference.test.mjs | behaviour | 0 | 6 |  |
| topBarWidgetsRegistry.test.mjs | behaviour | 0 | 3 |  |
| trayPanelRetention.test.mjs | behaviour-candidate | 29 | 5 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| trayPanelWiring.test.mjs | behaviour-candidate | 39 | 4 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| uiState.test.mjs | behaviour | 0 | 32 |  |
| validationRunner.test.mjs | behaviour | 0 | 4 | Runner behaviour with injected spawn. |
| virtualDesktopWiring.test.mjs | behaviour | 0 | 4 |  |
| viteWatcherContract.test.mjs | behaviour | 0 | 5 |  |
| volumeProbeSuspensionActualSource.test.mjs | behaviour | 0 | 1 |  |
| vscodeFolderOpenPhase4.test.mjs | behaviour-candidate | 13 | 4 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |
| weatherMetrics.test.mjs | behaviour | 0 | 21 |  |
| weatherModel.test.mjs | behaviour | 0 | 38 |  |
| weatherUiState.test.mjs | behaviour | 0 | 3 |  |
| weatherWiring.test.mjs | behaviour | 0 | 7 |  |
| weeklyHealthGuards.test.mjs | invariant | 5 | 3 | Safety/ownership/build invariant; keep and convert to structured parsing where possible. |
| windowsCiWorkflow.test.mjs | invariant | 12 | 6 | CI workflow shape (triggers, required gates). |
| windowsExecutableManifest.test.mjs | invariant | 3 | 1 | Safety/ownership/build invariant; keep and convert to structured parsing where possible. |
| windowsKeyOverride.test.mjs | behaviour-candidate | 79 | 18 | Source-text wiring assertions; replace with a behaviour/component/Rust unit test before deleting. |

<!-- END GENERATED TABLE -->
