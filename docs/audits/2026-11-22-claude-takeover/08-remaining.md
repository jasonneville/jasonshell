# 08 - Remaining audit items (not yet done)

Date: 2026-11-26. HEAD: 54e0349 (plus uncommitted working-tree changes, see "In progress").

Update 2026-12-03: the ship-ready-daily-driver worktree (uncommitted; live Windows smoke pending) implements PRD-55, PRD-34, PRD-33, PRD-24 and PRD-32 (DONE), and partly BB-09, PRD-25, WIN-23 and WIN-25 (PARTIAL). SEC-11 stays blocked on a signing certificate (the PFX import pipeline is ready). The counts table below was not recomputed for this update, and the row statuses in the sections below supersede it for these IDs.

## Counts (398 IDs)

| Done | Partial | Open | In progress | N/A | Total |
|---|---|---|---|---|---|
| 170 | 82 | 124 | 10 | 12 | 398 |

The table rows: 82 + 124 + 10 = 216, one row per ID.

Changes since the previous recheck (997539e, 2026-11-25): 30 IDs are now done and committed (24 were Open, 6 were Partial). 10 IDs are In progress, meaning they are only addressed in uncommitted changes (9 were Open, 1 was Partial). 2 IDs moved from Open to Partial (SEC-13, VIS-44).

Baseline note: the previous header said 141 done / 158 open. Counting the rows in that recheck gives 140 done / 159 open. The 06-07 table listed HYG as 4/1/5, but its rows read 3 done, 1 partial, 6 open. BLD-* and HYG-* were checked twice, in lanes 05 and 06-07, and the two disagree on BLD-02/04/11 and HYG-02. This file uses the 06-07 verdicts as the baseline and rechecks every non-done ID from both.

Declined by the user, so not counted as remaining (N/A): workspaces (PRD-20, PRD-21, PRD-27, BB-01) and shell replacement / own tray host (WIN-18). The other N/A IDs are retired or informational: FE-46, IPC-05, IPC-19, IPC-35, RS-55, RS-60, TST-18.

Scope flag: 00-summary.md:171 lists these under the "true shell replacement path": per-monitor bars, virtual desktops, SMTC media and the notification center. That covers WIN-23, PRD-25, PRD-24, PRD-33, PRD-32 and BB-09. Owner decision (2026-12-03): in scope, not covered by the shell-replacement decline. They stay Open and are tagged "in scope".

## How this was verified

- Every Partial and Open row from the four previous recheck tables was rechecked against current source. That covers commits f0491a0 and 54e0349 and `git diff HEAD` plus untracked files.
- Commit messages were used only to find leads. Each new verdict cites file:line evidence.
- Rows whose evidence files were not touched since 997539e (per `git diff --name-only 997539e HEAD` and `git status`) keep their old verdict. Most of them were also spot-checked by grep (for example main.rs sleeps, appbar retry loops, folder_watch locks, tsconfig, vite chunks and tracked-file counts).
- Not verified: no builds, tests, cargo, app launch or runtime behavior. Uncommitted changes may still be in edit by another session. Their "looks complete" notes come from reading the code, not from running it. Size and speed gains (PNG size, idle CPU) were not measured.
- Severity (shown as (C)/(H)/(M)/(L) in the Item column) and Effort come from the original audit. Combined efforts are rounded up (S/M becomes M, M/L becomes L). Big bets count as L. Each group is sorted by severity, then effort.

## Data loss & reliability (8)

| ID | Item | Status | Effort | What is left |
|---|---|---|---|---|
| WIN-07 | (H) Blocking Win32 work runs on the UI thread and can freeze the shell | DONE | M | Rechecked 2026-12-03: resize_shell_bar is async on SHELL_BAR_RESIZE_LANE; ~50 remaining sync commands are trivial and guarded by ipc/inventory_guard_tests.rs (now also flags AttachThreadInput/WaitFor* on main). AttachThreadInput kept on the task-activation lane (owner-accepted residual) |
| WIN-30 | (M) A panic in one thread poisons shared locks and cascades through `.expect("poisoned")` | DONE | S | Rechecked 2026-12-03: sync_ext.rs lock_or_recover plus a source guard that fails on new poison expects; no production poison expects remain |
| RS-11 | (M) Stack folder watcher holds its registry lock while emitting to the UI | DONE | S | Rechecked 2026-12-03: folder_watch.rs dispatch drops the registry guard before emit; dispatch_tests assert try_lock succeeds inside emit |
| RS-09 | (M) Worker threads are unnamed and reaped by polling | PARTIAL | M | shutdown_workers.rs still uses `is_finished` + sleep(10ms). No shared executor |
| RS-10 | (M) One global mutex covers all Stack popup state | PARTIAL | M | Terminal registry is its own type but still a field of StackPopupRuntimeState (stack_popup/models.rs:23) |
| WIN-22 | (L) Exit always waits the full 3 s and then hard-kills, so there is no flush guarantee | DONE | S | Rechecked 2026-12-03: graceful_exit.rs ExitLanes::wait_idle returns early when lanes finish; pending lanes named at flush and deadline; lane_tests cover it |
| RS-12 | (L) Lock poisoning is handled differently in different modules | DONE | S | Rechecked 2026-12-03: shared lock_or_recover in sync_ext.rs with guard test |
| WIN-37 | (L) Process-tree kill uses `taskkill /T` by PID, which can hit a reused PID | OPEN | S | stack_popup/process_runner.rs is unchanged on this point (no job object) |

## Security (4)

| ID | Item | Status | Effort | What is left |
|---|---|---|---|---|
| SEC-03 | (H) Git runs in any browsed folder, so a hostile repo config could execute code | DONE | S | 2026-12-03: repo-trust gate exists (git_trust.rs, cancel-first confirm). Closed gaps: read-side log.showSignature=false and diff.submodule=short; last-wins hooksPath across scopes assessed when inside the repo; .git/modules assessed (submodules / submodules:too-many). Trust stays in memory only by design |
| SEC-13 | (L) Clipboard writes from speech and snips flow into clipboard history and cloud sync | DONE | S | Rechecked 2026-12-03: snipping/clipboard.rs serves the clipboard_exclusion.rs formats; tests cover it |
| SEC-09 | (L) Content Security Policy still allows Google font origins (privacy / offline) | DONE | S | Rechecked 2026-12-03: tauri.conf.json csp/devCsp carry no Google origins; tests/securityBuildConfig.test.mjs asserts it |
| WIN-28 | (L) Process Manager reads other processes' command lines by walking the PEB with PROCESS_VM_READ | OPEN | S | process_manager.rs:1177,1444-1480 is unchanged. Output is now masked (SEC-10 done), but the read path remains |

## Speed (45)

| ID | Item | Status | Effort | What is left |
|---|---|---|---|---|
| RS-05 | (H) System Info scheduler wakes every 50 ms and queries window state | IN PROGRESS | S | Uncommitted native_runtime.rs replaces sleep(50ms) with a condvar wake that parks when the window is unfocused or hidden. Focus is fed from main.rs `WindowEvent::Focused`. Looks complete |
| FE-19 | (H) Search panel still has a polling fallback next to its event feed | PARTIAL | M | SearchPanelSurface.svelte:62-212 fallback poll. Other surfaces use stateFeed |
| RS-04 | (H) Bar startup stabilisation sleeps on the main thread (up to seconds of frozen shell at boot) | DONE | M | Rechecked 2026-12-03: committed; activation runs on the jasonshell-shell-activation worker |
| RS-07 | (H) Git/process runner polls `try_wait` + sleep instead of waiting on the process | IN PROGRESS | M | Uncommitted process_runner.rs `park_until_exit_or` uses WaitForSingleObject on the child handle. Looks complete |
| RS-13 | (H) Cold Stack git status still spawns several sequential git processes | PARTIAL | M | git_status.rs:416,628 `config --get` and other spawns on the cold path. Warm refresh uses one porcelain v2 call |
| RS-18 | (H) Storage tab spawns a ~50 MB copy of the shell per volume | IN PROGRESS | M | Uncommitted volume_probe.rs:46,237 probes fixed drives in-process. Removable and network drives still spawn `--internal-system-info-volume` (:253-258), apparently by design for isolation. Looks complete for fixed drives |
| FE-29 | (H) Search UI is remote-controlled through the top bar and Rust on every keystroke | OPEN | L | SearchPanelSurface emitToTopBar and topBarSearch publishSearchPanel round trip unchanged |
| WIN-09 | (M) Legacy taskbar guard polls EnumWindows every 100 ms | PARTIAL | S | Paused only while locked. The v2 suppression is still env opt-in (appbar.rs:2646). Synchronous cross-process ShowWindow remains |
| WIN-13 | (M) WinEvent hook range also catches location-change floods, and an env var is read per event | OPEN | S | task_windows/native_hooks.rs:322 CREATE..NAMECHANGE range. :125-133 env reads |
| WIN-19 | (M) Work area is set repeatedly, fighting Explorer | DONE | S | 2026-12-03: resize forward write is single best-effort (sync_work_area_best_effort); retry kept only for abort-path baseline restore |
| RS-03 | (M) Two blocking-pool tasks sleep 150 ms as timers | DONE | S | 2026-12-03: both focus-loss timers are async tokio::time::sleep; reliability guard test rejects sleep-only spawn_blocking |
| RS-28 | (M) Saved snips are written as uncompressed (stored) PNG files | IN PROGRESS | S | Uncommitted snipping/coordinator.rs switches save to `png_rgba_transport` (snipping/clipboard.rs:526-528, compresses when it helps). Looks complete. File size not measured |
| FE-32 | (M) Text editor serialises the whole document on every keystroke | IN PROGRESS | S | Uncommitted stackEditorDraftTracker.ts (length check + `Text.eq`), used by stackTextEditorAdapter.ts:111. Looks complete |
| FE-35 | (M) Every window's entry chunk ships all 34 theme palettes | OPEN | S | main.ts imports lib/themes, which pulls builtinThemePalettes.generated |
| RS-19 | (M) Snip composition still self-spawns the shell executable | PARTIAL | S | snipping/composition.rs:57. The PowerShell clipboard path is gone |
| RS-27 | (M) Window previews use nearest-neighbour downscaling | PARTIAL | S | task_windows/previews.rs:32,358 `scale_rgba` |
| RS-29 | (M) Stack icons are extracted per file path, not per icon identity | PARTIAL | S | Blobs are deduped by hash. No extension or SYSICONINDEX keying |
| RS-34 | (M) Each terminal keystroke creates a blocking-pool task | PARTIAL | S | stack_popup/terminal.rs:446 spawn_blocking per write. FIFO lane exists |
| RS-37 | (M) App search ranking allocates per entry per keystroke | OPEN | S | search/providers/apps.rs:601-610 joins tokens and clones aliases |
| RS-38 | (M) Everything result loop allocates a 4096-char buffer per row | PARTIAL | S | everything_ffi.rs:13,659. The library is cached |
| RS-53 | (M) Cargo profile tuning is incomplete | PARTIAL | S | Release profile is tuned. No `[profile.dev.package."*"]` opt-level, no mimalloc |
| RS-06 | (M) Background polling loops wake the CPU when idle | IN PROGRESS | M | Uncommitted: taskbar scan parks to 15 s with no subscribers (task_windows/windows.rs), speech clipboard pump idles at 250 ms, capture health poll 10 -> 25 ms. Left: fullscreen guard 250 ms poll (appbar.rs:175). Partial |
| IPC-23 | (M) Process Manager polls processes every 1 s and system info every 2 s | IN PROGRESS | M | Uncommitted: timer stops on blur or hidden (ProcessManagerSurface.svelte diff). Left: still setInterval polling (:202), no state-feed topic. Partial |
| FE-31 | (M) Command transcript renders every output line | IN PROGRESS | M | Uncommitted transcript.ts `transcriptWindow`: newest 64 rows plus "Show earlier". Looks complete |
| WIN-08 | (M) Fullscreen detection is a rectangle heuristic | PARTIAL | M | Same heuristic decides. Frameless work-area windows give false positives. No SHQueryUserNotificationState |
| RS-24 | (M) File copy walks the tree twice and does not throttle progress | PARTIAL | M | stack_popup/file_ops.rs two manifest walks. Progress goes to one label |
| RS-36 | (M) Search providers run one after another per keystroke | PARTIAL | M | search/mod.rs ranks twice (was three times). Concurrency unchanged |
| IPC-22 | (M) Search results make a top bar -> Rust -> panel relay round trip | PARTIAL | M | publish_search_panel relay still exists (typed, caller-checked) |
| IPC-25 | (M) No shared stale-request guard in Rust | PARTIAL | M | TS createLatest exists. No Rust lease primitive, so per-feature nonces remain |
| RS-54 | (M) Speech/ONNX dependencies are always compiled and linked | OPEN | M | Cargo.toml has no speech feature and no ort load-dynamic |
| FE-28 | (M) Every MeltActionButton creates its own Tooltip instance | PARTIAL | M | MeltActionButton.svelte `new Tooltip` per instance. Used widely |
| FE-30 | (L) Process list is not virtualised | PARTIAL | M | ProcessManagerSurface rows unvirtualised. Visibility-gated |
| FE-38 | (L) One HTML entry for all surfaces causes an import waterfall when each surface opens | OPEN | M | App.svelte loads the surface in onMount from a single index.html |
| IPC-26 | (L) Duplicate 150 ms focus-loss hide timers in main.rs | OPEN | S | main.rs:440,588 (same code as RS-03) |
| IPC-34 | (L) Boot work in setup runs serially before the bars show | PARTIAL | S | Snip runtime, hotkeys and app index still run serially. Uncommitted: bar activation moved off the UI thread |
| RS-15 | (L) Git path lookup stats candidate paths on every git call | OPEN | S | git_status.rs:2117 `trusted_git_path`, no cache |
| RS-22 | (L) Stack session budget is recomputed in a loop | OPEN | S | stack_popup/paging.rs enforce_session_budget |
| RS-43 | (L) Speech loops use short sleeps | IN PROGRESS | S | Uncommitted 10 -> 25 ms capture poll. Left: 2 ms (speech_runtime.rs:1745) and 50 ms (:2072) sleeps. Partial |
| RS-56 | (L) Untracked-file line count canonicalises the repo root per file | OPEN | S | git_status.rs unchanged |
| RS-57 | (L) Path suggestions read the whole directory | PARTIAL | S | Async now. Full read and per-entry checks remain |
| RS-58 | (L) Window icon cache key allocates a string per lookup | OPEN | S | task_windows/icons.rs `format!("icon:{:p}")` |
| RS-59 | (L) Clone and allocation hotspots in snapshot and diagnostic code | OPEN | S | No Arc<str> sweep |
| FE-37 | (L) xterm chunking is accidental (chunk named after a small component) | OPEN | S | vite.config.ts:25-31 manualChunks covers only the editor core |
| FE-43 | (L) Theme-preview presence pings run every 15 s in every window | OPEN | S | themePreview.ts interval unchanged |
| WIN-25 | (L) Notification listener runs without a COM apartment and polls every second | PARTIAL | S | 2026-12-03: the listener capability is added to the dev identity script (uncommitted, ship-ready-daily-driver worktree). The poller cadence is unchanged and the COM apartment question is open (task_windows/notifications.rs) |

## Bugs & accessibility (24)

| ID | Item | Status | Effort | What is left |
|---|---|---|---|---|
| VIS-12 | (H) Bar resize handles are small, pointer-only targets | PARTIAL | M | TopBar.svelte:145-152 handle has a label but no keyboard resize or separator role. Notification dismiss was fixed earlier |
| VIS-08 | (H) Shared UI primitives are not used everywhere | PARTIAL | L | Custom spinners remain (TopBar.css:520, StackGitPanel.css:362,403). Native select at GitBranchCreateForm.svelte:23. About 18 raw buttons in features/git |
| VIS-19 | (M) Top bar has dead CSS and inconsistent control heights | PARTIAL | S | Dead `.top-bar-identity` rules at TopBar.css:70-98 |
| VIS-47 | (M) Top bar buttons have no pressed state | PARTIAL | S | No `:active` in TopBar.css. Bottom bar has one (BottomBar.css:403) |
| FE-50 | (M) Terminal links open through `window.open` | PARTIAL | S | TerminalCommandActions.ts window.open (commented as deliberate). No shell-open path |
| RS-35 | (M) Quick-command output is stored three times, and byte truncation can split a UTF-8 character | OPEN | S | quick_commands.rs OUTPUT_LIMIT truncation has no char-boundary check (file untouched) |
| RS-42 | (M) Dictation audio is resampled without anti-aliasing and allocates in the capture callback | OPEN | S | speech_runtime.rs linear interpolation unchanged. May hurt recognition accuracy |
| VIS-04 | (M) Themes are hand-written in app.css with inconsistent overrides | PARTIAL | M | 34 theme blocks still hand-written. Nord text-shadow at app.css:210 |
| VIS-30 | (M) Terminal tabs are square and colour-only, and the close button is hidden | OPEN | M | TerminalPanelSurface.css:57,79 `border-radius: 0`. Toolbar unchanged |
| WIN-15 | (M) Taskbar window filter differs from Explorer's rules | OPEN | M | Owned WS_EX_APPWINDOW windows are excluded and all cloaked windows are hidden (task_windows/windows.rs). No AUMID grouping |
| WIN-17 | (M) Win-key shortcuts (Win+T, Win+B) still go to the hidden Explorer taskbar | OPEN | M | No VK_LWIN/VK_RWIN handling in windows_key_hook.rs |
| WIN-27 | (M) Pinning writes shortcuts into Explorer's private "User Pinned\TaskBar" folder | PARTIAL | M | Unpin delete removed. Pin still writes .lnk there (launchers.rs) |
| FE-23 | (M) Errors are mostly logged to the console and the user never sees them | PARTIAL | M | Redacting diagnostics export exists. About 130 console.error/warn calls, no reportError or user-visible path |
| VIS-29 | (M) Git panel CSS is very large and uses bespoke buttons | PARTIAL | L | Hex colours fixed (0 left). StackGitPanel.css is about 1200 lines, raw buttons remain |
| VIS-18 | (L) Icons announce internal ids to screen readers, and some glyphs are plain text | OPEN | S | components/icons/MaterialSymbolIcon.svelte:16 `aria-label={name}`. Text glyphs in TopBarControls, GitPanelHeader, StackToolbar, MeltSelect, TopBarMicControl, CalendarPanelSurface |
| VIS-44 | (L) Speech orb colours are hard-coded | PARTIAL | S | Navy is now a token (`--js-speech-orb-navy`). `#335371` gradient stop and `#c0d8e7` fallback remain (SpeechIndicatorSurface.svelte:236,257) |
| VIS-46 | (L) Reduced-motion handling is a blunt global 1 ms override | OPEN | S | app.css:1375-1379 |
| VIS-51 | (L) Terminal font ignores the shared monospace token | PARTIAL | S | Terminal keeps its own font preference (shellPreferences.ts, terminalFont.ts) |
| VIS-55 | (L) Scrollbars are always visible | PARTIAL | S | Neutral colour now (app.css:85-86,136-137). No overlay or auto-hide behaviour |
| VIS-57 | (L) Bar resize handle is hard to discover | OPEN | S | Hover/focus fill only (TopBar.css:4-18). No grip and no size tooltip |
| VIS-59 | (L) Microcopy needs polish | PARTIAL | S | "Loading ..." strings in features/git. "What are you looking for?" in SearchPanelSurface |
| WIN-29 | (L) Window icons are small (16 px) and packaged apps get generic icons | OPEN | S | task_windows/icons.rs ICON_SMALL2 first. icon_store/hicon.rs SHGFI_SMALLICON |
| WIN-14 | (L) ShellHook only uses flash events, so window lifecycle is inferred another way | OPEN | M | task_windows/native_hooks.rs:38,665 HSHELL_FLASH only |
| WIN-26 | (L) Default audio device switching uses an undocumented COM vtable and has no change callbacks | OPEN | M | audio.rs IPolicyConfig unguarded. No endpoint or volume notifications |

## Features (79)

| ID | Item | Status | Effort | What is left |
|---|---|---|---|---|
| PRD-28 | (H) Win+1..9 / Alt+1..9 activates a taskbar app by position | OPEN | S | No positional activation code |
| PRD-56 | (H) Settings export/import and rolling backups | OPEN | S | Only corrupt-file backup exists |
| PRD-07 | (H) Window switcher from search (Alt+Tab style, with thumbnails) | PARTIAL | M | Window actions exist (search/providers/window_actions.rs). No thumbnail switcher |
| PRD-55 | (H) First-run tour and hotkey cheat sheet | DONE | M | 2026-12-03: implemented in the ship-ready-daily-driver worktree (uncommitted): "Get started" Settings page with a 7-step tour and live hotkey cheat sheet. Live smoke pending |
| PRD-13 | (H) Quick Commands with parameters / placeholders | OPEN | M | settings.rs QuickCommandEntry has no placeholders |
| PRD-33 | (H) Media now-playing and play/pause controls (SMTC) [in scope] | DONE | M | 2026-12-03: implemented in the ship-ready-daily-driver worktree (uncommitted): SMTC `media` topic and `media_control`. Live smoke pending |
| PRD-34 | (H) Top-bar status widgets: battery, network, CPU/RAM, disk | DONE | M | 2026-12-03: implemented in the ship-ready-daily-driver worktree (uncommitted): `system-status` topic with per-widget toggles. Live smoke pending |
| PRD-37 | (H) Quick Look style preview (image, PDF, media) in Stack | OPEN | M | Markdown preview only |
| PRD-44 | (H) Terminal session and layout restore | OPEN | M | @xterm/addon-serialize is a dependency but unused |
| PRD-51 | (H) OCR text extraction from snips | OPEN | M | No OcrEngine |
| VIS-31 | (H) Search results need Spotlight/Raycast-style sections and preview | PARTIAL | M | Action panel exists. Still a flat list with per-character highlight spans |
| PRD-32 | (H) Notification center and Do Not Disturb [in scope] | DONE | L | 2026-12-03: implemented in the ship-ready-daily-driver worktree (uncommitted): `notification-center` flyout, unread badge, Do Not Disturb. Live smoke pending |
| PRD-39 | (H) Git depth: hunk staging, blame, conflicts, amend | OPEN | L | None |
| PRD-25 | (H) Bars on every monitor [in scope] | PARTIAL | L | 2026-12-03: ship-ready-daily-driver worktree (uncommitted) adds opt-in secondary task strips (`ui.secondaryMonitorBars`). No secondary top bars and no hiding of the Explorer secondary taskbar. Live smoke pending |
| PRD-05 | (M) Search prefix scopes and mode chips | PARTIAL | S | Only the `clip ` prefix (search/contracts.rs). No other prefixes or chips |
| PRD-08 | (M) JasonShell's own settings pages searchable as deep links | OPEN | S | Settings provider indexes only Windows ms-settings |
| PRD-09 | (M) System verbs in search (lock, sign out, empty Recycle Bin, restart Explorer) | OPEN | S | system_power.rs has Sleep/Restart/Shutdown only |
| PRD-19 | (M) "Save as Quick Command" from terminal history | OPEN | S | None |
| PRD-31 | (M) Middle-click to close and drag to reorder taskbar tiles | OPEN | S | None (keyboard reorder now exists, VIS-13) |
| PRD-42 | (M) Favorites sidebar and recent locations in Stack | OPEN | S | None |
| PRD-43 | (M) "Open in Stack" from everywhere | PARTIAL | S | From search only. Missing from saved snips, Quick Command artifacts and Process Manager |
| PRD-46 | (M) Command palette for terminal and shell actions | OPEN | S | None |
| PRD-57 | (M) Theme import/export and accent sync | OPEN | S | None |
| PRD-62 | (M) Process row actions beyond "End task" | OPEN | S | End only |
| VIS-26 | (M) Stack breadcrumbs / path bar | OPEN | S | StackToolbar "/" separators. "..." is not interactive |
| VIS-37 | (M) Audio flyout lacks a mute toggle and auto-refresh | PARTIAL | S | No mute toggle. Manual Refresh button |
| PRD-18 | (M) Completion notification for long terminal commands | OPEN | M | Only the top-bar button animates |
| PRD-35 | (M) Metrics history and sparklines | OPEN | M | None |
| PRD-40 | (M) Compress, bulk rename, folder sizes | OPEN | M | Zip extract only |
| PRD-41 | (M) Deleted-items recovery browser / Recycle Bin choice | OPEN | M | Items are staged to stack-deleted (local_drop.rs:938) but there is no view or retention UI |
| PRD-49 | (M) Persistent speech history and quality controls | OPEN | M | Per-session only |
| PRD-52 | (M) Pin snip to screen and colour picker | OPEN | M | None |
| PRD-11 | (M) Text snippets / expansions | OPEN | M | None |
| PRD-15 | (M) Triggers and schedules for Quick Commands | OPEN | M | None |
| PRD-24 | (M) Virtual desktop awareness [in scope] | DONE | M | 2026-12-03: implemented in the ship-ready-daily-driver worktree (uncommitted): `virtual-desktops` topic, top-bar indicator, opt-in `taskbar.showAllDesktops`. Live smoke pending |
| PRD-29 | (M) Jump lists and recent files per app | OPEN | M | None |
| PRD-30 | (M) Taskbar progress and media thumbnail buttons | OPEN | M | No ITaskbarList3 |
| PRD-36 | (M) Weather / calendar events / world clock widgets | OPEN | M | Calendar is a month grid only |
| PRD-59 | (M) Start-with-Windows toggle | OPEN | M | No Run key or scheduled task code |
| PRD-61 | (M) Startup apps and services tabs in Process Manager | OPEN | M | None |
| VIS-20 | (M) Top-bar status icons are static (speaker does not reflect volume or mute) | OPEN | M | TopBarControls.svelte:72 static "speaker". Tray arrow "▾" :64 |
| VIS-23 | (M) Window previews / gallery have no motion | OPEN | M | No enter animation or crossfade |
| VIS-33 | (M) Settings is one long page (no left nav or cards) | PARTIAL | M | Sections split into files. No nav or cards |
| VIS-35 | (M) Process Manager has no graphs | OPEN | M | No sparklines or history |
| VIS-39 | (M) Quick Launch has no type-to-filter | OPEN | M | QuickLaunchPanelSurface unchanged |
| VIS-41 | (M) Snip overlay has no toolbar, loupe or size badge | OPEN | M | SnipOverlaySurface unchanged |
| PRD-38 | (M) Tabs and dual-pane in Stack | OPEN | L | Single location |
| PRD-53 | (M) Snip annotations, capture modes, history | OPEN | L | None |
| PRD-23 | (M) Zones / tiling layouts (FancyZones-lite) | OPEN | L | None |
| PRD-50 | (M) Optional local LLM integration | OPEN | L | None |
| WIN-23 | (M) Multi-monitor layout (planning code exists, unused) [in scope] | PARTIAL | L | 2026-12-03: the layout planner is now used for secondary strips (ship-ready-daily-driver worktree, uncommitted). The primary bars are still primary-monitor only. Live smoke pending |
| PRD-12 | (L) Emoji / symbol picker | OPEN | S | None |
| PRD-26 | (L) Show desktop / peek | OPEN | S | None |
| VIS-21 | (L) Pinned-folder rail is plain text chips | OPEN | S | No icons or mask fade |
| VIS-32 | (L) Search empty / loading / no-results states are thin | OPEN | S | Single empty state |
| VIS-40 | (L) Tray flyout icons are small, and there is no drag-to-promote | PARTIAL | S | 1rem icons. No drag promote |
| VIS-42 | (L) Snip preview actions are icon-only with no shortcuts | PARTIAL | S | aria-labels added. No visible labels or shortcuts |
| WIN-38 | (L) Power menu lacks lock, sign out and hibernate | OPEN | S | system_power.rs Sleep/Restart/Shutdown only |
| PRD-47 | (L) Broadcast input and SSH profiles | OPEN | M | None |
| VIS-28 | (L) Stack popup density and chrome | PARTIAL | M | Tokenised spacing. Same layout, no sidebar |
| VIS-34 | (L) Theme editor is raw (no preview, no contrast fix button) | PARTIAL | M | Hex removed (0 left). Still a text warning list only |
| VIS-38 | (L) Calendar lacks a Today button, week numbers and agenda | OPEN | M | Grid semantics fixed (VIS-15). Features absent |
| VIS-48 | (L) Loading skeletons missing in Command panel and System Info | PARTIAL | M | Skeleton used elsewhere |
| WIN-32 | (L) Autostart / shell registration | OPEN | M | None (same gap as PRD-59) |
| WIN-42 | (L) Auto-hide bars | OPEN | M | No ABM_SETAUTOHIDEBAR |
| PRD-54 | (L) Screen recording (GIF/MP4) | OPEN | L | None |
| BB-02 | Big bet: launcher extension SDK | PARTIAL | L | Declarative JSON plugins only. No script/stdio extensions or capability prompts |
| BB-05 | Big bet: voice-first shell control | PARTIAL | L | Fixed grammar only. No wake word, parameters or spoken confirm |
| BB-03 | Big bet: shell-wide activity timeline | OPEN | L | None |
| BB-04 | Big bet: local AI copilot | OPEN | L | None |
| BB-06 | Big bet: tiling-aware taskbar | OPEN | L | None |
| BB-07 | Big bet: Peek everywhere | OPEN | L | None |
| BB-08 | Big bet: status-bar widget platform | OPEN | L | None |
| BB-09 | Big bet: unified notification / activity center [in scope] | PARTIAL | L | 2026-12-03: ship-ready-daily-driver worktree (uncommitted) adds a unified center for toasts and Quick Command completions. No activity timeline. Live smoke pending |
| BB-10 | Big bet: declarative, Git-synced config | OPEN | L | None |
| BB-11 | Big bet: theme packs and dynamic themes | OPEN | L | None |
| BB-12 | Big bet: smart clipboard transform actions | OPEN | L | None |
| BB-13 | Big bet: developer cockpit (repos, PRs, CI) | OPEN | L | None |
| BB-14 | Big bet: focus sessions | OPEN | L | None |

## Tests, build & cleanup (53)

| ID | Item | Status | Effort | What is left |
|---|---|---|---|---|
| FE-44 | (H) Many node tests assert on component source text | PARTIAL | M | Component tests grew. About 140 tests/*.test.mjs still read source files |
| TST-02 | (H) Tests parse Rust source with hand-written brace matching | PARTIAL | M | Centralised in tests/support, still lexical |
| TST-01 | (H) Most node tests check source text with regex, not behaviour | PARTIAL | L | text-ratchet gate stops new ones. Ratio not remeasured |
| FE-06 | (M) Multi-kilobyte single-line templates | PARTIAL | S | Still in CommandRunTranscript.svelte (transcriptLine snippet), GitDiffView, StackConfirmDialog, StackMarkdownPreview |
| FE-36 | (M) Circular imports in the theme modules | OPEN | S | themes.js <-> themePersistence/themePalette/themePreview |
| FE-39 | (M) Experiments and dead code in src/ and the repo root | PARTIAL | S | p03 experiment, searchCatalog, taskbarDiagnostics, loading-spinner-concepts.html remain |
| CI-05 | (M) Repo-local rustc wrapper is mandatory for every cargo command | OPEN | S | .cargo/config.toml `rustc-wrapper = ".local/rustc-build-script-wrapper.exe"` |
| CI-06 | (M) Dependency scanning lacks license/ban checks | PARTIAL | S | Dependabot + npm audit + rustsec present. No cargo-deny (no deny.toml) |
| BLD-04 | (M) build.rs writes generated files into the source tree | PARTIAL | S | Write-if-changed + CI drift check. Still writes tracked permission/capability files |
| BLD-08 | (M) No JS/TS/Svelte lint or format tooling | OPEN | S | No eslint, prettier or .editorconfig |
| HYG-02 | (M) Third-party Everything SDK binaries tracked in git | OPEN | S | 53 files under .local tracked |
| HYG-05 | (M) Root markdown sprawl | OPEN | S | 25 tracked root .md files |
| HYG-06 | (M) Duplicate agent-instruction files and a skills submodule | OPEN | S | 11 files in .github/instructions. .rust-skills submodule |
| DX-01 | (M) Onboarding depends on a personal toolchain quirk | PARTIAL | S | bootstrap script has no -Check mode. Wrapper still mandatory (CI-05) |
| RS-47 | (M) Duplicated helpers (wide-string conversion and others) | OPEN | S | 22 to_wide/wide helper definitions. No shared win module |
| TST-11 | (M) No coverage measurement in CI | PARTIAL | S | vitest coverage script only. No cargo llvm-cov, not in CI |
| TST-05 | (M) Test files named after plan phases | PARTIAL | M | About 21 phase/red-named files remain (for example stackGitPanelRedContract.test.mjs) |
| TST-16 | (M) Rust integration tests compile modules via `#[path]` and nested cargo | OPEN | M | No src-tauri/src/lib.rs |
| BLD-07 | (M) Rust formatting config missing | PARTIAL | M | fmt/clippy in CI. No rustfmt.toml or .git-blame-ignore-revs |
| RS-50 | (M) Rust tests assert on production source text | PARTIAL | M | About 17 source-scrape sites. IPC guards use syn |
| RS-52 | (M) No benchmarks | PARTIAL | M | perf_baseline + profile.perf. No criterion/divan benches |
| RS-46 | (M) God files mix commands, native code, state and tests | OPEN | L | Files grew: stack_popup.rs 4358, git_status.rs 4606, appbar.rs 4180, speech_runtime.rs 4116 lines |
| RS-49 | (M) Rust internals use `Result<_, String>` everywhere | OPEN | L | IpcError only at the command boundary |
| DX-07 | (M) Huge single files hurt review | PARTIAL | L | Same as RS-46. Terminal surface was split |
| FE-08 | (L) lib/ vs features/ layering is inconsistent | PARTIAL | S | lib/stackPopup.ts still large and imported by about 20 feature files |
| FE-40 | (L) Dependency version hygiene | PARTIAL | S | Loose ranges for melt, vite, plugin-svelte and tauri api |
| FE-45 | (L) Surface identity defined in two places | PARTIAL | S | lib/shellSurface.ts and ipc/surfaces.ts |
| FE-48 | (L) tsconfig could be stricter, and Node types leak into browser code | OPEN | S | tsconfig.json:14 types node. No noUncheckedIndexedAccess |
| FE-51 | (L) No lint/dead-code tooling (ESLint, knip, madge) | PARTIAL | S | return-in-finally fixed. No tool configs |
| IPC-15 | (L) Build script writes hundreds of tracked generated files | PARTIAL | S | Reads JSON, but still writes permissions/autogenerated and capabilities/generated |
| IPC-28 | (L) Event-name constants scattered across files | OPEN | S | 31 Rust `*_EVENT` consts outside contracts.rs |
| IPC-29 | (L) Dead / unreachable IPC calls | PARTIAL | S | TextEditorProjectionExperiment.svelte invokes unregistered p03 commands |
| IPC-31 | (L) Command naming is inconsistent | OPEN | S | Unchanged |
| BLD-06 | (L) `npm run build` mixes checks with bundling | OPEN | S | package.json:12 |
| BLD-10 | (L) Experiments ship in the main build graph | OPEN | S | src/p03-experiment.ts, p03-experiment.html, vite.p03-experiment.config.ts, snip-* bins |
| BLD-11 | (L) Front-end bundle chunking and size budget | OPEN | S | manualChunks covers the editor only. No visualizer or budget |
| HYG-07 | (L) Unrelated codex-install.sh at the repo root | OPEN | S | Still tracked |
| HYG-10 | (L) Generated files cause worktree churn | PARTIAL | S | Same cause as BLD-04. CI drift check exists |
| DX-02 | (L) npm script surface is confusing | PARTIAL | S | test:search alias and p03:experiment remain |
| DX-03 | (L) validate runs serially | PARTIAL | S | --fast exists. Still serial |
| DX-05 | (L) No debugging guide for Rust + WebView2 | OPEN | S | None |
| DX-06 | (L) Env-var feature flags are undiscoverable | OPEN | S | No central env module |
| WIN-40 | (L) Dead code and env-gated paths | OPEN | S | Explorer suppression v2 env flag. Unconditional aes-gcm (Cargo.toml:25). Temp/opencode sink (snipping/escape.rs:568) |
| CI-07 | (L) Workflow hardening | PARTIAL | S | Actions pinned by tag, not SHA (windows-ci.yml:29-34) |
| FE-54 | (L) Hand-rolled context menus instead of the ui/Menu kit | PARTIAL | M | ContextMenu.svelte still used by about 7 surfaces |
| IPC-30 | (L) Mixed IPC argument conventions | OPEN | M | Unchanged |
| IPC-32 | (L) About 45 near-identical show/hide commands | OPEN | M | Still about 19 show_/hide_ panel commands |
| RS-48 | (L) Legacy search code compiled only for tests | OPEN | M | search_sources.rs cfg(test) modules |
| VIS-36 | (L) Command panel markup is dense | PARTIAL | M | Split into files. Long single lines remain |
| VIS-52 | (L) `!important` footprint | PARTIAL | M | 24 in TerminalPanelSurface.css. No @layer vendor |
| VIS-53 | (L) CSS architecture: global files and `:global` everywhere, no layers | OPEN | M | No @layer in src |
| TST-14 | (L) Flaky test risks (real timers, broad waitFor) | PARTIAL | M | Fake timers in about 24 files. waitFor use not re-audited |
| DX-04 | (L) No per-surface dev playground | OPEN | M | None |

## Blocked on user (3)

| ID | Item | Status | Effort | What is left |
|---|---|---|---|---|
| HYG-01 | (H) 652 MB ONNX model and other large blobs remain in local git history | OPEN | M | Owner must delete the old local branches and run gc. Not fixable in-tree |
| SEC-11 | (M) Windows app manifest and code signing | PARTIAL | S | Manifest done (src-tauri/windows/app.manifest: supportedOS, PerMonitorV2, longPathAware, embedded via build.rs:483-486). Left: code-signing certificate / secrets (release.yml signing is optional). 2026-12-03: the PFX import pipeline is ready in the ship-ready-daily-driver worktree (uncommitted); still blocked on a certificate |
| HYG-08 | (L) Branch, worktree and stash sprawl (local only) | OPEN | S | Owner cleanup of about 79 branches, 7 worktrees and 14 stashes |

## Newly completed since the previous recheck (30, committed)

- WIN-10: native_release.rs:9-12,32 `release_bounded` (3 tries, 25 ms pause), used by windows_key_hook.rs, snipping/escape.rs, snipping/foreground.rs, task_windows/native_hooks.rs.
- WIN-11: windows_key_hook.rs:1032-1040 Search hook on its own thread. :1118 `watch_hook_liveness` reinstalls a dead hook.
- WIN-12: windows_key_hook.rs:492,521,2294-2319 WM_HOTKEY fallback gated by foreground_privilege.rs:105-126 (TokenIntegrityLevel).
- WIN-24: webview_recovery/mod.rs:449-464 `add_ProcessFailed` handler, capped reload (:109-151) and browser-exit relaunch (:176).
- WIN-33: speech_clipboard.rs:550-656 snapshot and conditional restore. speech_target.rs:67,107 modifier release, :118-125 integrity-level check.
- WIN-34: stack_popup/reparse.rs:14-16 cloud reparse tag classified. file_ops.rs:430-431 recall attributes. Copy, verify, then delete for cross-root moves.
- WIN-35: no production permanent-delete or recycle path. file_ops.rs:1090-1104 `delete_path` is `#[cfg(test)]`. The user delete stages items (local_drop.rs:938 `stage_deleted_items`).
- WIN-36: atomic_file.rs:3,78 (sync_all, then write-through replace), used by settings.rs:1501, ui_state.rs:339, pins.rs:105, popup_window.rs:654.
- RS-45: same shared `atomic_file::write_atomic` helper as WIN-36.
- RS-39: search_sources/everything_ffi.rs:12,702 REQUEST_HIGHLIGHTED_FILE_NAME (0x2000) requested.
- SEC-02: everything_ffi.rs:190-200 user-writable DLL locations must pass WinVerifyTrust and be pinned to the voidtools signer (:256-361). LoadLibraryEx search flags at :547-552.
- SEC-05: shell_paths.rs:109-116 AssocIsDangerous. :150-182 UNC and device paths rejected before any probe.
- SEC-06: system_tray.rs:647-668,733-760 tray owner must be `<windir>\explorer.exe` and own Shell_TrayWnd before VM_WRITE.
- SEC-07: process_manager.rs:557-572 protected-name list and :1104-1117 IsProcessCritical refusal.
- SEC-10: process_manager.rs:1194-1200 command line masked via `diagnostics::mask_command_line` before it leaves the builder.
- SEC-12: scripts/register-notification-identity.ps1:3,21-46 `-Unregister` removes certificates and the package.
- SEC-14: snipping/escape.rs:40 listener starts hook-free and acquires the hook per snip generation (runtime.rs:546).
- SEC-15: tests/securityBuildConfig.test.mjs:225-241 asserts that Cargo.lock resolves wry to the vendored path package.
- BLD-05: same lock assertion as SEC-15.
- VIS-11: ui/tokens.css:202-222 and app.css:1389-1479 split prefers-contrast from forced-colors, with HighlightText on accents.
- VIS-13: lib/keyboardReorder.ts:8-12 Alt+Shift+Arrow reorder, used by topBarPins, topBarControlOrder and taskStrip.
- VIS-14b: features/terminal/terminalXtermSupport.ts:10,21,29 screenReaderMode follows the shell preference.
- VIS-15: CalendarPanelSurface.svelte:130-146 grid/row/columnheader/gridcell roles, day labels, aria-current=date.
- VIS-16: ProcessManagerSurface.svelte:509-542 columnheader wrappers with aria-sort, and the button inside only sorts.
- VIS-17: TaskGroupView.svelte ariaCurrent on active window and group. BottomBar.css active accent pill (`.task-button-active::after`).
- VIS-22: BottomBar.css has 0 hex/rgba literals, a token radius and an active pill.
- VIS-24: features/stack-browser/StackDetailsGrid.svelte:35,93-132 grid with div rows, aria-selected and gridcells (no button rows).
- VIS-25: StackPopupSurface.css has 0 hex literals. Real shell icons came earlier.
- VIS-27: ui/tokens.css:155-157 `--js-git-*` tokens. StackPopupSurface.css, StackGitPanel.css, ThemeEditor.svelte and StackConfirmDialog.svelte have 0 hex.
- FE-53: App.svelte:83 + lib/contextMenuPolicy.ts allow the native menu in text inputs and editable regions.

## Commit claims that only partly hold in source

- 54e0349 "Token-based colors": VIS-44 speech orb still has `#335371` and a `#c0d8e7` fallback (SpeechIndicatorSurface.svelte:236,257). TopBar.css:302,481 still hard-code `#ff3b4f` and `#22c55e`.
- 54e0349 security hardening "snipping": the snip Escape hook is now scoped (SEC-14), but snip clipboard writes still lack the history/cloud exclusion formats (SEC-13 partial).
- 54e0349 "git filter guards": filters are neutralised only on automatic reads. There is no trust prompt, and user-triggered git still runs hooks and credential helpers (SEC-03 stays partial).
- 54e0349 removed the Google font CSS files, but the Google origins remain in both CSPs (SEC-09).
- f0491a0 "Removed the dead permanent-delete path (WIN-35)": holds. Production has no delete-to-Recycle path at all, and deletes are staged. The original Recycle-to-permanent risk is gone, but there is no Recycle Bin option (see PRD-41).
- Every other claim in f0491a0 (WIN-10/11/12/24/34/36) holds in source.
