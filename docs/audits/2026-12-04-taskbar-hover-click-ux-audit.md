# Taskbar hover and click UX audit (2026-12-04)

Scope: what a user feels when they hover over or click task tiles and grouped capsules on the bottom bar. This covers the renderer (Svelte), the IPC between renderer and Rust, and the native side (Rust/Win32).

Method: static reading of source and constants. Two independent lanes were run, one for the frontend interaction layer and one for native/IPC latency. The leader then checked the highest-severity claims against source.

The code was not run live. Every millisecond figure is either a constant read from code or an estimate marked "est.". Check them with `taskbar_runtime_diagnostics` (`last_latency_ms`) or with tracing spans around `lazy_windows::open`, `activate_task_window_blocking` and `sync_thumbnails`.

Paths are repo-relative.

**Status (2026-12-04):** All findings implemented except S2 (icon resolution off the scan path, skipped as too invasive for a LOW item; S1's `WM_GETICON` cache removes most of that cost). C6 new-instance uses a native `launch_task_window_instance(hwnd)` instead of exposing process paths; middle-click close uses `run_task_window_action`. Current behavior: `master_spec.md` "Taskbar hover and click responsiveness". Live shell smoke for the on-device items in §9 is still pending (consent-gated).

---

## 1. Verdict

The architecture underneath is solid:
- activation is ordered so the latest request wins;
- the window list updates on events;
- stale previews are guarded by request ids;
- live DWM thumbnails are used first;
- pointer capture, reduced motion and forced colors are all handled.

The taskbar still does not feel snappy. The cause is not one slow component. It is a stack of serial awaits and fixed delays on the two hottest paths:

| Path | What the user waits for today | Achievable |
|---|---|---|
| **Click a tile** | 2 IPCs to hide the preview, then the native activate (up to 10 × 50 ms restore polling for a minimized window), and only **then** does the tile change state. The tile dims and is disabled the whole time. | The tile changes state in the same frame (~16 ms), and activation runs in parallel. |
| **Sweep across tiles** | The 140 ms hide timer runs while the 180 ms show delay runs, then an id-allocation IPC, then the show IPC, then a native **hide → show** of the preview window. The preview flickers on every tile. | Within ~0–30 ms of entering the neighbour tile, the preview content swaps in place with no flicker. |
| **First hover after start or after 10 min idle** | 180 ms plus a cold WebView2 boot (est. 300–900 ms, fallback up to 1.5 s). | 180 ms, because the window is prewarmed. |
| **Open a grouped gallery** | 300 ms hover delay, then serial close/open, then GDI capture + PNG encode for up to 12 windows while holding the native lane. | 180 ms cold and ~0 ms warm, with thumbnails coming from DWM only. |

Almost every high-impact fix is small (S). The first three items in §5 would change the feel the most.

---

## 2. Current timing constants (from source)

| Constant | Value | Where |
|---|---|---|
| Preview show delay | 180 ms | `src/lib/taskbarUi.ts:6` `TASK_PREVIEW_DELAY_MS` |
| Preview hide delay (gallery close reuses it) | 140 ms | `src/lib/taskbarUi.ts:7` `TASK_PREVIEW_HIDE_DELAY_MS` |
| Gallery hover-open delay | 300 ms | `src/features/bottom-bar/taskbarGallery.svelte.ts:14` `OPEN_HOVER_DELAY_MS` |
| Drag threshold | 6 px | `src/lib/taskbarGroups.ts:47` |
| Tile hover/press transition | 120 ms | `src/ui/tokens.css:68` `--js-duration-fast` |
| Title ticker | 600 ms engage, 40 px/s, 2 s / 3 s holds | `src/components/OverflowTicker.svelte:5-8` |
| Restore polling | 10 × 50 ms `thread::sleep` | `src-tauri/src/task_windows/actions.rs:19-20` |
| Lazy window idle teardown | 600 s | `src-tauri/src/lazy_windows/policy.rs:25` |
| Prewarmed windows | `stack-popup`, `command-panel` only | `src-tauri/src/lazy_windows/policy.rs:76` |
| WinEvent coalescing / heartbeat | 30 ms / 1 s | `src-tauri/src/task_windows/windows.rs:53,40` |
| Gap between tiles | 3 px | `src/components/BottomBar.css:44,166` |

---

## 3. Findings: clicking

### C1 — The "optimistic" activation is applied after the native round trip (HIGH, effort S) ✅ verified

**What the user feels:** a click shows only the pressed colour. The tile does not become "active" until the whole native activation returns. This is noticeably slow for minimized windows.

**Evidence:** `src/features/bottom-bar/taskbarModel.svelte.ts:96-113`, the `toggleWindow` function:
1. `await this.#deps.hidePreview()`. The hide path is `taskbarPreview.svelte.ts:35-47`, which does `await allocateTaskPreviewRequestId()` and then `await hideTaskWindowPreview(id)`. That is two serial IPCs, made even when no preview is showing.
2. `await activateTaskWindow(...)`. The native restore path polls up to 10 × 50 ms (`actions.rs:226-236`).
3. Only then does it call `#applyOptimisticActivation(taskWindow)`, so the update is optimistic in name only.

**Why it matters:** Windows 11 and the macOS Dock acknowledge a click within one frame. Anything above ~100 ms reads as lag. The current path is at least 3 serial IPC hops plus the native work, and that becomes 50–500 ms (est.) when a window is restored.

**Fix:**
- Call `#applyOptimisticActivation` synchronously first. Roll back on error; the `catch` already requests a refresh.
- Fire `activateTaskWindow` immediately, and run `void hidePreview()` in parallel.
- Make hiding the preview cost no allocation IPC. Either mint request ids in JS (see H4) or let Rust hide unconditionally.

### C2 — The tile is `disabled` during activation, and clicks are dropped (HIGH, effort S) ✅ verified

**What the user feels:**
- After each click the tile dims to 0.72 opacity, shows a progress cursor, and loses its hover highlight.
- Keyboard focus is lost, because a disabled button blurs.
- A fast second click, or a click on another tile, during that window is **silently ignored**.

**Evidence:**
- `src/components/TaskGroupView.svelte:53`: `disabled={model.activatingHwnd === taskWindow.hwnd}`.
- `src/components/BottomBar.css:113-116`: opacity 0.72 and `cursor: progress`.
- `taskbarModel.svelte.ts:97`: `if (this.activatingHwnd) return;`.
- `taskGroupDrag.svelte.ts:112`: pointerdown also bails out.
- The guard is redundant. `latestInvoke` (`src/lib/taskbarWindows.ts:72-77`) and the Rust `TASK_ACTIVATION_LANE` coalescer already make the latest request win.

**Fix:**
- Remove the `disabled` binding and both early returns.
- If a busy cue is still wanted, use `aria-busy` with a subtle indicator that does not change opacity or interactivity.

### C3 — Weak foreground-lock strategy leads to occasional "click did nothing" (MEDIUM, effort S–M)

**What the user feels:** sometimes a click makes the target's taskbar button flash, or does nothing, instead of bringing the window forward. The status reads "Window focus unavailable…". The user clicks again.

**Evidence:**
- `src-tauri/src/task_windows/actions.rs:99-175`. `BringWindowToTop` and `SetForegroundWindow` are called twice back-to-back (:129-134). The ladder then tries `AttachThreadInput`, then `SwitchToThisWindow`, then returns `Err`.
- The `foreground_privilege` module is not used on this path.
- The call runs on a pool thread, not on the thread that received the input. That combination is the one most likely to be refused by the foreground lock.
- `task_window_process_path` (OpenProcess plus image name) runs **before** activation (`mod.rs:297-301`).

**Fix:**
- Satisfy the foreground lock before the ladder, either with the synthetic-ALT `SendInput` trick or with `AllowSetForegroundWindow` and the existing `foreground_privilege` helper.
- Call `SetForegroundWindow` once and check the result.
- Move the process-path lookup after activation, or take it from the snapshot.
- Add an activation-outcome counter to diagnostics so failures become visible.

### C4 — Restore uses 50 ms polling granularity (MEDIUM, effort S)

`actions.rs:19-20,226-236`. A window that restores in 60 ms is only detected at 100 ms.

**Fix:**
- Drop the delay to 10–15 ms, or wait on `EVENT_SYSTEM_MINIMIZEEND`.
- Better still, return from the command right after the foreground call and finish the restore wait asynchronously. Once C1 is fixed, the UI no longer waits on it anyway.

### C5 — A stale click-suppression flag can swallow the next keyboard Enter (MEDIUM, effort S, suspected)

**Evidence:**
- Pointer activation happens on release through manual capture (`taskGroupDrag.svelte.ts:122,155-179`), and the following `click` is suppressed via `#suppressClickWindowHwnd`.
- If the native `click` targets the group div because of the capture, the flag is never consumed.
- The window path has no `event.detail > 0` check. The gallery path (`shouldSuppressTaskGalleryClick`) does have one. So the next keyboard click (`detail === 0`) on that tile is eaten.

**Repro to confirm:** click a tile with the mouse, then press Enter on it. The first Enter is expected to do nothing.

**Fix:** clear the suppression flags on pointerdown, as the gallery already does, and/or suppress only when `event.detail > 0`.

### C6 — No modifier or secondary click gestures (MEDIUM, feature gap)

The code ignores every button except button 0 (`taskGroupDrag.svelte.ts:112`). It has no auxclick, middle-click, shift-click or dblclick handling.

Windows users expect:
- **middle-click** to close the window, or to open a new instance;
- **shift-click** to open a new instance.

**Fix:**
- Add middle-click → close on direct tiles through the existing `closeTaskWindow`.
- Add middle-click → new instance on capsules.
- Document the other gestures as non-goals.

### C7 — Press feedback eases in over 120 ms (LOW, effort S)

The `:active` state goes through the same 120 ms transition as hover (`BottomBar.css:354-378`), so the press seems to lag the finger.

**Fix:** use `transition-duration: 0ms` on `:active`, so the press is instant and the release eases. Also consider a slightly stronger rest→hover contrast on dark themes.

### C8 — Clicking the preview maximizes instead of restoring (LOW, behaviour risk)

`src/components/TaskPreviewSurface.svelte:28-37` calls `maximizeTaskWindow`. On Windows, clicking a thumbnail restores and focuses the window at its previous size. Maximizing a window the user had sized is surprising.

**Fix:** make the preview click do the same as a tile click (activate/restore). Offer maximize as an explicit control.

---

## 4. Findings: hovering

### H1 — No "warm" tile-to-tile preview switching (HIGH, effort S) ✅ verified

**What the user feels:** when sweeping across tiles, each tile waits the full 180 ms, then the IPCs, and the old preview lingers in between. The bar feels sluggish compared with Windows 11 and macOS, which swap instantly once any preview is open.

**Evidence:**
- `src/features/bottom-bar/taskbarPreview.svelte.ts:76-118`. `queue()` always arms `setTimeout(…, TASK_PREVIEW_DELAY_MS)`.
- There is no fast path for "a preview is already visible", even though `connector !== null` already tracks that state.
- After the timer fires, it awaits `allocateTaskPreviewRequestId()` (one IPC) before `showTaskWindowPreview` (the next IPC).

**Fix:**
- Add a warm window. If a preview is visible, or one was hidden less than ~400 ms ago, use a 0–30 ms delay.
- Keep 180 ms for cold opens. That is already faster than Windows' ~400 ms.

### H2 — The native preview window is hidden and re-shown on every switch (MEDIUM, effort S)

**What the user feels:** a visible blink of the preview card on each tile switch. There is also a frame where the old DWM thumbnail is already gone but the new one has not painted.

**Evidence:**
- `src-tauri/src/task_preview.rs:215`: `let _ = preview_window.hide();` runs at the start of every prepare.
- Then it registers a new DWM thumbnail, emits, calls `set_position`, and calls `show()` (:446-449).
- `begin_task_preview_request` drops the previous `DwmUnregisterThumbnail` **before** the new one is registered (:493-525).

**Fix:**
- If the window is already visible, skip `hide()`.
- Register the new thumbnail, update it, and then drop the old one.
- Move the window with a single `SetWindowPos(SWP_NOACTIVATE)`.
- Wait for the renderer to acknowledge only on the first show from hidden.

Together with H1, this gives the "content morphs in place" feel.

### H3 — task-preview and task-gallery are lazy, not prewarmed, and are torn down after 10 min idle (HIGH, effort S) ✅ verified

**What the user feels:** the very first hover after startup, and the first hover after 10 quiet minutes, shows nothing for a long beat before the card appears. The same applies to the first gallery open. This is the worst single stall in the audit.

**Evidence:**
- `src-tauri/src/lazy_windows/policy.rs:60-70`: both labels are in `IDLE_TEARDOWN_LABELS`.
- `:76`: `PREWARM_LABELS = ["stack-popup", "command-panel"]` only.
- `:25`: `IDLE_TEARDOWN_MS = 600_000`.
- A cold WebView2 create plus the `surface_ready` handshake is est. 300–900 ms; the fallback allows up to 1.5 s (`:23`).

**Fix:**
- Add `task-preview` (and ideally `task-gallery`) to `PREWARM_LABELS` **and** remove them from `IDLE_TEARDOWN_LABELS`. Policy requires both changes together (`policy.rs:72-75`).
- The cost is ~50 MiB each (the policy comment's figure). Because hover is the most frequent shell interaction, this is worth it. If memory is a concern, prewarm the gallery on the first tile hover instead.
- Update the `master_spec.md` "Lazy windows" section in the same change.

### H4 — Each hover pays an extra IPC just to allocate a request id (MEDIUM, effort S)

**Evidence:**
- `taskbarPreview.svelte.ts:84-90` (show) and `:40-47` (hide) await `allocateTaskPreviewRequestId`.
- `ipc/main_thread.rs:116-139` adds a parked blocking-pool hop, and the UI-thread hop competes with other UI work.
- Plumbing cost is est. 5–20 ms per hover when warm.

**Fix:** mint monotonic ids in JS and have Rust accept only `id > latest`. Alternatively, have `show_task_window_preview` allocate the id and return it.

### H5 — Moving from a tile into its preview races a 140 ms hide timer (MEDIUM, suspected)

**Evidence:**
- Tile `mouseleave` arms a 140 ms hide (`taskbarPreview.svelte.ts:49-57`).
- The preview is a separate native window 8 px above the bar. Pointer travel plus the cross-window `TASK_PREVIEW_HOVER_ENTER` event must beat 140 ms.

**What the user may feel:** a fast diagonal move toward the close button of the preview makes the preview vanish.

**Fix:**
- Raise the leave-to-hide delay to ~250–300 ms. Windows uses about this.
- Cancel the hide on preview `pointerenter`.
- Consider a bridging hit area or "safe triangle" over the 8 px gap.
- Confirm on the device first.

### H6 — The 3 px gap between tiles resets hover (LOW, effort S)

`gap: 3px` (`BottomBar.css:44,166`) means each tile crossing fires `mouseleave` then `mouseenter`, which runs a hide-timer cycle. This is a small, avoidable contributor to H1's flicker.

**Fix:** let the hit areas overlap through the gap (an extended pseudo-element, or padding instead of gap). The warm switch in H1 also makes this mostly invisible.

### H7 — Grouped capsules are slower and less consistent than single tiles (MEDIUM, effort S–M)

**What the user feels:**
- Hovering a capsule waits 300 ms, against 180 ms for a single tile.
- Sweeping across capsules gives a 140 ms stale gallery, then a 300 ms gap.
- Clicking a capsule whose gallery is already open by hover closes it, which is a surprising toggle.

**Evidence:**
- `taskbarGallery.svelte.ts:14,76-103,143-153`. `open()` awaits `close()` and then awaits `showTaskGalleryNative`, serially.

**Fix:**
- Share the warm/cold logic with H1: 180 ms cold, ~0 ms warm.
- A click on a hover-opened gallery should **focus** it, not close it. Check this against the `#clickTransitionNonce` handling at `:98-99`.

### H8 — Gallery thumbnail sync always does a full GDI capture and PNG encode, holding the native lane (HIGH, effort M) ✅ verified

**What the user feels:**
- Gallery thumbnails arrive slowly.
- Clicking a gallery card or dismissing the gallery can lag. The target window comes forward, but the gallery stays on screen until the capture loop releases the lane.

**Evidence:**
- `src-tauri/src/task_gallery.rs:671-702`. It registers `LiveThumbnail` and then **unconditionally** calls `capture_task_window_preview` (:680).
- When the live thumbnail succeeds, the PNG is used only as a placeholder.
- `previews.rs:22-80` does a full-resolution BitBlt, then `scale_rgba`, then PNG encode.
- The loop runs over up to 12 windows under `native_lane()` (:617). Hide (:773) and activate (:823) queue behind it.
- Cost is est. 15–60 ms per window, so up to ~0.2–0.7 s total.

**Fix:**
- Capture only when the live registration fails, or for minimized windows.
- Otherwise, use `StretchBlt` (HALFTONE) into a ~320×180 DIB, run off the lane, and publish results progressively.
- Reuse `PROCESS_INFO_CACHE` instead of re-probing identity per row (`:413-429`, NAT-08).

### H9 — The title ticker competes with the preview (LOW, effort S)

**Evidence:**
- After 600 ms of hover, the tile title starts scrolling while the preview already shows the full title.
- Each ticker re-attaches 2 ResizeObservers plus listeners whenever `text` changes (`OverflowTicker.svelte:25-47,82-84`). Titles change constantly in terminals and browsers.

**Fix:**
- Suppress the ticker while a preview is connected; keep it for keyboard focus and when there is no preview.
- Create observers lazily on first engagement and keep them across text changes.

### H10 — Layout reads in hover handlers, and a stale connector colour (LOW, effort S)

**Evidence:**
- `queue()` calls `getBoundingClientRect` on enter (`:81`).
- `#connect` reads `getComputedStyle(button).backgroundColor` (`:62-70`). The colour is captured once, so it goes stale when the tile's state changes during the preview.
- The rect captured on enter can also be stale by the time the timer fires, if the strip reflows.

**Fix:** measure inside the timer callback, and derive the connector colour from a CSS variable.

---

## 5. Findings: state freshness and background churn

### S1 — Every WinEvent forces a full rescan that always emits (MEDIUM, effort M)

**Evidence:**
- `src-tauri/src/task_windows/windows.rs:256-260`: a refresh driven by a native request is a force-emit.
- `native_hooks.rs:327-356,453-468`: all of CREATE..NAMECHANGE, FOREGROUND and MINIMIZE feed it.
- Each scan sends up to 3 cross-process `WM_GETICON` (25 ms timeout) per window (`icons.rs:224-266`), including on the 1 s heartbeat.

**What the user feels:** chatty apps (terminals, browsers, anything with a ticking title) keep the scanner and the renderer busy. On the frontend:
- `applyWindows` rebuilds all groups;
- `updateOverflow(true)` re-measures the strip;
- `windowsChanged` re-sends `showTaskGalleryNative` for an open gallery (`taskbarModel.svelte.ts:73-85`, `taskbarGallery.svelte.ts:156-181`).

This background churn adds latency to the user's own clicks and hovers, and can disturb hover state under the cursor.

**Fix:**
- **Native:** emit only when the snapshot differs. Keep force-emit for the post-activation refresh and the first subscriber.
- **Native:** debounce NAMECHANGE harder (~150 ms) than FOREGROUND/CREATE/DESTROY (30 ms).
- **Native:** cache icons per (hwnd, pid) and refresh them on a slower cadence.
- **Frontend:** diff snapshots by (hwnd, title, flags), and skip the overflow measure and gallery refresh when nothing relevant changed.

### S2 — Icon resolution happens inside the scan (LOW, effort S)

`icons.rs:86-141`. The first appearance of a new window waits for the HICON→PNG conversion (est. 1–10 ms; a first-time `SHGetFileInfo` can take tens of ms).

**Fix:** emit with the cached or exe icon, resolve `WM_GETICON` on a worker, then re-emit. No blank-icon flash was found; the renderer uses a glyph fallback.

---

## 6. Accessibility and keyboard parity

What is already good:
- the toolbar role with roving arrow/Home/End navigation;
- Alt+Shift+Arrow reorder with a live announcer;
- 2 px `focus-visible` outline;
- `aria-current`, `aria-expanded` and `aria-haspopup`;
- state words in the group `aria-label`;
- `forced-colors` and reduced-motion support.

Gaps:
- **Keyboard focus does not open the preview.** Windows does open it. Consider showing it after the same delay on `focus-visible`.
- **Every `.task-button` is a Tab stop.** With many windows, Tab walks the whole strip. The strip already implements roving arrows, so make it a single Tab stop with `tabindex` roving.
- **There is no `title` or `aria-label` tooltip on truncated tiles.** The strip relies on the ticker. A delayed native tooltip is the conventional fallback when previews are off.
- The keyboard context-menu path (Shift+F10 and the Menu key) was not verified.

---

## 7. What is already good (keep it)

- Activation on pointer **release**, with no click delay. Pointer capture prevents drag loss. The 6 px drag threshold is sensible.
- Activation is latest-wins and ordered (`TASK_ACTIVATION_LANE` with a coalescer). It runs off the UI thread. Hung windows get only non-blocking calls.
- The click path never enumerates windows.
- Window freshness is event-driven (30 ms coalesce) with a 1 s heartbeat that parks when there are no subscribers.
- Preview show is ordered by request id and runs as one UI-thread turn. Stale shows are dropped, and hiding before the window is ready cancels a pending lazy open cleanly.
- The DWM live thumbnail comes first on the bottom-bar hover path, and GDI is only a fallback there.
- The hit extension runs through the bottom inset, so slamming the pointer to the screen edge still hits a tile (Fitts's law).
- Hover, press, active, focus, attention, minimized, busy and other-desktop states are all styled and announced.
- Keyed `{#each}` and `$state.raw` are used for the lists, and no IPC is sent per pointermove.

---

## 8. Recommended order of work

| # | Change | Findings | Effort | User-visible win |
|---|---|---|---|---|
| 1 | Make the click optimistic first, hide the preview in parallel, and remove `disabled` and the click drop | C1, C2 | S | Clicks react in the same frame and are never ignored |
| 2 | Prewarm `task-preview` and `task-gallery`, and exempt them from idle teardown | H3 | S | Removes the worst first-hover stall |
| 3 | Warm tile-to-tile switching (frontend) and no native hide between switches | H1, H2, H6 | S | Previews glide between tiles with no flicker |
| 4 | JS-minted preview request ids | H4 | S | Removes one IPC from every hover and click |
| 5 | Gallery: DWM-only thumbnails, matched cold/warm delays, click focuses instead of toggling | H7, H8 | M | Galleries open fast and dismiss instantly |
| 6 | Foreground-lock handling, single `SetForegroundWindow`, faster restore wait | C3, C4 | S–M | Fewer "click did nothing" moments |
| 7 | Emit on change only, NAMECHANGE debounce, frontend snapshot diff | S1 | M | Less background churn under the cursor |
| 8 | Polish: instant `:active`, middle-click close, preview click restores, ticker off during preview, roving Tab stop, hover bridge | C5–C8, H5, H9, §6 | S each | Matches Windows muscle memory |

Validation per AGENTS.md:
- Each behavior change needs focused component tests (`tests/components/`) and browser fixtures (`tests/browser/`), with RED evidence first.
- Native changes need Rust tests next to the existing `lazy_windows`, `task_preview` and `task_gallery` coverage.
- A live Tauri shell smoke test, which is what confirms the "snappy" feel and the suspected items C5 and H5, needs explicit human consent.

## 9. Open items to confirm on device

- C5: is the first Enter after a mouse click swallowed?
- H5: does a fast move into the preview lose to the 140 ms hide?
- Actual WebView2 cold-boot time for `task-preview` (validates H3).
- Per-window GDI capture cost in the gallery (validates H8).
- How often the foreground lock refuses activation (validates C3). Add the counter first.
