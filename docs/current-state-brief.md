# JasonShell current-state brief

Status: current onboarding brief. Read this after `AGENTS.md` for every JasonShell task.

## Product and runtime boundary

JasonShell is a Windows shell prototype built with Tauri 2, Svelte 5, TypeScript, Rust, and Win32. It behaves like a native shell layer, not a normal app window.

Live runtime target is Windows on the primary monitor. The top and bottom bars reserve AppBar work area on that monitor. Multi-monitor behavior is planned material unless current source and tests prove otherwise.

Frontend code lives under `src/`. Native/Tauri/Win32 code lives under `src-tauri/src/`. Tests live under `tests/` for Node contract tests and under Rust modules for Rust tests. Bootstrap and smoke scripts live under `scripts/`.

## Active product truth

Use `README.md` for the user-facing product truth and exact setup/validation command list. Use source and tests as final authority for runtime behavior. Prose docs guide search and intent, but source/tests win when they conflict.

Current shipped surfaces include top and bottom bars, Quick Launch, task tiles and previews, Stack Browser, persistent terminal panel, Quick Commands, search panel, process manager, audio, calendar, settings, and tray surfaces.

Reserved or planning-only behavior:

- workspace restoration is reserved and not implemented
- workspace startup commands are not executed automatically
- automation forwarding accepts read-only and UI-navigation verbs; a fixed set of mutating verbs also needs the Settings-only `automation.allowMutations` switch (default off), and workspace/destructive verbs are always rejected (single instance per session and user; see `master_spec.md` "Automation, CLI, custom hotkeys and voice control")
- multi-monitor support is planning-only unless source/tests prove a narrower change

Tier 3 runtime facts (details in `master_spec.md`; live smoke pending and consent-gated):

- three windows (two bars, search) are created at startup; the other eighteen are lazy with a readiness-gated first open, nothing is prewarmed, and fourteen stateless surfaces (now including `process-manager`, vetoed while its telemetry runs) are torn down after 10 minutes hidden; hidden windows go WebView2-invisible after 2 s and LOW-memory after 60 s, restored before every open (`lazy_windows.rs`)
- the speech model loads on first use and unloads at the end of every dictation/voice-command session (60 s idle fallback); status `unloaded` means installed but not loaded
- search has `Ctrl+K` result actions, memory-only opt-in clipboard history, window snap, declarative plugins (`docs/search-plugins.md`), and Rust-owned usage and panel-size state
- shared state reaches renderers through the state feed (12 topics: `settings`, `ui-state`, `stack-pins`, `taskbar-windows`, `taskbar-launchers`, `audio`, `tray-icons`, `quick-command-history`, `speech-status`, `speech-history`, `speech-model`, `updater`); the matching events and pull commands are gone. Process list, System Info, terminal output, quick-command output and search progress deliberately stay on their own paths (reasons in `master_spec.md`). Never save from a frame reaction unless the value truly differs
- ten panels play a <=140 ms exit before native hides them (dismissal takes logical effect at the request; native hide after ack or 180 ms) and may sit on a system backdrop (`appearance.backdrop` auto|on|off; Windows 11 22H2+ automatic, Windows 10 only with `on`, experimental)
- installer, updater and release pipeline exist but builds are unsigned by default (`docs/release.md`)

Screen snipping is a current scoped surface with a pending native journey. It uses the existing primary-monitor AppBar shell scope, freezes all enumerated monitors for the capture, and does not change AppBar ownership. The native capture flow includes exact top-bar/overlay/preview instance authorization, binary image per monitor, first-monitor selection binding, truthful clipboard outcomes, a non-activating Copy/Save/Dismiss preview, and a path-free native picker save path. It has no annotations, spanning mode, autosave, history, upload, or renderer-controlled paths/handles. Legacy `Alt+S` bindings remain unchanged and disable the new fifth snipping binding until the conflict is repaired.

Global shortcuts expose eight standard actions plus up to 16 user-set custom bindings (native ids 101-116, same transaction, conflict-checked against the standard eight): Search `Ctrl+Space`, Terminal `Alt+Backquote`, Stack Browser `Alt+1`, Speech transcription `Ctrl+D`, Screen snipping `Alt+S`, Process Manager `Alt+P`, Settings `Alt+O`, and Quick Commands `Alt+Q`. Process Manager, Settings, and Quick Commands hotkeys toggle the same surfaces as their launchers; reopening Process Manager selects Processes, while explicit PID requests still show/focus. Settings stays mounted so theme drafts survive hiding. **Reset** stages all eight defaults, **Save** applies them together, and **Cancel** restores committed bindings; unrelated controls cannot save the shortcut draft. All five shortcut commands are Settings-only, require the exact registered visible/focused Settings instance, preserve Process Manager permissions, and redirect acknowledged capture events without executing actions. Native capture expires after 2 seconds with a 100 ms wake; frontend renewal is 500 ms. Live Windows delivery remains uncertified and consent-gated.

On upgrade, omitted new fields infer their defaults. If an inferred chord conflicts (including an existing `Alt+Q` owner), the existing owner stays active and the newcomer stays inactive with repair guidance. Omitted fields remain omitted through unrelated writes and restart until a successful strict eight-field Save. Strict Save restores the exact prior verified native registration snapshot on persistence failure and reports partial rollback truthfully. Scoped historical evidence remains in `docs/evidence/seven-hotkeys-evidence.md` and `docs/evidence/quick-command-hotkey-evidence.md`; those snapshots are not current aggregate results.

## Safety constraints

- Preserve unrelated dirty worktree changes.
- Keep Windows shell mutations behind explicit validation. Live Tauri smoke can reserve AppBars, alter work area, hide Explorer taskbars, or install hooks, so get human consent before live shell smoke.
- Treat process termination, shell hooks, AppBar work-area changes, persistence, startup commands, and automation forwarding as safety-sensitive.
- Do not turn planned persistence, restoration, startup execution, automation forwarding, or multi-monitor behavior into claimed current behavior through docs alone.
- Do not use changelog or legacy plans as current truth without confirming against source/tests.

## Settings graceful-exit lookup

- User-facing contract: [`README.md#settings-only-graceful-exit`](../README.md#settings-only-graceful-exit).
- Architecture and lifecycle contract: [`master_spec.md#settings-only-graceful-exit`](../master_spec.md#settings-only-graceful-exit).
- Consent-gated acceptance checklist: [`smoke-test-windows.md#settings-graceful-exit-acceptance-pending--not-run`](smoke-test-windows.md#settings-graceful-exit-acceptance-pending--not-run). It remains pending/not run; live Tauri, process, and AppBar smoke requires explicit human consent.

## Validation basics

Package scripts are the command source of truth: `npm run test:node`, `npm run check`, `npm run build`, `npm run cargo:test`, `npm run cargo:check`, `npm run smoke:runtime`, `npm run smoke:fullscreen`, and `npm run validate`.

For docs-only changes, run focused docs tests and link/size checks. Do not claim runtime validation from docs tests.

## Feature lookup map

Use this map to find code, tests, and docs. Then inspect nearby files, not the whole repo.

| Feature or concern | Frontend | Backend/native | Tests | Docs |
|---|---|---|---|---|
| Top bar | `src/components/TopBar.svelte`, `src/lib/topBarPins.ts`, `src/features/top-bar/` | `src-tauri/src/shell_windows.rs`, `appbar.rs` | `tests/topBar*.test.mjs`, bootstrap/AppBar tests | `master_spec.md`, `README.md` |
| Bottom bar, taskbar, previews | `src/lib/taskbar*.ts`, preview/gallery surfaces | `src-tauri/src/task_windows/`, `task_preview.rs`, `task_gallery.rs`, `taskbar_menu.rs`, `launchers.rs` | `tests/taskbar*.test.mjs`, `tests/bottomBarPreviewRequestId.test.mjs` | `master_spec.md`, performance plans when relevant |
| Stack Browser and editor | `src/lib/stack*.ts`, `src/components/Stack*.svelte` | `src-tauri/src/stack_popup/`, `stack_popup.rs` | `tests/stack*.test.mjs` | `docs/stack-*`, `master_spec.md` |
| Terminal panel | `src/lib/terminalPanel.ts`, `persistentTerminal.ts`, terminal components | `src-tauri/src/terminal_panel.rs` | `tests/terminal*.test.mjs`, Stack terminal tests | `docs/terminal-panel-prewarm-idle-policy.md`, `master_spec.md` |
| Quick Commands and command panel | `src/lib/quickCommands.ts`, `commandPanel.ts` | `src-tauri/src/quick_commands.rs`, `command_panel.rs` | command and quick-command tests | named remediation plans if relevant |
| Search | `src/lib/search*.ts`, `SearchPanelSurface.svelte` | `src-tauri/src/search/`, `search_sources/`, `search_panel.rs` | `tests/*search*.test.mjs`, search source tests | `docs/search-functionality-*`, `master_spec.md` |
| Process manager and System Info | `src/lib/processManager*.ts`, `src/lib/systemInfo*.ts`, `ProcessManagerSurface.svelte`, `SystemInfoView.svelte` | `src-tauri/src/process_manager.rs`, `process_manager/{system_info,native_runtime,windows_telemetry,probe_executor,volume_probe}.rs` | process manager tests; focused component/native/ACL acceptance suites | `README.md`, `master_spec.md`, `docs/smoke-test-windows.md` |
| Settings panel (frame, search, pages) | `SettingsPanelSurface.svelte`, `src/features/settings/{settingsPages,settingsRegistry,settingsInlineControls,keymap}.ts`, `frame/`, `pages/`, `pages-ui/`, `shortcuts/`, `appearance/` | `src-tauri/src/settings_panel.rs`, `shell_windows.rs` | `tests/components/settings-frame.test.ts`, `settings-page-*.test.ts`, `tests/settingsRegistry.test.mjs`, `tests/keymap.test.mjs`, `tests/browser/settings-overhaul/` | `master_spec.md` "Settings panel", `README.md`, `docs/plans/settings-overhaul-hybrid-outline.md` |
| Workspaces (reserved) | `src/lib/workspaces.ts` | `src-tauri/src/workspaces.rs`; `automation.rs` now only parses the CLI and refuses workspace verbs (the older provider/automation layer was removed) | Rust tests in `workspaces.rs`, `automation.rs` | `README.md`, `master_spec.md` |
| CLI verbs, custom hotkeys, voice | `src/features/settings/{Automation,Hotkeys}Section.svelte`, `CustomHotkeysEditor.svelte` | `src-tauri/src/shell_action.rs`, `shell_executor.rs`, `custom_hotkeys.rs`, `voice_command.rs`, `shell_lifecycle/forward.rs` | `src-tauri/src/*_tier3_tests.rs` | `README.md`, `master_spec.md` |
| Closing motion, backdrops | `src/ui/panelMotion.ts`, `src/lib/backdrop*.ts`, `AppearanceSection.svelte` | `src-tauri/src/surface_hide/`, `backdrop/` | `src-tauri/tests/{surface_hide_policy,backdrop_policy}.rs`, `surface_hide/glue_tests.rs` | `master_spec.md` |
| Lazy windows, state feed | `src/lib/stateFeed.svelte.ts` | `src-tauri/src/lazy_windows.rs`, `lazy_windows/policy.rs`, `state_feed/` | `lazy_windows/glue_tests.rs`, `src-tauri/tests/state_feed_*.rs` | `master_spec.md`, `docs/performance/2026-11-24-tier3-windows.md` |
| Search actions, clipboard, snap, plugins | `SearchPanelSurface.svelte`, `src/features/settings/SearchSection.svelte` | `search/actions.rs`, `clipboard_history.rs`, `clipboard_listener.rs`, `window_snap.rs`, `search_plugins.rs` | `*_tier3*_tests.rs` | `docs/search-plugins.md`, `master_spec.md` |
| Release, installer, updater | `src/features/settings/UpdatesSection.svelte` | `scripts/release/`, `.github/workflows/release.yml`, `src-tauri/windows/installer-hooks.nsh`, `updater*.rs`, `installer_exit.rs` | `tests/release*.test.mjs`, `src-tauri/tests/{updater_machine,updater_acl,installer_exit_request}.rs` | `docs/release.md`, `README.md` |
| Audio, calendar, settings, tray | matching `src/lib` and surface files | matching `src-tauri/src` modules | matching `tests/*` files | `master_spec.md`, focused docs when present |
| Screen snipping | `src/lib/snipping.ts`, `src/lib/shellSurface.ts`, `src/lib/surfaceLoader.ts`, `src/lib/topBarControls.ts`, `Snip*Surface.svelte` | `src-tauri/src/snipping/`, `settings.rs`, `windows_key_hook.rs`, scoped capabilities | snipping component/Node/Rust suites and `docs/evidence/snipping-product-handoff.md` | `README.md`, `master_spec.md` |
| Bootstrap, smoke, validation policy | none unless UI affected | `scripts/`, Tauri config, Rust test modules | `tests/bootstrapWindowsContract.test.mjs`, docs-policy tests | `README.md`, `CHANGELOG_POLICY.md`, this brief |

### Stack Browser Git status refresh contract

Git status is keyed by a verified current-repository identity snapshot, not lexical folder ancestry. `get_stack_git_context({ path })` returns `{ repositoryRoot, gitDir, canonicalPath } | null`; context is validated before destination badges are displayed. Same-repository subfolder navigation reuses the lightweight summary and starts no new summary or enrichment scan. `get_stack_git_summary({ path })` returns a `StackGitStatus`-compatible summary for branch, porcelain counts, and badge paths without line statistics, untracked-content enrichment, remote URL, or ahead/behind data. `get_stack_git_metadata({ path })` separately returns repository identity, remote URL, and ahead/behind values. The full `get_stack_git_status` workbench contract remains unchanged.

Explicit Refresh and successful local Git mutations, including editor saves, invalidate the snapshot. A locally successful commit still invalidates it when a follow-up push fails. Stale generations/revisions are rejected; failed summary or metadata refreshes retain the last good snapshot, while failed context resolution retires repository identity. There is no polling or persistence added for this contract.

While Stack Browser is visible, including unfocused, native Windows directory notifications automatically refresh external changes. Repository watches cover the canonical worktree recursively plus the actual Git directory and common metadata directory (up to three roots), including changes outside the shown subfolder; non-repository watches cover the current folder. Events are debounced, coalesced, and processed single-flight with one dirty follow-up. Rows and Git summary update without remounting or overwriting an unsaved editor draft, and preserve viewport, search, selection, and focus.

Hide, close, unmount, and destruction stop watching; reopening catches up with a new subscription. Watch tokens and context/generation/revision/lifecycle guards reject stale events and results. Watch failures provide a path-free diagnostic and manual Refresh fallback while preserving the last good snapshot where available. The implementation uses `ReadDirectoryChangesW`, not Git interval polling, and adds no dependency or persistence; linked/junction metadata roots are canonicalized and unrelated junction subtrees are not traversed.

### Process Manager System Info current contract

The existing Process Manager surface has only **Processes** and **System Info** tabs; it adds no launcher, icon, or window and opens on Processes. Tab transitions preserve the process filter, sort, expanded groups, and viewport. System Info renders Overview, Storage, Sensors, Network, and Hardware. Whole-machine readings do not follow the process filter, and network traffic remains per-adapter rather than an invented total.

System Info IPC is a versioned cache read. Native collection runs only while the registered Process Manager is visible and focused on the current generation/tab revision: live every 2 seconds, storage every 15 seconds, inventory every 60 seconds. Stale generations, revisions, hidden/unfocused contexts, and stale snapshot revisions are rejected. Storage uses selected-root helper probes with a 1,500 ms deadline and bounded root/concurrency/output limits; probe slots remain occupied until a child is killed and waited/reaped, including when Windows cannot reap it.

Close events carry the retired context (`{ context: retiredContext }`); renderer monotonic guards reject a stale generation-1 close after a generation-2 open. The storage UI label is **Caller-visible capacity (quota-aware)**, not physical or volume capacity.

Known truthful limits: CPU is unavailable for multiple processor groups or more than 64 logical processors; GPU is busiest physical engine, not adapter-total; dedicated VRAM excludes UMA shared memory. Sensors are unavailable as `provider_not_verified` without a verified already-running provider; JasonShell does not install, elevate, or launch one. Hardware collection is allowlisted and excludes serial/MAC/UUID/key data. There are no battery/history/chart/action features.

Reproduce the production-mounted mocked-IPC journey with `pwsh -NoProfile -File tests/browser/system-info/run-visible.ps1 -WmuxProcessId <current wmux PID>`. It covers fixture navigation/modality and trusted CDP observation, not native hardware/HWND runtime or live shell behavior. Use `npm run validate` for current automated results: all six independent stages run, even after failure, with a nonzero aggregate exit if any fail. Dated audit/remediation evidence and consent-gated native acceptance are indexed in `docs/README.md`.
