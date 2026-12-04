# Windows Live Smoke Test Checklist

Status: current live-smoke checklist for JasonShell tray/command plus Stack Browser Phase 1 safety validation. Stack Browser Phase 1 smoke is pending unless a maintainer records live Windows evidence; static tests do not replace these checks. Plan 13 dry-run harness and contract gates pass; consent-gated live checks remain blocked/unimplemented.

Use this after the static validation gates pass. These checks require a Windows desktop session, WebView2, and `npm run tauri dev`; they are not replaced by Node or Rust unit tests. The safe default runtime-smoke contract is `npm run smoke:runtime` as a dry run: it must not launch JasonShell or mutate desktop/process state without explicit consent, and it writes timestamped artifacts under `test-results/runtime-smoke/<timestamp>/`.

## Runtime Smoke Contract

- `npm run smoke:runtime` is the intended non-destructive entry point. Default mode is dry run and may record planned checks/artifacts only.
- Runtime smoke artifacts live under ignored `test-results/runtime-smoke/<timestamp>/` and should include command, environment summary without secrets, consent flags, skipped checks, notes, and per-check status.
- Status vocabulary: `automated` means the harness directly observed the check; `manual` means a human recorded evidence; `blocked` means not run or skipped because prerequisites/consent/environment were missing.
- Before any live action that can reserve AppBars, hide/restore the Explorer taskbar, alter the Windows work area, install global hooks, or terminate processes, obtain explicit human consent for that action class. Consent for one class does not imply consent for UAC/admin or process termination.
- Do not claim automated assistive-technology support. NVDA, JAWS, DPI/scaling, and multi-monitor evidence is manual-only and must identify tester/tool, display setup, and observed result.
- Official Node test entry is `npm run test:node`; it cleans repo-local `dist-tests`, rebuilds `tsconfig.test.json`, then runs `node --test tests/*.test.mjs`. Direct `node --test ...` is unsafe unless `dist-tests` is known fresh because stale compiled helpers can mask source changes.

## Settings Graceful Exit Acceptance (Pending / Not Run)

This is a consent-gated acceptance checklist for the Settings-only graceful-exit implementation. It is not a product-complete claim. Do not launch live Tauri, terminate processes, reserve or restore AppBars, or run this section without explicit human consent for each applicable action class.

### Cancel and unsaved-work paths

- With the Exit confirmation focused, press **Escape**, then use **Cancel**. Verify focus returns to **Exit JasonShell** and there are zero writes, hides, cleanup calls, or final-exit admissions.
- Leave unsaved Stack, theme, or shortcut work in place. Verify the confirmation warns that unsaved work will be lost, while Escape/Cancel remain benign. Existing save/edit controls remain unchanged; no draft handshake or recovery screen appears.
- Verify opening the confirmation does not save, discard, hide Settings, start cleanup, or admit final exit. Escape/Cancel return benignly. Confirm sends one path-free request and displays **Exiting JasonShell**; after acceptance, no renderer reply is required.

### Accepted exit

- After acceptance, verify the native JasonShell process exits within three seconds, independently of Tauri or cleanup completion. An independent control app must remain alive.
- Verify JasonShell-owned Quick Command job trees when possible. If verification fails, exit must still proceed; kernel kill-on-close is only a fallback, not proof of verified draining.
- Verify AppBar and Explorer work is best effort and early, never a blocker for exit. No OS shutdown/restart/power action is sent.
- Send duplicate exit IPC requests and verify they do not reset the deadline or create a second exit path. Do not test retry or postaccept recovery UI: none exists.

### Evidence boundary and current status

- Automated browser and coordinator tests are partial evidence only; they do **not** certify real HWND/process reaping or desktop restoration. Do not claim validation pass or target support until the relevant evidence exists. No postaccept failure state is expected or retained.
- **Not run:** live Tauri/Windows shell smoke, installed-app process termination/reaping, and live AppBar/Explorer behavior. These require explicit human consent and remain acceptance gaps.

## Preflight

- Confirm `npm run check`, `npm run build`, `npm run test:node`, `npm run cargo:test`, and `npm run cargo:check` pass or record the exact failure.
- Run default `npm run smoke:runtime` only as dry run unless the implemented script contract and consent gates are present; record artifact path and status as automated/manual/blocked, not as live pass evidence.
### Manual Live Session

Continue only after explicit maintainer consent for each applicable action class. Dry-run evidence is not live evidence.

- Start JasonShell with `npm run tauri dev` only after that consent.
- Watch the terminal for top-bar and bottom-bar runtime metrics; both bars should report nonzero native and WebView heights.
- Keep a way to terminate the app if AppBar reservation or Explorer taskbar restoration misbehaves.

## Shell Surfaces

- Top bar appears on the primary monitor top edge and reserves work area.
- Bottom bar appears on the primary monitor bottom edge and reserves work area.
- Explorer taskbar is hidden only while JasonShell is active and is restored after exit.
- `task-preview`, `search-panel`, `stack-popup`, and `process-manager` open from their owning surfaces and close or hide without terminating the shell.

## Top Bar And Search

- Date/time updates once per second.
- Command button (`>_`) appears immediately left of tray; tray appears immediately left of sound.
- Opening command, tray, sound, or search closes any other top-bar popup (mutual exclusivity).
- Ctrl+K focuses search and opens `search-panel`.
- Typing a query updates search results without clearing visible state prematurely.
- Keyboard selection and Enter activation work for a result.
- Pinning a folder from search updates the top-bar pin rail immediately.

## Top Bar Speech Capture

Prereqs: Windows desktop session, working default microphone, packaged JasonShell build with WebView2, and bundled model directory `src-tauri/resources/speech-models/parakeet-tdt-0.6b-v2-int8/` included by `src-tauri/tauri.conf.json`. These checks require physical hardware and manual observation; browser automation timeout means this E2E is not yet proven.

- Before launch, verify the model directory contains `encoder-model.int8.onnx`, `decoder_joint-model.int8.onnx`, and `vocab.txt`. Record that this checkout lacks model source artifact license/revision/redistribution metadata; do not claim third-party model legal clearance.
- Build/package or run with bundled resources, then start JasonShell. Verify no runtime network request is needed for speech transcription and no Handy process/dependency appears.
- Put sentinel text on clipboard, for example `speech-smoke-sentinel`. Click the top-bar microphone. Expected: button enters `recording`, exposes pressed state, red/non-color recording cue, and status announcement; recording starts only if native capture succeeds.
- Speak a short harmless phrase without secrets or personal data. Click microphone again before 90s. Expected: status changes to `transcribing`; recording cue stops; control is disabled while local CPU transcription runs.
- On nonblank successful recognition, wait up to 120s. Expected: the control reports that speech was pasted into the original target; Windows clipboard contains the transcript text and the captured foreground control receives it without a refocus click. If that focused target changed, the operation fails closed rather than pasting elsewhere. No audio file, transcript file, telemetry, cloud call, browser clipboard write, or transcript/audio log is produced.
- Speech history panel: after one or more nonblank session transcripts, right-click the mic or focus it and press Context Menu/Shift+F10. Expected: an anchored dedicated native speech-history panel opens; left click still records. Rows are newest-first, capped to five entries, show copied/opaque clipboard result only (`clipboard-sta-unavailable`, `clipboard-queue-full`, `clipboard-invalid-text`, `clipboard-timeout`, or `clipboard-publish-rejected`), never raw HRESULT, and have a labelled copy action that republishes the exact retained row through native clipboard. Escape or focus loss hides the panel. Restart JasonShell and verify prior rows are gone.
- Blank/failure preservation: set clipboard to sentinel again, then run one failure case such as silence/blank audio, microphone unavailable, missing model file in a disposable test package, or induced clipboard failure. Expected: status reaches `error` or operation refuses safely; prior clipboard text remains unchanged.
- Timeout/limit preservation: leave recording active past 90s or force transcription beyond the 120s cap in a controlled build. Expected: operation ends with `error`; prior clipboard text remains unchanged; later stale completion must not overwrite clipboard.
- Nonce/race preservation: start one recording, stop it, then quickly start another if UI allows after terminal state reset. Expected: only the current same-nonce successful completion can update UI/clipboard; stale events do not change the active UI state or clipboard.
- Privacy reporting: do not include spoken content in logs, screenshots, artifacts, or bug reports. On a transcription failure, verify prior clipboard text remains unchanged; do not include spoken content in logs or bug reports.

## Tray Panel

- Clicking the tray down-arrow opens `tray-panel` anchored under the top bar.
- Tray list shows visible + overflow Explorer notification-area entries with stable source-qualified ids.
- Left click relays native Explorer tray behavior (for example volume/network flyouts).
- Right click opens native Explorer tray context menus (not a JasonShell custom menu).
- Keyboard-only: Tab reaches tray icon buttons, Enter/Space relays native left action, and Context Menu key or Shift+F10 on a focused icon relays the native right action through the same guard. These relay checks require explicit consent and safe approved tray targets.
- Keyboard-only: Escape closes `tray-panel` through `hide_tray_panel`, and the visible labelled close button is reachable and closes through the same hide path.
- Left/right tray icon activation keeps `tray-panel` open; stale icon failures show inline error text instead of collapsing the panel.
- `tray-panel` closes on focus loss and top-bar `aria-expanded` state clears.

## Command Panel

- Clicking the command button (`>_`) opens `command-panel` anchored under the top bar.
- Live run checks require explicit consent before starting any process.
- Saved-command list supports Run/Edit/Delete and remains responsive while other top-bar popups are closed.
- Editor supports Label, Mode, target program/command block, Working directory, and Arguments (one arg per line for direct mode).
- Save persists entries through `load_shell_settings`/`save_shell_settings`; restart confirms persistence.
- Running known-safe `direct` and `commandBlock` entries starts a live run, shows bounded merged transcript updates, preserves UI responsiveness, and records completed history. Legacy `powershellFile`/`cmdFile` entries are migration-only and should not appear as new UI save modes.
- Quick-command normal input: run a safe script that emits versioned OSC `Request-JasonShellInput` with current backend runId, enter `hello`, submit, and verify backend writes `hello\r\n` to piped stdin, transcript shows submitted input, child output arrives in backend-arrival order, and completed history preserves bounded transcript/output.
- Quick-command secret input: run a safe script that requests secret input, submit a test value, and verify JasonShell transcript/history shows redacted submitted input. If the child echoes the value in stdout/stderr, record that as expected raw child output, not a JasonShell redaction failure.
- Quick-command malformed marker: run a safe script that emits a malformed/unsupported `Request-JasonShellInput` OSC marker. Verify no prompt is accepted for submission, malformed marker is handled without crashing, and later valid output/completion still renders.
- Quick-command stale input: start a prompt run, stop it or start a replacement run, then attempt to submit the old prompt. Verify backend rejects the submission by command/run/request validation and does not write to the new/stopped child stdin.
- Quick-command stop during input: while an input prompt is pending, click red Stop. Verify stop validates active command-id/PID/run ownership, kills the process tree, clears/settles pending prompt UI, and does not accept late input for the stopped run.
- Quick-command push/poll fallback: observe live output through push events under normal conditions; if event delivery is missed or panel is reopened, verify the 1100 ms aggregate polling fallback catches up without duplicating transcript rows.
- Invalid entries (for example secret-like args, non-absolute script path modes, empty label/target) show inline validation errors inside the popup.
- `command-panel` closes on focus loss and top-bar `aria-expanded` state clears.

### Quick Commands completion banners (native acceptance pending)

Run only after explicit live-shell and process-launch consent. Use an approved local command with a short delay and harmless output; prepare distinguishable output on two runs of the same saved command. Record the Windows version, monitor scaling, foreground app, and observed results.

- Hide Quick Commands and return to another app before completion. Confirm a success or failure banner appears slightly below the primary top bar, plays one short chime, and leaves the foreground app focused. Check that it is absent from the taskbar and Alt+Tab.
- Dismiss with **×**; verify the panel stays closed and the foreground app stays focused. Repeat without clicking and verify the banner disappears after six seconds. A run completed while Quick Commands is visible, a manually stopped run, or a launch error must not show a banner.
- If five distinct runs can finish within one banner's lifetime, confirm the first stays visible and the next three shown are runs 3, 4, and 5. Verify run 2 remains in history even though its banner was dropped. Check that banner text contains only the saved label and outcome, not command arguments or output.
- With two retained runs of the same command, click the older run's banner. Confirm Quick Commands opens at its usual anchor, takes focus, switches to **Previous Runs**, and expands and scrolls to the older run's output, not the newer output. Confirm waiting banners clear when the panel opens.
- Open and close Quick Commands using the normal launcher and **Alt+Q**. Both should still toggle; the banner's **Open** action should only show the panel. Confirm the normal top-bar popup mutual exclusion still applies.
- Repeat at 100% and at another scaling level if available, including a display or DPI change during a banner. Confirm the card stays within the primary work area and both buttons remain clickable. Where exit is explicitly approved, verify shutdown does not show a new banner or leave an overlay behind.
- Mocked browser tests cannot establish HWND focus, placement, Windows pointer delivery, Alt+Tab behavior, or audible playback. Record untested configurations as pending.

## Stack Browser

- Clicking a pinned folder opens `stack-popup` anchored below the pin.
- Folder navigation, back/forward/up, sorting, selection, and inline rename/new-folder behavior remain usable.
- Right-click row and background menus fit inside the visible screen.
- Native Explorer folder drops onto the top bar are accepted when valid.
- **Local move flow:** with disposable files and a subfolder, drag a single file onto the different folder row, then marquee-select and drag a separate pair onto that row. Verify each local release moves the drag-start selection exactly once, without clipboard use or replacement. Verify background/file/self/selected-folder targets and Escape leave files unchanged.
- **Outbound copy flow:** separately drag a disposable file across the popup viewport to Explorer or another approved Shell target. Verify the source remains in place and the destination receives a copy. Verify cancellation, focus return, linked entries, and returning to the same popup with an exact source do not create a copy or local commit. A Shell `copied` result alone is not destination evidence.
- Mouse XButton back/forward behavior works when the stack popup has focus.
- Caller guards: from normal UI, verify top-bar pin/show flows still work, `stack-popup` file/Git/archive actions still work, and terminal-panel path open/reveal bridges still work for their intended targets. If testing via a dev console or injected invoke harness, verify a wrong-surface Stack Git command such as `stack_git_push` from `command-panel` fails with `Unauthorized caller for command stack_git_push`.
- Git safety: in a Git repo, open Git workbench, load status/log/tree/branches, stage a selected changed path, and verify deleted-file staging works only for a path shown in fresh status. Verify remote fetch/pull/push failures return bounded actionable errors and do not hang on credential prompts.
- Archive timeout/error: with a safe test archive, verify normal extraction still works. If timeout env override is set to a short clamped value for a controlled hanging extractor, verify JasonShell returns a timeout error and remains responsive.
- Clipboard copy/cut: copy and cut from Stack Browser, paste into Explorer, and verify Explorer sees the expected copy/move DropEffect. Paste back into Stack Browser and verify collision naming plus refresh. If a clipboard publish failure is induced, verify no partial unusable file-list data remains on the clipboard.
- Recovery journal: perform Stack Browser copy paste and cut/move fallback paste, then inspect app-local `stack-browser-recovery/` for per-operation JSON artifacts with planned/completed or failed/interrupted state. Verify no recovery UI appears and no automatic repair/rollback/source deletion occurs after restart.

## Bottom Bar

- Explorer taskbar `.lnk` launchers enumerate and launch.
- Quick Launch keyboard-only: open Quick Launch, Tab/Arrow through launcher rows, verify selected row remains background-only while keyboard `:focus-visible` shows the shared visible focus ring, then press Enter on a safe approved target to launch only with explicit consent.
- Quick Launch keyboard-only admin menu: with a row focused, press Context Menu key and Shift+F10 separately and verify the native menu opens with `Run as administrator` at the focused row. Do not activate admin/UAC unless the maintainer gives explicit consent and the target is safe and approved.
- Quick Launch visual focus: manually verify the selected/background-only state and distinct focus ring at 100% and 200% display scaling or browser zoom; record theme/scaling used. Do not claim assistive-technology evidence from this visual check.
- Open windows group by application identity and activate/minimize with taskbar-like behavior.
- Reordering task groups with pointer drag does not trigger accidental activation.
- Hover previews show for task groups, stay open while pointer moves into/within the preview, and hide after leaving both tile and preview.
- Preview red X closes the previewed external window, refreshes bottom-bar windows, hides the preview, and must refuse JasonShell/internal windows.
- Native group menus refresh window state after actions.

## Process Manager

- The rightmost bottom-bar process button opens `process-manager` above the bar.
- Process rows refresh while open and stop polling after focus-loss close.
- Sorting works for visible columns, including Start Time when values are available.
- Kill action refuses protected/current-shell targets and refreshes after attempts.
- Pending/manual evidence: keyboard-check Process Manager at 100% and 200% zoom in light and dark themes. Tab/Shift+Tab should reach Filter, Refresh, sortable headers, group toggles, Kill buttons, the focusable grid, and Close with visible focus throughout.
- Pending/manual evidence: with NVDA or JAWS for 30 seconds while the process list auto-refreshes, verify timer ticks do not announce every successful refresh. Trigger one manual Refresh and record one bounded status announcement. Record any auto-refresh error announcement separately as intentional error status.

### System Info tab

- The existing Process Manager opens on Processes and exposes only the **Processes** and **System Info** tabs; no separate launcher, icon, or window is expected.
- Switch to System Info with mouse and keyboard. Verify the five sections are present: Overview, Storage, Sensors, Network, and Hardware. Return to Processes and verify the filter, selected sort, expanded groups, and scroll/viewport remain intact.
- Verify Overview labels CPU, RAM, uptime, and GPU readings as whole-machine values independent of the process filter. GPU text must describe busiest-engine usage, not an adapter-total; Network must show per-adapter receive/send traffic and link speeds without a misleading total.
- Verify Storage distinguishes total free space from “Caller-visible capacity (quota-aware)”. This is quota-limited caller availability, not physical or volume capacity; do not treat a timeout, missing root, or unavailable sample as zero.
- Verify Sensors reports an explicit unavailable/provider-not-verified state when no supported already-running provider is present. JasonShell must not launch, install, or request elevation for a sensor provider.
- Verify Hardware shows only the documented allowlist (names, counts, RAM, Windows version, board/BIOS vendor/version); do not expect serial numbers, MAC addresses, UUIDs, asset tags, or keys. No battery, history, chart, or action controls should appear.
- Verify System Info refreshes from cached native readings while visible and focused, and stops/invalidates after focus-loss or close. Close events carry the retired context and stale generation close events must not affect a newer open. This manual check does not replace native acceptance or cache/ACL contract tests.
- Pending/manual evidence: repeat the tab and keyboard checks at 100% and 200% zoom in light and dark themes, with visible focus throughout. Live hardware values, multiple-processor-group behavior, provider absence, quota behavior, and helper timeout/reaping require an opted-in Windows session; no such live evidence is claimed by this checklist update.

Automated evidence for this implementation includes operational child cleanup 7/7, cache/schema 20/20, ACL 6/6, 484 component tests, 1,180 Rust tests, full `check`, `build`, and `cargo:check` passing. The Node suite is 1,270 passing and 10 proven baseline failures at HEAD `43af99a6009bd2dee5b7f27d7b425832e307841b`; `npm run validate` exits 1 and is not GREEN. A visible-browser production-mounted mocked-IPC journey plus 13 extended checks passed with verified portable wmux 2.60.0. Reproduce with `pwsh -NoProfile -File tests/browser/system-info/run-visible.ps1 -WmuxProcessId <current wmux PID>` (observed PID 35164, exit 0); six screenshots, accessibility/results artifacts, and a 62-entry IPC trace were captured under the approved `system-info-visible-e2e` temp directory. This does not verify native hardware/HWND runtime, process termination, or live shell behavior; those remain unverified and unauthorized.

## Shell Lifecycle And Single Instance (Consent-Gated, Pending / Not Run)

Status: unit and hidden-window tests cover the planner, classification, marker/watchdog decisions, pipe protocol and automation gate. Nothing below has been run live. Every step alters the Windows shell (AppBars, Explorer, work area, sessions); get explicit human consent first, run with the production-like binary, and record logs. Keep a way to restore Explorer (`explorer.exe` from Task Manager > Run new task) ready.

Rollout note: builds before this one have no instance mutex, no marker owner and no watchdog. Exit the running old build (Settings > Exit JasonShell) before starting the new one; otherwise both run side by side because the old process holds no mutex for the new one to find. A same-path pre-mutex instance is not detected automatically. A relaunch while the previous instance is exiting waits up to about 4 s for its mutex and then becomes the primary.

### Single instance and forwarding

- [ ] Start JasonShell. Start it again with no arguments: exit code 0, console says it is already running, no second set of bars, no second `jason-shell.exe` shell (only the one watchdog child besides the shell).
- [ ] `jason-shell.exe --allow-local-automation search|terminal|stack|quick-commands|settings|process-manager|snip` from PowerShell: each prints a result line, exits 0, and drives the same panel as its hotkey.
- [ ] Without `--allow-local-automation`, and with `workspace activate main`/`workspace delete main`: exit 2 with an explicit rejection, no UI change.
- [ ] `jason-shell.exe --help` prints help and starts nothing. Redirecting stdout (`> out.txt`) captures the same text.
- [ ] While the shell is running, `Get-ChildItem \\.\pipe\ | ? Name -like 'JasonShell-*'` shows exactly one pipe; a second user session or another user cannot connect.

### Explorer restart and display changes

- [ ] Kill `explorer.exe` (Task Manager > Restart). Expected within a few seconds: bars keep their reserved space (maximized windows stop at the bars), the new Explorer taskbar is hidden again, tray panel works, no duplicate work-area drift. Repeat three times.
- [ ] Change display scaling (100% to 125% to 150%) and resolution: bars resize to logical height x DPI/96, work area follows, anchored popups close. Dock/undock or toggle the primary display if hardware allows.
- [ ] Idle for 60 s after a display change: the log shows no repeating relayout (idempotent; at most one verification after the change).
- [ ] Lock (Win+L) and unlock: pollers pause while locked (CPU stays near zero) and the shell resyncs on unlock. Sleep/resume and RDP disconnect/reconnect behave the same.
- [ ] Start a fullscreen video or game: bars release/park; leave fullscreen: bars return within about 1 s. Exiting fullscreen must not leave the bars parked.
- [ ] Sign out / restart with JasonShell running: after sign-in the taskbar is visible and the work area is normal (end-session restore).

### Watchdog

- [ ] With the shell running, `Get-Process jason-shell` shows the shell plus one small watchdog; the watchdog shows no window and no CPU.
- [ ] Kill the shell from Task Manager (End task): within about 1 s of exit the Explorer taskbar is visible again, the work area is back to normal, and `%LOCALAPPDATA%\JasonShell\state\taskbar-hidden-by-jasonshell.marker` is gone; the watchdog process has ended and the shell is not relaunched.
- [ ] Settings > Exit JasonShell: the process ends within 3 s, the taskbar returns, the marker is gone, and the watchdog exits without acting.
- [ ] Kill the shell, immediately start JasonShell again: the new shell hides the taskbar and the old watchdog does not show it (marker owner differs).

## Tier 3 Live Acceptance Checklist (Pending / Not Run)

Status: automated evidence only (unit, mock-runtime, hidden-window and isolated-harness tests; `docs/performance/2026-11-24-tier3-windows.md` for memory and first-open timing). Nothing below has been run live. These steps change or depend on Windows shell state (AppBars, foreground windows, the installed app), so get explicit human consent first, use a production-like build, and record logs and the Windows build number. Keep a way to restore Explorer ready, and run the installer checks on a disposable user profile or VM when possible.

### Lazy windows

- [ ] Fresh start: `Get-Process msedgewebview2` count and total private memory stay near the startup set (six windows) until a panel is opened; record both.
- [ ] Open each of the 13 lazy panels once from its real trigger (task preview, Stack Browser, Process Manager, Quick Launch, task gallery, Settings, tray, terminal, command panel, audio, speech history, calendar). For each: first open shows the panel (first open is expected to take roughly 160-250 ms), keyboard focus lands in it, it comes to the foreground, and no white flash appears before content. Repeat the open and confirm it is instant and shows the same content.
- [ ] Open a panel from a hotkey and from the CLI before it ever existed: the first open payload is not lost (Process Manager PID request, Quick Commands run, Settings tab).
- [ ] Idle teardown: leave audio, calendar, tray, speech history, Quick Launch, gallery and preview hidden for 10 minutes; their `msedgewebview2` processes go away and the next open re-creates them correctly. Terminal, Stack, Settings, command panel and Process Manager windows are not destroyed.
- [ ] Terminal: open the panel for the first time, wait 5 s hidden, reopen: the backend session attaches without duplicating; closing the app during first creation does not hang.
- [ ] Exit while a lazy window is being created: the process still ends within 3 s and no window appears after exit starts.

### Speech

- [ ] Cold press: after a fresh start, press the speech hotkey: recording starts at once (indicator visible) while the model loads; speak, release: text is transcribed and pasted. Record the delay compared with a warm press.
- [ ] Session-end unload: right after a dictation is copied/pasted, memory drops (the model is unloaded); back-to-back presses each reload without getting stuck; a press cancelled during load is reclaimed within about 60 s and Settings shows the model as installed/loads on first use, not as an error; a press after that still works.
- [ ] Remove or rename one model file, press the hotkey: a safe failure is shown, nothing hangs; restore the file and the next press loads it.

### Search

- [ ] `Ctrl+K` on an app, folder, file, window, Quick Command, calculator, bookmark, setting and clipboard row: the action list opens, arrows/type-to-filter/Enter work from the keyboard, Esc closes only the list, focus returns to the query box, and the selection stays on the same row while results stream in.
- [ ] Close-window and clipboard-delete actions require the second confirmation, and the confirmation expires after 10 s. Closing a window sends one close request only (an app with unsaved work shows its own prompt).
- [ ] Clipboard history: with the setting off, copy text and confirm `clip ` shows nothing. Turn it on, copy several texts (including over 16 KiB, empty and duplicate text): newest first, deduped, over-size skipped. Copy a password from a password manager: it is not captured. Copy using JasonShell's own copy actions (calculator result): not captured. Lock the session (Win+L), unlock: history is empty. Turn the setting off: history is empty. Exit and restart: empty. Confirm nothing about the text appears in `%LOCALAPPDATA%\JasonShell\logs`.
- [ ] Paste to previous window pastes into the window that was in front before Search opened.
- [ ] Snap on real windows: `snap left`, `snap right`, quarters, thirds, `maximize`, `center`, `restore` on Notepad, a browser and Explorer; tiles meet without gaps or overlap, the bars stay clear, and a window on a second monitor (if present) snaps within its own monitor. An elevated window, a hung window and JasonShell's own window are refused with a message.
- [ ] Plugins: place the example manifest from `docs/search-plugins.md` in `%LOCALAPPDATA%\JasonShell\search-plugins\`; it is listed in Settings > Search but silent until enabled; after enabling, each entry type works (URL, template, folder, file, Quick Command). A broken manifest is listed as an error with the file name only.
- [ ] Usage ranking and the centered panel size survive a restart.

### Hotkeys, CLI and voice

- [ ] Custom shortcuts: add several in Settings > Keyboard shortcuts, Save, and press each in another app; a conflicting chord is rejected with a reason; a chord owned by another app is reported on that row only and the others work; Cancel restores the saved bindings. Without the automation switch on, a custom shortcut that runs a Quick Command or changes volume still works.
- [ ] CLI mutations: with **Allow automation to make changes** off, each changing verb (`quick-command run`, `audio volume`, `audio mute`, `theme set`, `window left`, `speech toggle`, `stack open`, `voice`) is rejected with exit 2. Turn it on: each works from PowerShell, `--json` prints one line, a sixth change inside 10 s is rate limited, and the log has verb and outcome without arguments. `workspace activate main` is still rejected.
- [ ] Voice: with the Voice command shortcut set, press, say "open settings", press again: Settings opens. Say an unknown phrase: nothing happens and the indicator says so. "run <a Quick Command label>" and "set volume to 30" are refused until **Allow voice commands to make changes** is on, then work. Confirm no transcript text in speech history, the clipboard or logs.

### Installer, upgrade, uninstall and updates

- [ ] Fresh install of the unsigned installer on a profile with no JasonShell: no administrator prompt, installs under `%LOCALAPPDATA%\JasonShell`, does not start the shell on its own, adds no startup entry (check `Run` keys and Startup folder), launches only from the finish-page box.
- [ ] Upgrade with a running shell (interactive): Setup asks first; **No** leaves the shell running and Setup stops with nothing changed; **Yes** makes the shell exit like Settings > Exit (taskbar and work area restored first), then Setup continues. Nothing is force-killed (watch Task Manager).
- [ ] `Setup.exe /S` and `/P` with a running shell: refuse with the explanatory message, shell untouched. With no shell running, silent install succeeds.
- [ ] Uninstall with a running shell: same ask-then-graceful-exit behavior; afterwards settings, state and the speech model folder still exist.
- [ ] Update flow (only with a build configured with a public key and https endpoint; otherwise confirm Settings says updates are not configured and check/download do nothing): check, download, confirm the exact version, shell exits gracefully, the installer runs passively and the new version starts; cancel before confirmation drops the staged file; a lower version is refused.
- [ ] Record the signing state shown by Windows (SmartScreen, file properties) and that `release-manifest.json` says `signed: false` for an unsigned build.

### Closing motion and panel backdrop

- [ ] Closing motion: Escape, the close button, toggling off with the hotkey and focus loss play a short exit on search, audio, calendar, tray, Quick Launch, speech history, command panel, Settings and Process Manager; reopening during the exit cancels it without flicker; menus, gallery, preview, the speech indicator and the bars still hide at once. With Windows animations off, panels hide without motion. Activating a search result hides Search at once and the started program gets the foreground. A dismissed panel does not act while its exit plays (for example Process Manager actions).
- [ ] Slow press: with Settings, Process Manager, Quick Commands and an audio/tray flyout each open, press and hold their launcher button for about a second, then release: the panel closes once and does not reopen; a quick press toggles it once.
- [ ] Snip capture while a participating panel is open hides it at once and the capture is clean.
- [ ] Notification center (needs the registered dev identity and notification access; pending consent): with several Windows toasts in the Action Center plus a Quick Command completion, the bell lists them; Dismiss removes that toast from the Action Center; Clear all removes exactly the listed Windows toasts and leaves any toast beyond the 100 listed (or from before access) untouched; toasts present at startup do not raise the unread badge; Do Not Disturb drops the Quick Command banner and chime while the completion stays listed.
- [ ] Backdrop: Windows 11 22H2+ shows the acrylic/mica effect on the panels with readable text in light and dark themes and a high-contrast theme falls back to opaque; transparency effects off, battery saver and a remote session also fall back. On Windows 10, `auto` stays opaque and `on` (experimental) either shows the blur or falls back to opaque without a resize lag or a white flash. Text stays readable on translucent built-in themes over bright and dark wallpapers. Switching the preference live: turning off is immediate; turning on shows a new flyout on its next open, and Settings reports that it applies after restart.

## Notes

- Stack Browser Phase 1 manual Windows smoke status: pending/not run in this docs pass.
- `npm run tauri dev` may fail when ports `1420`/`1421` are already occupied; stop the conflicting dev server and retry.
- If `cargo run --manifest-path src-tauri/Cargo.toml --no-default-features --` reports AppBar/work-area warnings, capture logs and continue manual popup/relay checks before marking smoke complete.
