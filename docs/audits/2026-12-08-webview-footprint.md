# Audit: WebView2 process count and memory footprint (2026-12-08)

Question: JasonShell spawns many `msedgewebview2.exe` processes. Which ones are necessary, and how far can the count and memory be cut?

Short answer: the tree is already lazier than it used to be. In 2026-11 all 17 windows were eager, costing about 1.06 GiB. About half of today's footprint is still discretionary: 4 prewarmed windows that are never torn down, 8 lazy windows that are kept alive forever once opened, and one GPU process that is the single largest consumer. Nothing in the app tells WebView2 that a hidden window is hidden, so the runtime's own memory-saving machinery never engages. Realistic idle target: roughly 0.8-1.0 GB private, down from about 1.5 GB, with no feature removed.

Method: a live process snapshot of the user's installed release build, plus three read-only source lanes (window inventory, WebView2 runtime levers, frontend per-renderer weight). Every source claim has a file:line. Nothing was profiled at runtime. Savings are estimates unless marked measured.

---

## 1. What is running right now (measured)

Snapshot taken 2026-12-08 at about 23:10 from the installed build at `%LOCALAPPDATA%\JasonShell\jason-shell.exe` (PID 36156). The WebView2 user data folder is `%LOCALAPPDATA%\com.jnev1.jasonshell\EBWebView`. Runtime 158.0.4370.61.

| Process type | Count | Private MB | Notes |
|---|---|---|---|
| `jason-shell.exe` host | 1 | ~141 (working set) | plus watchdog (9 MB) and snip clipboard owner (28 MB) |
| WebView2 browser | 1 | 67 | one shared environment for all windows (good) |
| **GPU process** | 1 | **~500-550** | the largest single consumer (497 in one sample, 552 in another) |
| **Renderer** | **15** | 890 total (33-186 each) | **one per live window** |
| Network and storage utilities | 2 | 22 | fixed |
| Crashpad | 1 | 3 | fixed |
| **Total WebView2 tree** | 20 | **about 1.5 GB private**, 1.95 GB working set | |

The screenshot's "18 descendants" matches this tree. (The first summary said 16 renderers; a recount gives 15.)

### Mapping the 15 renderers to windows (by start time, inferred)

| Start | Count | Most likely windows | Why it exists |
|---|---|---|---|
| 22:44:17 | 6 | `top-bar`, `bottom-bar`, `search-panel`, `context-menu-overlay`, `speech-indicator`, `quick-command-notification` | eager at startup |
| +21.7 to +25.1 s | 4 | `stack-popup`, `command-panel`, `task-preview`, `task-gallery` | **idle prewarm**, never torn down |
| +28.9 s | 1 (123 MB) | unidentified; probably a surface opened or restored at startup | **open question** |
| 22:50 to 23:09 | 4 (one is 186 MB) | panels the user opened | kept alive or waiting for the 10-minute teardown |

Secondary-monitor bars are off by default (`settings.rs:678`). Snip windows are destroyed when the snip session ends (`snipping/coordinator.rs:1435`, then `snipping/native.rs:406`). Neither was in play.

The cost model, measured earlier in [tier3-windows](../performance/2026-11-24-tier3-windows.md):
- The first window costs about 160-210 MiB.
- Each further window costs about 50 MiB.
- Destroying a window returns about 44 MiB within 8 s.
- A lazy first open takes about 145-250 ms.

In the live tree a typical hidden renderer is 33-45 MB private. The heavy ones (63-186 MB) are surfaces holding data.

---

## 2. Which windows are necessary

Window lifecycle policy lives in `src-tauri/src/lazy_windows/policy.rs`:
- `IDLE_TEARDOWN_MS = 600_000` at `:25`.
- `IDLE_TEARDOWN_LABELS` at `:61-69`.
- `PREWARM_LABELS` at `:77-86`.

The eager builders are in `src-tauri/src/shell_windows.rs:126-165` and `quick_command_notification.rs:80`. The lazy specs are in `shell_windows.rs:264-388`.

| Window | Today | Necessary always-on? | Verdict |
|---|---|---|---|
| `top-bar`, `bottom-bar` | eager | **Yes**: always visible | keep |
| `search-panel` | eager | **Yes**: hotkey latency is the product | keep |
| `terminal-panel` | lazy, kept alive | Yes once opened: it holds live PTY sessions | keep (trim heap, see §4) |
| `context-menu-overlay` | eager | No: used only on right-click | make lazy with teardown (~50 MB, first right-click about 150 ms slower) |
| `speech-indicator` | eager | No: used only while dictating | make lazy (~50 MB) |
| `quick-command-notification` | eager | No: used only after a command finishes | make lazy (~50 MB) |
| `task-preview`, `task-gallery` | **prewarm**, kept alive | No: hover surfaces | drop the prewarm and add to idle teardown (~100 MB). Teardown veto arms already exist for them (`lazy_windows.rs:841-842`), so this was designed and then left off |
| `stack-popup`, `command-panel` | **prewarm**, kept alive | No | drop the prewarm (~100 MB). A first open costs about 160-250 ms |
| `network-card` | lazy, kept alive | Probably not | add to teardown if stateless (~50 MB; `network_card.rs` not verified) |
| `settings-panel`, `process-manager` | lazy, kept alive | No, but they hold UI state | teardown only after state persistence exists (70-190 MB) |
| 7 stateless flyouts | lazy, 10-minute teardown | Already right | shorten the timer to 2-3 minutes (the constant at `policy.rs:25` has no setting or env override) |

**Verdict:** a minimal idle set is **3 windows** (two bars and search). Today it is 6 eager windows plus 4 permanent prewarms, plus whatever the user has touched.

---

## 3. Runtime levers: WebView2 is never told that a window is hidden

### WV2-01 (High): hiding a window leaves the WebView2 controller "visible"

- `WebviewWindow::hide()` only hides the HWND (`tauri-2.10.3/src/webview/webview_window.rs:1933` then `tauri-runtime-wry/src/lib.rs:3359`).
- `controller.SetIsVisible` is called only at creation and in wry's own `set_visible` (`src-tauri/vendor/wry/src/webview2/mod.rs:546,1478`). JasonShell never calls it. wry's subclass proc does not handle `WM_SHOWWINDOW`.
- **Why it matters:** with `IsVisible` true, Chromium may keep compositor resources, timers and raster tiles alive for about 10 hidden surfaces. `IsVisible(false)` is the documented precondition for `TrySuspend`, and it is the main signal WebView2 uses to drop GPU and renderer memory.
- Fix: call `SetIsVisible(false/true)` around lazy-window hide and show, through `with_webview`. `webview_recovery/mod.rs:452-489` already does controller access this way. A vendored-wry `WM_SHOWWINDOW` patch would also work. **Exclude the bars**: the earlier blank-on-hide/show defect is in `docs/archive/root-plans-2026/fullscreen-blank-scout.md`.
- Saving: 0-100+ MB across the GPU and renderers (low confidence). It also unlocks WV2-02 and WV2-06.

### WV2-02 (Medium): memory APIs exist and are unused

- The vendored wry already wraps `ICoreWebView2_19::SetMemoryUsageTargetLevel` (`vendor/wry/src/webview2/mod.rs:1732-1741`, public trait `lib.rs:2314,2338`). `TrySuspend`, `Resume` and `IsSuspended` are in the webview2-com 0.38.2 bindings. Nothing in `src-tauri/src` calls any of them (grep: none).
- Plan:
  - Set `LOW` about 60 s after a kept-alive lazy window is hidden. The lazy idle timer is at `lazy_windows.rs:717-755`.
  - Set `NORMAL` and call `Resume()` on the open path, before the pending payload is replayed.
- Use `TrySuspend` only for `settings-panel`, `process-manager`, `command-panel` and `stack-popup`. **Never** suspend the bars, search, terminal, task-preview or gallery, quick-command-notification or snip windows: suspended pages do not run timers or receive events.
- Saving: about 30-80 MB total from LOW. A little more from suspend.

### WV2-03 (Medium, high risk): consolidating renderers with `--renderer-process-limit=N`

- All windows share one origin and one environment, so Chromium *can* co-host them. A limit of 4 might remove about 11 processes and 150-250 MB (low-medium confidence; WebView2 158 must be measured).
- Traps:
  1. Custom args **replace** wry's defaults (`vendor/wry/src/webview2/mod.rs:296-329`). You must re-include `--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection --autoplay-policy=no-user-gesture-required`, and keep a single `--disable-features` list.
  2. Every webview in the environment must pass **identical** args, or creation fails. That covers `shell_windows.rs`, `snipping/native.rs`, `observability.rs` and the examples, so it needs one shared helper.
- Trade-off:
  - One renderer crash or hang takes down every co-hosted surface. `webview_recovery/policy.rs:8-23` budgets recovery per window.
  - A busy surface, such as a terminal output burst, janks the bars it shares a main thread with.
- `--process-per-site` (one renderer for all windows) saves the most and has the highest risk: **reject**.

### WV2-04: the GPU process (about 500 MB, the biggest single item)

- Mostly a fixed cost plus a per-surface cost for compositor and raster. The split has not been measured.
- Frontend contributors whose locations are confirmed and whose impact is suspected:
  - Large blur filters: `IslandPanelSurface.svelte:631,720,729` and `TopBarIslandPill.svelte:511`.
  - Animated blur plus a permanent `will-change`: `BottomBar.css:253,294-307`.
  - `will-change`: `WeatherRadar.svelte:393`.
  - `backdrop-filter`: `StackGitPanel.css:437`.
- WV2-01 is probably the biggest GPU lever, because hidden-but-"visible" surfaces keep their compositor state.
- Flags:
  - `--disable-gpu` and `--disable-gpu-compositing` are high risk: CPU cost, broken transparency and effects.
  - `--disable-features=CalculateNativeWinOcclusion` would likely *raise* memory.
  - `--force-gpu-mem-available-mb` is very low confidence and needs measuring.

### WV2-05 (Low): cheap toggles

Tracking prevention is on by default (`webview2-com/src/options.rs:73`). Spare renderer and background networking are also on. Turning them off saves less than 5-30 MB. Do it only together with WV2-03's argument helper.

### WV2-06 (Low): the measurement harness doesn't match production

`src-tauri/examples/window_memory_harness.rs` builds 360x430 windows. Its GPU numbers don't represent the transparent, bar-sized real surfaces. It needs per-process-type reporting and the flags `--set-invisible`, `--memory-target low` and the env args (see §6).

---

## 4. Frontend weight per renderer (secondary lever)

The per-window baseline is mostly Chromium plus V8. App code is not the main cost. Confirmed:

- Every window loads the same `index.html`:
  - a 301 KB entry chunk;
  - 66 KB of global CSS (34 theme blocks, `src/app.css:150+`);
  - a 152 KB theme palette generator (`componentThemeSlots.ts` and `themePalette.ts`).
- Lazy-loading the inactive themes saves about 1-4 MB per renderer, so about 15-60 MB across the tree.
- `src/lib/surfaceLoader.ts` is a true per-surface dynamic import. xterm (480 KB), the stack editor (367 KB) and maplibre (1.6 MB) load only where they are used. Good.
- State feeds go to per-subscription channels. Every window still receives the full `ui-state` snapshot on each commit, which is IPC fan-out (CPU) rather than memory.
- Idle timers are mostly gated on visibility. The exceptions are two 1-second clocks that never pause and only need minute precision: `TopBarClock.svelte:18` and `SecondaryTaskStrip.svelte:72`. This is CPU and wakeups, not memory.
- **Heavy renderer suspects** (the 123 and 186 MB ones; unverified, needs a heap snapshot):
  - Terminal: `scrollback: 8000` with the DOM renderer (`src/features/terminal/terminalXtermSupport.ts:19`), plus a replay log (`TerminalPaneRuntime.svelte.ts:381`, cap not verified).
  - The Stack icon cache (`src/lib/stackIconCache.ts`, bounds not read).
- Task gallery image retention is bounded and cleaned up (`TaskGallerySurface.svelte:440,474,524`).

---

## 5. Ranked plan

| # | Change | Est. saving | Risk | Latency cost |
|---|---|---|---|---|
| 1 | Remove all 4 prewarms; add `task-preview`, `task-gallery`, `stack-popup`, `command-panel` and `network-card` to idle teardown | **~200-250 MB, 4-5 processes** | Low | First open about 150-250 ms |
| 2 | Make `context-menu-overlay`, `speech-indicator` and `quick-command-notification` lazy, with teardown | **~150 MB, 3 processes** | Medium (each caller must tolerate an absent window; unverified for speech and context menu) | First use about 150 ms |
| 3 | `SetIsVisible(false)` on hide plus `MemoryUsageTargetLevel=LOW` after 60 s hidden, for non-bar windows | ~30-180 MB (GPU and renderers) | Low-medium | Slightly slower first paint after reopen |
| 4 | Shorten the flyout teardown from 10 minutes to about 2-3 minutes; make it a constant you can tune | 50-150 MB in real use | Low | More cold opens |
| 5 | Trim the GPU-heavy CSS (island blurs, permanent `will-change`, animated blur) | tens of MB on the GPU | Low | none |
| 6 | Terminal scrollback 8000 to about 2000 and cap the replay log; check the icon cache bounds | tens of MB on the terminal renderer | Low | less history |
| 7 | Persist state, then tear down `settings-panel` and `process-manager` | 70-190 MB | Medium-high (new persistence) | about 250 ms Settings open |
| 8 | `--renderer-process-limit=4` through one shared args helper | ~150-250 MB, about 11 processes | **High** (crash blast radius, jank) | none |
| -- | Shared flyout window, `--process-per-site`, `--disable-gpu*` | -- | rejected | -- |

Items 1-3 alone take idle from about 1.5 GB to about **0.9-1.1 GB**. The renderer count at idle drops from 10 (before the user touches anything) to **3**.

---

## 6. Issues and why they matter

1. **Prewarmed windows are permanent** (`policy.rs:71-86`). The prewarm buys about 150 ms on a first click and costs about 200 MB forever. The policy comment says they must never be stateless flyouts, so they are never reclaimed. This is the largest no-risk cut.
2. **Hidden windows are invisible only to the OS, not to WebView2** (WV2-01). Every memory-saving feature in WebView2 keys off the controller's visibility, so today the runtime treats about 12 hidden surfaces as on screen. This also likely inflates the GPU process.
3. **Kept-alive windows have no ceiling.** Opening Settings, Process Manager, network card, terminal, stack, command panel, preview and gallery once means about 8 x 50 MB stays forever.
4. **The tuning knobs are compile-time constants** with no setting or env override (`policy.rs:25`, static slices). The cost/latency trade-off can't be tested without a rebuild.
5. **Measurement gap:** the harness doesn't model GPU cost for real surfaces or per-process-type breakdowns. Without that, lever #3, #5 and #8 savings stay estimates.

---

## 7. Validation required before and after changes

- Extend `scripts/perf-window-memory.mjs` / `window_memory_harness.rs`:
  - report a per-process-type split (browser, GPU, renderer, utility);
  - add `--set-invisible` and `--memory-target low`;
  - pass `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS` through the env (already inherited at `perf-window-memory.mjs:58`);
  - run with N=1, 2 and 4 renderer limits.
- Mock-runtime coverage of the new teardown and lazy labels in `lazy_windows/glue_tests.rs`. Unit tests on the policy partitions.
- Live Tauri smoke (needs consent): idle private bytes after 5 minutes, first-open latency per newly lazy label, and right-click, dictation and quick-command flows with their windows absent.
- Heap snapshots of the 123 MB and 186 MB renderers (remote debugging via `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9222`, as `scripts/lib/liveE2e.mjs:65` does).

## 8. Open questions

- Which surface owns the unidentified 123 MB renderer created 29 s after startup?
- Do `speech_runtime` and the context-menu overlay callers tolerate an absent window? So far only `get_webview_window` lookups were seen.
- Are `network_card` and `process_manager` stateless?
- Is the `observability.rs:353` "main" webview built in release?
- Does WebView2 158 honour `--renderer-process-limit`? Does `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS` append to or replace the options value?

## 9. Resolution notes (2026-12-09)

- Item 3 shipped: `SetIsVisible(false)` 2 s after a lazy window is hidden and `MemoryUsageTargetLevel` LOW after 60 s, restored before every open replays (`lazy_windows.rs`, `policy.rs` `INVISIBLE_LABELS`/`LOW_MEMORY_LABELS`). Excluded from invisible: bars and search (not lazy), terminal, stack-popup, command-panel (LOW only), speech indicator and Quick Command banner. `TrySuspend` was not used. Live effect on memory is unmeasured.
- Item 7 partly shipped: `process-manager` is torn down when idle (veto: running telemetry). `settings-panel` is not: unsaved shortcut and theme drafts live only in the renderer, with no persisted copy and no Rust-side dirty signal, and the once-per-boot Welcome landing would repeat after a rebuild. A safe version needs a renderer-to-Rust dirty command (ACL, bindings) plus a Rust-held landing flag.
- Harness: `--set-invisible`, `--memory-target`, `--renderer-limits` and a per-process-type split were added (section 7); not run live.
