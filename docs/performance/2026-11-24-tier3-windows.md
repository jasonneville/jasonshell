# Tier 3 item 2: hidden-window memory and first-open latency (2026-11-24)

Question: what does JasonShell's eager creation of 17 hidden webview windows cost, what does lazy creation save, what does a lazy first open cost in latency, and does a single shared flyout window beat lazy creation?

## How this was measured

- Harnesses (cargo examples, never part of the shell): `src-tauri/examples/window_memory_harness.rs` (memory) and `src-tauri/examples/lazy_window_native.rs` (latency and lifecycle), driven by `scripts/perf-window-memory.mjs` and by direct invocation.
  - **Build with the embedded frontend.** A plain `cargo build --example ...` is a dev build, and a dev build's `generate_context!` points windows at `devUrl` (`http://localhost:1420`), not at `dist`. The first measurement of this study was taken that way and measured windows showing a connection-error page (about 495 MiB for 17 windows). It was discarded. The numbers below use the custom protocol, so each window loads the real built frontend:
    `npm run build`, then `cargo build --manifest-path src-tauri/Cargo.toml --features tauri/custom-protocol --example window_memory_harness --example lazy_window_native` (`CARGO_INCREMENTAL=0`), then `node scripts/perf-window-memory.mjs --reps 3 --exe <copy of the exe> --out <json>`. Copying the exe keeps a later cargo build from replacing a running harness.
  - Memory harness: a fresh standalone process per run creates N hidden windows (real shell labels, in `create_shell_windows` order, builder settings copied: undecorated, always-on-top, skip-taskbar, shadow and transparency per label, dark theme, `visible(false)`).
  - Isolation: no AppBar, no keyboard/mouse hooks, no tray, no taskbar integration, no IPC handlers (every renderer command rejects: the "absent IPC" case, so surfaces boot and mount but show no data). Each run uses its own temp WebView2 user-data directory, deleted afterwards. After every run the driver checked that no process whose command line contains that directory survived (32 of 33 runs clean; one single-window run still showed 3 processes 1.5 s after exit, and none existed when checked later) and counted `jason-shell.exe` processes before and after the whole session: 0 and 0. The shell was never started. It kills only its own child on timeout (never needed).
  - Sampling: after every window reports `PageLoadEvent::Finished` the harness waits 8 s ("settled"), samples, waits 8 s more ("resampled") and samples again. A sample is the sum of `PrivateUsage` (private commit, `GetProcessMemoryInfo`) over the harness process plus all descendants (the WebView2 `msedgewebview2.exe` tree), found through a ToolHelp snapshot; the harness's own `conhost.exe` is excluded. The table uses the resampled value. With the real frontend the first sample is higher than the second (17 windows: 1245 then 1060 MiB, median): memory is still being released in the first seconds, so a shorter settle overstates.
- Latency harness: `lazy_window_native` includes the PRODUCTION `shell_windows.rs` by path (`build_lazy_window`, `create_shell_windows`), creates the five eager windows as the shell does, waits 5 s, then for each label creates the lazy window from a `run_on_main_thread` closure inside the real event loop, hidden, and waits for the real renderer (`App.svelte` -> surface -> `surface_ready`, named by label and instance id) before destroying it and doing the same again for the same label. It never shows a window, uses `WEBVIEW2_USER_DATA_FOLDER` pointing at a temp directory (the production builder sets no data directory), has no AppBar/hooks/tray/registry glue and a stand-in `surface_ready` command with the same wire shape. All waits are bounded, so a deadlock would be reported, not hang.
- Machine: AMD Ryzen 7 5800X3D, 31.9 GB RAM, Windows 10 Home 10.0.19045, WebView2 Runtime 158.0.4370.33, dev-profile (unoptimized) host binaries. Three repetitions per memory scenario; seven per latency label.
- Numbers are MiB of private bytes of the whole tree.

## Memory results

| Scenario | Windows | Runs (MiB) | Median | WebView2 share | Host process | Processes |
|---|---|---|---|---|---|---|
| host process only (no window) | 0 | 2 / 2 / 2 | 2 | 0 | 2.5 | 1 |
| one bar | 1 | 214 / 208 / 209 | 209 | 204 | 6.0 | 7 |
| two bars (always needed) | 2 | 260 / 284 / 260 | 260 | 253 | 6.8 | 8 |
| first 6 of today's 17 | 6 | 492 / 472 / 477 | 477 | 464 | 13.0 | 12 |
| first 12 | 12 | 805 / 790 / 811 | 805 | 785 | 20.1 | 18 |
| all 17 (today's eager shell) | 17 | 1061 / 1060 / 1047 | 1060 | 1029 | 31.8 | 23 |
| decided eager set (2 bars, search, context menu, speech indicator) plus audio panel | 6 | 478 / 479 / 484 | 479 | 460 | 18.4 | 12 |
| audio panel alone | 1 | 164 / 163 / 163 | 163 | 157 | 5.7 | 7 |
| terminal panel alone | 1 | 165 / 160 / 164 | 164 | 159 | 5.7 | 7 |
| stack popup alone | 1 | 166 / 169 / 171 | 169 | 163 | 6.1 | 7 |
| 17 windows, then 15 destroyed (keep 2): before | 17 | 1070 / 1062 / 1080 | 1070 | 1039 | 31.4 | 23 |
| same, 8 s after destroying 15 | 2 | 411 / 412 / 422 | 412 | n/a | n/a | 8 |

Derived:

- The first window costs about 160 to 210 MiB (browser, GPU, utility and renderer processes plus one V8 context; a bar costs more than a flyout because its surface is larger).
- Every further window costs about 50 MiB and adds processes: (1060 - 209) / 16 = 53 MiB per window for the 17-window set, (805 - 209) / 11 = 54 MiB for 12. WebView2 gives windows their own renderer processes (7 processes at one window, 23 at 17).
- Today's 17 eager windows cost about 1.06 GiB at idle. The two bars alone cost 260 MiB. The decided eager set (five eager windows plus one more stand-in; the sixth eager window, `quick-command-notification`, is created separately) costs about 480 MiB: a saving of about 580 MiB (55 percent) against today at idle. Opening all 12 lazy windows brings the tree back to roughly today's 1.06 GiB, so the win is the idle and light-use footprint, not the worst case.
- Per-surface weight barely differs without IPC data (163 to 169 MiB alone), so about 50 MiB per window is a floor for data-bearing surfaces (terminal output, stack listings and process tables add their own heap).
- Host-side Rust state is small (about 1.7 MiB per window in this dev-profile build).
- Destroying windows returns most of their cost: 15 windows added 810 MiB over the fresh 2-window tree of 260 MiB (1070 vs 260); after destroying them the tree was 412 MiB, so 658 MiB (81 percent, about 44 MiB per window) came back within 8 s. About 150 MiB stays resident. Idle teardown of a stateless flyout is therefore worth roughly 44 MiB each.
- Creating windows costs time as well: 17 windows take about 2.4 s to finish loading; 2 bars about 0.9 s.

## First-open latency (real WebView2, hidden, five eager windows alive)

From the call that builds the window on the UI thread until the real renderer's `surface_ready` arrives (the moment the registry would run the pending open and reveal the window). Seven create-destroy-recreate cycles per label (the first cycle is the "first open after startup"):

| Label | Build call (UI thread) median | First open to ready | Re-create to ready, median of 6 | Range |
|---|---|---|---|---|
| audio-panel | 82 ms | 160 ms | 148 ms | 142 to 163 ms |
| task-preview | 86 ms | 159 ms | 145 ms | 141 to 161 ms |
| settings-panel | 82 ms | 253 ms | 246 ms | 240 to 264 ms |

- `run_on_main_thread` creation did not deadlock in any cycle, the Destroyed event arrived for every destroy, and the same label was re-created and re-reported ready each time. The five eager windows were exactly the expected set at startup, and no lazy window existed before its first open.
- The builder settings read back from the real windows (title, logical size, resizable, undecorated, hidden) match the pre-lazy builders for every label measured.
- Roughly half of the first open is the synchronous window build on the UI thread (about 82 ms in this unoptimized host binary), which blocks the event loop for that long; the rest is renderer boot until the listeners are live. The settings panel is the heaviest of the three at about a quarter second. This is the added latency of a lazy first open compared with an eager window, which opens in a few milliseconds. The registry reveals only after readiness, so there is no blank flash, but the first click on a lazy flyout is visibly slower than the later ones while its window is still alive.
- Not measured: the end-to-end first paint after reveal, and a release-profile host (its UI-thread build share would be smaller).

## Shared flyout scenario

A shared flyout (one window re-skinned for audio, calendar, tray, history, quick launch) would cost the single-window figure, 163 to 169 MiB, at best. Its only saving over lazy creation is the roughly 50 MiB marginal cost of each flyout that is alive at the same time. With lazy creation plus 10 minute idle teardown of the stateless flyouts (teardown returns about 80 percent of a window's cost), a typical session keeps one to three flyouts alive, so the possible win is roughly 50 to 100 MiB, against the 580 MiB that lazy creation already saves. Switching a shared window between surfaces would also pay a surface switch with no blank-flash protection, and one window label means one capability file, so the shared window would need the union of every flyout's commands and event permissions, which breaks the least-privilege per-window ACL (`ipc/commands.json` plus `ipc/windows.json`). Focus/blur and closed events are keyed by label today.

Recommendation: do not build a shared flyout. The 50 to 100 MiB it could add is real but small against lazy creation, and it costs the ACL separation. Revisit only if a measurement with real data shows a per-window cost far above 50 MiB and teardown not returning it.

## Limits and caveats

- Single machine, one WebView2 version, unoptimized host binaries (WebView2 numbers do not depend on the host profile). Memory figures vary by up to 5 percent between repetitions; medians are quoted.
- Surfaces had no IPC in the memory runs, so they rendered their empty states; the per-window cost with data is higher.
- Private bytes (commit) were chosen over working set because working sets double-count shared pages across the process tree.
- Windows were created hidden and never shown, so compositor surfaces that only exist while visible are not counted.
- The latency harness exercises the production window builder and the real renderer handshake, not the registry glue; the glue's concurrency and lifecycle are covered by the mock-runtime tests (`src-tauri/src/lazy_windows/glue_tests.rs`). The mock runtime cannot model visibility, `Destroyed` events, monitors or a failing destroy, so idle teardown's OS-level half and the real destroy/re-create cycle are covered only by `lazy_window_native`.
- Timing is wall clock on an otherwise quiet machine and is indicative only.
