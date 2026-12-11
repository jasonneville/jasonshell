# JasonShell

JasonShell is a Windows shell prototype built with Tauri 2, Svelte 5, TypeScript, Rust, and Win32.

It aims to feel like a native shell layer, not a normal app window.

## At a glance

Current shell surfaces:

- top and bottom app bars
- Quick Launch
- task tiles and previews
- Stack Browser
- persistent terminal panel
- Quick Commands
- search panel
- process manager
- audio, calendar, settings, and tray surfaces
- screen snipping with a native capture overlay and persistent preview

Core shell rule: the top and bottom bars reserve primary-monitor AppBar work area.

Current truth boundary: workspace restoration is reserved and not implemented; startup commands are not executed automatically; automation forwarding accepts read-only and UI-navigation verbs, plus a fixed set of mutating verbs only when you switch on **Allow automation to make changes** in Settings (off by default); workspace and destructive verbs are always rejected; multi-monitor support is limited to opt-in, read-only task strips on secondary monitors (Settings → Bars & clock → Show bars on other monitors, off by default and not yet live-tested), with the primary shell remaining a single-monitor runtime. Installers and updates are unsigned by default and have not been smoke-tested live (see [Install, updates and releases](#install-updates-and-releases)).

Screen snipping is implemented as a scoped native flow, but its native Windows journey is not yet certified. The crop control is appended after Sound in the existing top-bar order; its configurable fifth hotkey defaults to `Alt+S`. A legacy `Alt+S` assigned to Search is preserved and reported as an actionable conflict rather than silently remapped (for example: “Legacy Alt+S on Search preserved; snipping inactive until shortcut conflict repaired”). The original five hotkeys and control order remain unchanged; Process Manager adds `Alt+P`, Settings adds `Alt+O`, and Quick Commands adds `Alt+Q` as the sixth, seventh, and eighth global shortcuts.

Global shortcuts are editable in Settings. The eight-key editor is draft-based: capture changes stage locally, **Reset** stages all eight defaults, **Save** applies them together, and **Cancel** restores the committed bindings. Unrelated Settings controls cannot commit the shortcut draft. `Alt+P` toggles Process Manager (reopening on **Processes**) and `Alt+O` toggles Settings, matching their launcher buttons; Settings remains mounted so its theme draft is retained. Explicit Process Manager task/context-menu requests still show/focus the requested PID. Quick Commands uses `Alt+Q` and its existing launcher to toggle the same panel. During shortcut capture, all eight registered chords are redirected only to the acknowledged Settings capture lease; no shortcut action executes. Native leases expire after 2 seconds and wake every 100 ms; the frontend renews at 500 ms. Capture requires the exact registered, visible, focused Settings instance. Scoped historical evidence remains in `docs/evidence/seven-hotkeys-evidence.md` and `docs/evidence/quick-command-hotkey-evidence.md`; it is not current aggregate status. Live Windows delivery remains uncertified and consent-gated.

Renderer entry remains limited to the exact live top-bar instance; the trusted native dispatcher is the separate hotkey entry. The resulting capture/focus origin may be a supported concrete registered ordinary JasonShell surface or an external app, with live monotonic HWND/PID/thread identity; it does not use external foreground history. Retired snipping generations cannot create new native helpers. Preparation holds are passive (they do not show or refocus a helper), queued close cleanup does not wait on observer validation, and hotkey feedback is monotonic and sanitized for retry UI. These are covered by automated contracts, but persistent native freeze and the real cross-window hotkey journey remain unverified. Live Windows E2E is required for acceptance and was not executed.

The repository backports the official Wry PR 1795 teardown ordering fix (commit [`3fbf592feab29ffb269778a6f5573746a2f25a4a`](https://github.com/tauri-apps/wry/commit/3fbf592feab29ffb269778a6f5573746a2f25a4a)) into vendored Wry 0.54.4 at `src-tauri/vendor/wry/`, selected through `[patch.crates-io]` in `src-tauri/Cargo.toml`. Native subclass removal now precedes controller COM release; this is a minimal backport, not a broad framework upgrade. Original Wry licenses and notices remain. The callback facade's pre-patch RED ordering evidence is recorded in `docs/evidence/snipping-postmerge-crash-evidence.md`; validation is not a claim that the native app crash is solved.

## Install

1. Download `JasonShell_<version>_x64-setup.exe` from the [GitHub Releases](https://github.com/jasonneville/jasonshell/releases) page and run it.
2. It installs for your user only: no administrator rights, and no Node.js, Rust or Git needed. If WebView2 is missing, Setup fetches it automatically.
3. Windows SmartScreen may warn ("Windows protected your PC") while releases are unsigned: choose **More info** then **Run anyway** only if you downloaded the installer from this repository's Releases page. Compare it with `SHA256SUMS.txt` from the same release if you want to be sure.
4. Start JasonShell from the Start menu (Setup does not add it to Windows startup).

First run: Settings opens once on **Get started**, a seven-step tour with a cheat sheet of your shortcuts; skip or finish it and it will not open by itself again (replay it from that page any time).

Updates: **Settings > Updates & power** checks for a new release and installs it after you confirm the version.

Voice input needs a speech model: open **Settings > Speech > Download speech model** (or import one yourself, see [Speech model setup](#speech-model-setup)).

The "Requirements" and "First run bootstrap" sections below are for developers building from source.

## What this repo is for

This repo is a prototype of a Windows-native shell foundation.

It explores:

- pinned taskbar launchers as shell launch source
- taskbar tiles with previews and window actions
- folder and Git browsing inside Stack Browser
- persistent terminal sessions with ConPTY and xterm
- saved commands with live output history
- centered search across apps, windows, settings, folders, commands, and Everything results where available
- process management with guarded end-process actions
- shell-adjacent surfaces like audio, calendar, settings, and tray

## Requirements (developer setup, building from source)

- Windows
- Node.js 20+
- Rust stable MSVC
- Visual Studio Build Tools
- Microsoft WebView2 runtime
- Git optional for workbench and repo workflows

## Speech model setup

Fresh bootstrap and native builds do not require a model in the repository. Get the model once from the running app.

**One click (recommended).** Open **Settings → Speech** and choose **Download speech model (~661 MB)**. Nothing downloads until you click. The app fetches the three int8 ONNX files of a pinned revision of `istupakov/parakeet-tdt-0.6b-v2-onnx` from Hugging Face, checks each file's size and SHA-256 against values built into the app, loads the model to validate it, and only then installs it. A progress bar shows the transfer and **Cancel download** stops it and removes the partial files; a failed or cancelled download leaves any installed model untouched. The model card lists the CC-BY-4.0 license; the pinned hashes prove file integrity, not model quality.

**Import instead.** If you are offline or prefer your own copy:

1. Start JasonShell with the normal [bootstrap](#first-run-bootstrap-developer-setup) or later-run command.
2. Open **Settings → Speech** and choose **Import speech model**.
3. Select a trusted Parakeet TDT 0.6b v2 int8 ONNX `.tar`, `.tar.gz`, or `.tgz` archive.
4. Wait for validation and installation to finish. The app validates the staged archive and loads the model before reporting it ready.

Alternatively choose **Import speech model folder** and select a trusted extracted folder containing `encoder-model.int8.onnx`, `decoder_joint-model.int8.onnx`, and `vocab.txt` directly at its root. Only these three regular, nonempty files are copied; extras such as `config.json` and `nemo128.onnx` are ignored. Linked/junction roots and required files are rejected. The folder is not modified or retained as an external model pointer; after successful import it is no longer needed.

The installed model is kept in JasonShell's per-user local application data, is ready for the current session, and is reused after restart and app updates. You can delete the original archive after a successful import; it is not needed again. Installed files remain until the app's local data is deleted by you; the JasonShell uninstaller does not delete them. The model is not loaded at startup: it loads the first time you press the speech hotkey or microphone (recording starts immediately and the model loads in the background), and it is unloaded again as soon as each dictation finishes (after the text is copied or pasted) to free memory, so each press reloads it (about 2 seconds, while you are already speaking). Settings shows an installed but unloaded model as ready to load on first use. Audio and transcripts are not newly persisted by this setup.

Optional download source: [Handy's v0.6.0 model registry](https://github.com/cjpais/Handy/blob/v0.6.0/src-tauri/src/managers/model.rs) lists [the Parakeet v2 int8 archive](https://blob.handy.computer/parakeet-v2-int8.tar.gz). Use only an archive you trust. The registry link is provenance guidance, not a pinned hash or a license clearance; archive contents, revision, compatibility, and applicable usage terms have not been independently verified.

## First run bootstrap (developer setup)

Use this exact PowerShell bootstrap on first run; import a speech model after the app starts.

```powershell
powershell -ExecutionPolicy Bypass -File .\scripts\bootstrap-windows.ps1
```

Use the bootstrap rather than `npm install`; it preserves the lockfile-safe `npm ci` dependency path.

On managed machines, review the script first. It can request UAC elevation to install missing Node.js, Rust, Visual Studio Build Tools, or WebView2.

What it does:

- checks prereqs
- installs missing prereqs
- installs repo dependencies
- launches JasonShell

Expected first-start result:

- app opens as a native Windows shell window
- top bar and bottom bar reserve screen edge space on primary monitor
- shell panels become available from the bars

## Later runs

After prereqs and deps are ready, run:

```powershell
npm run tauri dev
```

Manual alternative only when prereqs are already done:

```powershell
npm ci
npm run tauri dev
```

## Practical workflows

### Open a terminal

1. Start JasonShell.
2. Use the top bar terminal button.
3. Reuse tabs or splits in the persistent terminal panel.

### Launch a taskbar app

1. Open the bottom bar.
2. Pick a pinned Explorer taskbar launcher.
3. Launch the app from Quick Launch or task tiles.

### Browse a Git repo

1. Open Stack Browser from a pinned folder.
2. Enter a repo folder.
3. Use Changes, History, Stashes, or Branches.
4. Fetch, pull, push, checkout, or create branches from the Git workbench.

### Run a saved command

1. Open Quick Commands.
2. Pick a saved command.
3. Run it and review the live transcript/history.

### Search for something

1. Use the centered search surface.
2. Search apps, windows, settings, folders, commands, or Everything results when available. Type a calculation (`12*7`, `=2026-11-23`) to copy its result, a URL to open it, or a saved Quick Command's label to run it (Shift+Enter shows it in Quick Commands instead). Chrome and Edge bookmarks are included, and a last-place row searches the web with the engine chosen in Settings.
3. Open the result directly, or press `Ctrl+K` on a result for its actions (open file location, copy path, run as administrator, window snap and close, and more).

## Feature overview

### Custom themes

Settings opens as a 960x640 flyout under the top bar (smaller on small screens) with a grouped sidebar: Get started, Appearance, Bars & clock, Shortcuts, Speech, Search, Automation, Updates & power, and Advanced. Use **Search settings** (Ctrl+F or `/`) to find any setting, flip simple toggles and selects right from the results, and jump to the rest. Badges flag updates, speech model problems, plugin errors and shortcut conflicts; a dot marks unsaved shortcut or theme drafts, which survive switching pages. **Exit JasonShell** sits at the bottom of the sidebar.

Settings → Appearance includes the custom-theme editor. Select a built-in or saved theme, then use **Create copy** (or **Duplicate theme**) to make a named custom theme. Built-in themes remain unchanged. Saved custom themes can be edited, renamed through **Theme name**, duplicated, or deleted; deleting the active theme applies **Base Dark**.

While editing, core colors and **Advanced colors & tints** preview across the shell. Color fields support hexadecimal color values and alpha; linked aliases can be overridden, while composite shadow/focus geometry remains preset-owned. Contrast guidance is a non-blocking estimate, not a native translucency guarantee. Hiding Settings keeps the draft; **Cancel** discards it and restores the saved theme. **Reset colors** restores the source-copy baseline, while **Save & apply** writes the collection and selection before closing the preview. Name-only edits still require Save. Each color's **Locate** button briefly flashes that color across the shell without changing the draft (a steady highlight instead of a flash when reduced motion is on). A small map of the shell above the color list shows where each color is used.

Saved themes, UI preferences, the taskbar launcher order and the top-bar control order are stored by the app itself (`jasonshell-ui-state-v1.json` beside the shell settings; debug builds use a `.dev.json` twin), not by the browser engine, and every window follows one change event. The collection supports up to 100 custom themes and 512 KiB; names are limited to 1–80 characters. A save made from stale data is rejected instead of silently overwriting another window's change, a file from a newer version is preserved read-only, and a damaged file is set aside as `.corrupt-*.bak`. The first run after this change copies your existing theme, preferences and order from the old browser storage once and leaves the originals in place. There is no terminal palette editor or theme import/export surface.

The Control Plane window is gone: it had no working actions. The search row that used to open it ("control plane", "dashboard") now opens Settings. Quick Commands is the one task runner; saved workspaces and task history in settings are still read and preserved.

### Settings-only graceful exit

**Exit JasonShell** is initiated only from Settings and opens a cancel-first confirmation warning that unsaved work will be lost. Opening the confirmation, Escape, and Cancel are benign: they neither save nor discard edits, hide Settings, start cleanup, nor admit final exit. Confirm sends the path-free `request_shell_exit` once and displays **Exiting JasonShell**; after acceptance, no renderer reply is required. Duplicate requests do not reset the native deadline. Existing save and editing flows remain available; this feature does not add a draft handshake or recovery screen.

After acceptance, the native JasonShell process exits within three seconds. This hard exit is independent of Tauri and cleanup completion. JasonShell-owned Quick Command job trees are verified when possible; verification may fail without blocking exit, and the kernel kill-on-close fallback is not a verified-drained result. AppBar and Explorer work is best effort and early, and never blocks exit. Only preaccept rejection is reported in the UI; there is no postaccept status, recovery screen, retry, or retained/reportable failure state. This is JasonShell exit, not an OS shutdown or whole-PC restart operation; no OS power action is performed. Live Windows/AppBar acceptance remains consent-gated and is not claimed here.

Two other confirmed actions end the shell through this same graceful path rather than by killing it: installing an update you confirmed in **Settings > Updates & power**, and the installer's "close JasonShell" step after you answer Yes in Setup. Neither runs unattended.

Quick Command launch requires Windows job assignment at process creation, available on Windows 10 and later. If Windows cannot assign the job atomically, JasonShell refuses the launch rather than starting an untracked process.

### Panel motion and backdrop

- Sound, Calendar, Tray and Quick Launch start building their panel when you hover or focus their launcher, so the click usually finds the panel ready; Sound shows its last known state at once and refreshes it. An unused panel is still freed after 10 minutes hidden.
- Search, audio, calendar, notification center, island panel, tray, Quick Launch, speech history, Quick Commands, Settings and Process Manager play a short (at most 140 ms) exit when you dismiss them with Escape, the close button, their launcher or by clicking away; the bars, menus, task gallery/preview, Stack Browser, terminal and speech indicator hide at once. Reduced motion or Windows animations off hide panels without motion.
- **Settings → Appearance → Panel backdrop** (`Auto`, `On (experimental on Windows 10)`, `Off`): on Windows 11 22H2 or later, `Auto` shows an acrylic or mica backdrop behind those panels; on Windows 10 only `On` tries a blur and falls back to opaque on failure. High contrast, transparency effects off, battery saver, remote sessions and `Off` always give opaque panels, and only themes whose text keeps its contrast (about half of the built-ins) become translucent. Settings, Quick Commands, Process Manager and Search that were built opaque pick up a newly allowed backdrop after the shell restarts; Settings says so.

### Moving and resizing panels

- Terminal, Quick Commands, Settings, Process Manager, speech history, the island panel and centered search can be moved sideways and resized. Tray, audio, calendar, notification center, anchored search and the network card stay fixed. There is no OS window frame.
- Drag blank header space to move the panel left or right; it stays flush under the top bar (centered search keeps its height). Buttons, tabs and fields in the header never start a drag. Drag a side or bottom edge (or corner) to resize; sides grow and shrink around the panel's center. Panels stop 8 px short of the screen edge. **Esc** cancels a drag. Double-click an edge to reset the size.
- Keyboard: **Alt+Shift+Left/Right** moves, **Alt+Arrows** resizes, **Alt+Home** resets the size, **Alt+Shift+Home** re-docks under its launcher. The change is saved 400 ms after the last key. Keys typed in a field or the terminal are left alone.
- A header chip shows the state (Default, Moved, Remembered, Adjusted) and flashes **Saved** after a change. Position and size are remembered across restarts; a panel docks under its launcher until you move it, and is nudged back on screen if the monitor changed (Adjusted).
- Details: `docs/architecture/movable-panels.md`.

### Top bar

- hosts shell controls and search entry
- opens settings, search, Stack Browser, terminal, Quick Commands, tray, audio, and calendar
- reserves AppBar work area on the primary monitor
- shows system status next to the clock: system-drive free space (opens Process Manager), network and battery (read-only; battery turns amber at 20% and red at 10%). Disk is off by default; switch them under Settings → Bars & clock → Top bar widgets. Narrow bars hide disk first, then network. CPU and memory are no longer chips in the bar: they appear in the island panel below
- shows a centered island pill that pages between Media (track and artist, or Nothing playing) and Weather (temperature and condition for your city) with small dots for the page; scroll over it or focus it and use the arrow keys, Home and End to page. It jumps to Media once when music starts, and is tinted by the album art or the sky. When CPU or memory reaches 85% it briefly says "CPU high", "Memory high" or "High", then keeps a small chip or RAM icon and a red or amber glow until the value drops below 80%; exact percentages are only in the panel. While the pill is on and a city is saved, Rust refreshes that city's current conditions every 15 minutes. Click it to open a panel just below the bar with two tabs, Media (track, a live waveform of your speakers' actual output level, previous/play-pause/next controls, CPU and memory rings) and Weather (current conditions, next-hour rain, 12-hour curve, 5-day range and details for cities you type in; data from Open-Meteo, sent only after you add a city, no location access). Wide panels add a radar card (narrow ones a Radar tab in the graph): a dark map with place names in your browser language and the last hour of rain on top; drag, scroll or use the arrow keys, + / - and 0 to move it. While the radar is shown, only the map tile coordinates you look at are fetched by the app from OpenFreeMap (base map) and RainViewer (radar); nothing is stored on disk. Switch tabs with the dots, the side buttons, the mouse wheel over the title, 1/2 or Ctrl+PageUp/PageDown; click the city name to pick from your saved cities (with a filter), or press `[` and `]` to change city. Opened from the pill, the panel shows the page the pill shows (Media during a CPU/memory alert); otherwise it reopens on the last tab you used, or on Media when music started since you last closed it; Escape, a second click or clicking away closes it, and the play/pause button at the left of the pill (or a middle click) toggles playback without opening the panel. The pill hides itself when the bar is too crowded for it (roughly under 1100px wide with default controls). Switch it off under Settings → Bars & clock → Now playing island. No album art or track progress
- adds a third island tab, News (also the pill's third page, showing the top headline): a Google News-style feed from a fixed list of outlets (BBC News, NPR, The Guardian, Ars Technica, The Verge, NASA, ESPN) with Top stories grouped by event, a For you list, Local (from your Weather default city) and topic sections, Full coverage for a story, and an in-panel reader where an outlet allows it (otherwise Open original in your browser). Learning is local: what you read and the More/Less like this choices tune For you on this PC only, nothing is sent anywhere, and the feed is fetched by the app from the outlets only while the tab is used. Under Following you can follow topics, hide outlets, Pause learning or Forget my reading. You can add up to five outlets of your own by pasting an https feed address (RSS or Atom; the app checks that it answers like a public feed, refuses addresses that point at your own machine or network, and takes the name from the feed); they live on this PC only and can be removed again. Local now also covers Canada, Australia, Ireland, India and Germany (English), chosen from your Weather default city. The outlets' licensing for display and reading in an app is still being confirmed, so treat the list as provisional.
- shows the current virtual desktop next to the clock when you have more than one (click it to open Task View); Settings → Bars & clock → Show windows from all desktops lists windows from every desktop in the bottom bar (off by default)
- can show a task strip on your other monitors: Settings → Bars & clock → Show bars on other monitors (off by default) gives every secondary monitor a bottom strip listing only that monitor's windows, plus a clock. It is read-only (click to switch to a window; no launchers, previews or menus) and has no top bar. A monitor where Windows still shows its own taskbar is skipped, so turn off "Show taskbar on all displays" in Windows taskbar settings to use it there. Not yet smoke-tested on real multi-monitor hardware
- has a notification center: the bell opens a flyout listing recent Windows notifications (grouped by app, dismissable, with an unread badge) and your Quick Command completions, plus a Do Not Disturb switch that silences JasonShell's own banners and chimes (they stay listed) and follows Windows Focus Assist unless turned off. Reading other apps' notifications needs Windows notification access and a packaged or development-registered identity (`scripts/register-notification-identity.ps1`); without it only JasonShell's own entries appear. Do Not Disturb does not silence other apps' Windows toasts, and JasonShell never changes Focus Assist. Clear all removes only the Windows notifications shown in the list (plus JasonShell's own entries), never ones you cannot see

### Bottom bar

- shows Explorer taskbar pins as the launcher source
- shows open-window task tiles and previews
- grouped tiles use neutral inline counts with Ribbon window marks for small groups and a Matrix collection glyph for larger groups, retaining the app icon
- grouped-window galleries show inline thumbnail cards: Ribbon for two or three windows when width permits; otherwise Matrix with at most three columns and two visible rows, scrolling vertically for additional windows
- overflowing task tile labels and individual gallery titles scroll on hover or keyboard focus after 600ms: 40px/sec to the end, hold 2s, return at the same speed, hold 3s, then repeat. Fitting titles stay still; leaving both hover and focus restores ellipsis. Reduced motion keeps titles still and full title text remains accessible
- gallery arrows navigate spatially; Home/End reach first/last windows, and Tab reaches the selected window’s separate activation and Close controls
- inline thumbnails can be live, captured, or unavailable; window actions remain available when preview capture fails. Live Windows/DWM and mixed-DPI verification remains consent-gated
- grouped tiles (two or more windows) offer **Open in Process Manager**, **Pin to taskbar**, and **Close all windows** on right-click, without opening the gallery first
- **Close all windows** sends normal close requests to the selected group's captured, still-current windows; apps can keep unsaved-work prompts open, and this action does not force-kill processes
- the window Close action is request-only: it asks the app to close (apps may keep a save prompt open) and never force-kills or elevates; use Process Manager to end a process
- holds only Quick Launch and the task strip; the Process Manager launcher is a reorderable top-bar icon next to the microphone
- reserves AppBar work area on the primary monitor

### Quick Launch

- uses current Explorer taskbar pins
- launches pinned apps from the native panel
- stays tied to the bottom bar launcher source of truth

### Stack Browser

- browse folders
- file operations
- Git status refresh runs one `git status --porcelain=v2 --branch` plus the two `diff --numstat` reads concurrently (three `git.exe` processes when warm, down from seven); repository identity and the remote URL are cached per repository and re-validated against file stamps and a short TTL.
- Git status uses a current-repository identity snapshot: ordinary navigation within the same repository verifies canonical context, reuses the lightweight summary, and avoids new summary/enrichment scans; destination badges are shown only after that context validation
- the lightweight summary covers branch, porcelain counts, and badge paths. Remote URL and ahead/behind data are deferred metadata; the full Git workbench keeps its existing enrichment behavior
- **Refresh** and successful local Git mutations, including editor saves, invalidate the repository snapshot. A locally successful commit still invalidates it when a follow-up push fails. Stale refresh generations are ignored; failed summary or metadata refreshes retain the last good snapshot
- while Stack Browser is visible, including when unfocused, external filesystem changes automatically refresh visible rows and Git status. Repository watching covers the canonical worktree plus the actual Git directory and common metadata directory (up to three native notification roots), so changes outside the shown subfolder are included; non-repository folders watch the current folder
- external notifications are event-driven, debounced, coalesced, and single-flight with one dirty follow-up. Refreshes update rows in place and preserve drafts, viewport, search, selection, and focus. Hiding, closing, unmounting, or leaving the repository stops the watch; reopening catches up. Watch errors expose a path-free diagnostic and **Refresh** fallback without discarding the last good snapshot
- watching uses native Windows directory notifications, not Git interval polling, new dependencies, or persistence
- **Open with** for files enumerates Windows-registered association handlers for the file extension. Labels and presentation-only IDs come from Windows; this is not a list of every installed app and its order is not guaranteed to match Explorer
- selecting a handler re-enumerates the current exact handler identity, then invokes it through the Shell `IDataObject` path. Renderer IDs are never executable authority; there is no executable fallback, default-association write, or saved app list
- the **Choose app...** route remains the native Windows picker and is available even when no registered handlers are returned
- the submenu keeps loading, empty, and error states explicit, guards stale lookups, and supports pointer grace plus keyboard entry/return navigation. Native association/picker and packaged-app smoke remain unverified
- In Stack Browser, drag selected rows onto a different folder row to move the drag-start selection there without using the clipboard or overwriting existing items. The local pointer gesture is carried through release; background, file-row, self, selected-folder, stale, and linked (symlink/junction) targets do nothing. OneDrive files and folders behave as ordinary rows: copying downloads their content, and cutting something out of OneDrive copies, verifies, then deletes it (no undo). The OneDrive root cannot be moved, and Delete refuses OneDrive items. External native drops still copy into the open folder; HTML drops retain their existing destination and modifier behavior.
- Dragging from Stack Browser across the popup viewport to Explorer or another Shell target requests a copy-only native Shell/OLE transfer. Mixed-parent drags are unsupported. Returning to the same popup with an exact matching source does not copy or commit a local move. Live Windows transfer, cancellation, focus, and link handling still need consent-gated smoke; a returned `copied` effect does not verify destination contents.
- After moving `report.txt` into `Archive`, click **Undo move** or press `Ctrl+Z` in the folder view to put it back. Undo covers the latest eligible same-volume move batch made by local drag, cut/paste within Stack Browser, or Shift-drop. It never overwrites an occupied original name. Copies, cross-volume moves, and files cut in Explorer or another app cannot be undone. `Ctrl+Z` still undoes typing in text fields.
- Select files or folders and confirm **Delete**, then click **Undo delete** or press `Ctrl+Z` to restore the batch without overwriting anything. Stack Browser uses JasonShell recovery storage, not the Windows Recycle Bin. Items on another volume stay in place. Undo tracks only the latest eligible action. For manual recovery, look under `%LOCALAPPDATA%\com.jnev1.jasonshell\stack-deleted`: each item’s `manifest.json` records its original path, and its `payload` folder holds the item.
- Changes, History, Stashes, and Branches views
- fetch / pull / push / checkout / create branch actions

### Persistent terminal panel

- ConPTY-backed terminal sessions
- xterm rendering fed by a per-session raw-byte Channel (coalesced frames, bounded replay buffer for panel reloads, no polling)
- tabs and splits; every pane header has an **×** that closes just that pane (closing a tab's first pane keeps its other panes and the tab)
- pane keys (defaults): `Alt+Arrow` moves focus to the pane in that direction, `Alt+Shift+=` split right, `Alt+Shift+-` split down, `Ctrl+Shift+W` close pane, `Ctrl+Up`/`Ctrl+Down` previous/next command (was `Alt+Up/Down`). Rebind them in **Settings → Terminal keybindings**; shortcuts show in button tooltips and the terminal Actions menu. Global shortcuts take precedence.
- profiles: Windows Terminal, Git Bash, PowerShell
- command/output history and shell integration support

### Quick Commands

- saved commands
- live transcript
- run history
- direct command replay
- Layout: a command list beside a console with **Output**, **History** and **Edit** tabs. The panel opens 460 px wide; below 400 px the list becomes a dropdown plus a **More actions** menu. Several commands can run at once; Enter is refused only while another launch is starting or that command is already running.
- Keys: **Enter** on a row runs it, **F2** renames it inline, **+** adds a draft command, **Ctrl+E** edits, **Ctrl+S** saves, **Ctrl+Enter** saves and runs, **Ctrl+Shift+I** jumps to a waiting prompt. Leaving an edit with unsaved changes asks **Keep editing / Discard / Save and switch**. **Esc** closes one layer at a time: rename, dialog, form, editor, then the panel.
- Declared inputs: in **Edit** a command can declare up to 16 inputs, each **text** or **secret** (text length 1-4096, default 1024). Use `{name}` in the command or arguments; write `{{` for a literal brace. Running asks for the values in a form first. Text values go to the command as environment variables named `JS_INPUT_<NAME>`: in a script block `{name}` becomes `${env:JS_INPUT_<NAME>}`, and in a direct command each value is passed as one argument. A secret is delivered only as an environment variable (set its name, or use the default), never in the command line. Save is refused for an unknown placeholder, a secret used as a placeholder, a `$` right before a placeholder, or a placeholder in the program path. Placeholders only apply to commands that declare inputs, so existing commands are unchanged.
- Remembered values: text values are remembered per command (up to 256 commands, 16 values each) in `jasonshell-quick-command-inputs-v1.json` in the app's local data folder. A value equal to the input's default is not remembered, and a remembered value that no longer fits (longer than the current max length) is ignored. Values that look like secrets (for example starting `sk-`, `ghp_`, `Bearer`, or `--token=`) are never remembered, even in a text input, by design. Input values cannot contain control characters (line breaks, tabs, escape). Secrets are never saved, shown again or prefilled, and are cleared after a run, cancel, failure or when the panel hides.
- Search Enter, **Ctrl+K → Run**, hotkeys, voice and the CLI open the panel with the form focused when a command still needs a required input; they never carry the values.
- Limits: secrets of 4 or more characters are masked in output and history on a best-effort basis (a few trailing characters of output may be held back briefly while they could start a secret), and the running command's environment is readable by other processes of the same user. `.bat`/`.cmd` direct commands refuse values containing `"`; a batch script sees a trailing `\` in a value doubled; a direct `cmd /c` or `pwsh -Command` re-parses its values. An older JasonShell build ignores declared inputs, runs `{name}` as literal text and drops the inputs the next time it saves settings.
- runs that finish and save history while Quick Commands is hidden show a top-right banner with a short chime. Click it to open that exact run in **History**, or dismiss with **×**. Banners expire after six seconds; stopped runs and launch errors do not notify.
- The banner’s × button dismisses it; the ring counts down to auto-dismiss. Hovering the banner or focusing its buttons pauses the countdown for up to 30 seconds. Pick the chime in **Settings → Completion sound** (Droplet by default; also Confirmation Trill, Quiet Tick, Kalimba Pluck, Marimba Fifth, Warm FM Bell, Settle) and use **Preview** to hear it. The files live in `src-tauri/resources/completion-sounds/`; swapping one for a short PCM WAV and rebuilding replaces it. Live Windows focus, DPI placement, and playback validation remain consent-gated.

### Search

- centered search UI
- apps, windows, settings, folders, commands
- Everything results when available
- The configured Search shortcut (default `Ctrl+Space`) now uses native trigger-cycle ownership: one immediate queued toggle, with its trigger repeats/release consumed even after Search hides or the modifier is released. Other shortcuts retain OS registration dispatch; ordinary Space and unrelated chords pass through. Hook/dispatcher startup failure is explicit; busy dispatch fails open for the whole gesture. Injected events pass unchanged and cannot end physical ownership.
- Cross-process Windows acceptance remains unverified: closing Search over playing YouTube must still be checked with consent, along with ordinary Space behavior. The original leak event/root cause is not proven. Orderly shutdown drains owned releases for at most 250ms; abrupt exit, hook timeout/removal, and desktop transitions cannot guarantee suppression. See `docs/evidence/search-shortcut-native-acceptance.md`.
- **Result actions (`Ctrl+K`)**: opens an action list for the selected row (the **Ctrl+K** button does the same with the mouse). Type to filter, arrows and Enter to run, Esc closes only the list. Apps: open, run as administrator, open file location, copy path or name. Folders: open, open in terminal or Stack Browser, pin, copy. Windows: focus, minimize, maximize, restore, snap, center, request close. Quick Commands: run, open in panel, copy label. Calculator: copy result or expression. Web and bookmarks: open, copy URL. Clipboard rows: copy, paste to the previous window, delete. Closing a window and deleting a clipboard entry ask for a second confirmation and expire after 10 seconds.
- **Clipboard history**: off by default; enable it in **Settings → Search**. It keeps the last 25 text copies (each up to 16 KiB) in memory only, never on disk, and clears when you turn it off, lock the session or exit. Copies from password managers and other apps that mark their clipboard data as private, and JasonShell's own copies, are skipped. Type `clip ` followed by optional text, or pick the **Clipboard** scope, to list entries as single-line previews.
- **Window snap**: type `snap left`, `snap right`, `snap top left`, `snap left third`, `maximize`, `center` or `restore` to arrange the window that was in front before Search opened, or use the window row actions. Tiles fit the monitor work area (so the bars stay clear) of the window's current monitor. JasonShell's own windows, windows running as administrator, hung and hidden windows are refused with a message.
- **Plugins**: drop a declarative JSON manifest into `%LOCALAPPDATA%\JasonShell\search-plugins\` and enable it in **Settings → Search**; plugins are off until you enable them, load no code, and can only open an http(s) URL, open an existing local file or folder, or run an existing saved Quick Command. Example (`work.json`):

  ```json
  {
    "schemaVersion": 1,
    "id": "work",
    "name": "Work shortcuts",
    "entries": [
      { "kind": "static", "id": "wiki", "title": "Team wiki", "keywords": ["wiki"], "action": { "type": "openUrl", "url": "https://wiki.example.com/" } },
      { "kind": "template", "id": "docs", "title": "Search docs", "keyword": "docs", "action": { "type": "openUrl", "url": "https://docs.example.com/search?q={query}" } },
      { "kind": "static", "id": "proj", "title": "Project folder", "action": { "type": "openPath", "path": "C:\\Work\\Project" } }
    ]
  }
  ```

  Type `docs rust lifetimes` to run the template. Schema, limits and every error are in [docs/search-plugins.md](docs/search-plugins.md).
- Search usage ranking and the centered panel size are stored by the shell (not in browser storage) and survive restarts.

### Screen snipping

- starts only from the exact live top-bar renderer instance or the trusted native snipping hotkey dispatcher; other panel renderers cannot invoke the start command
- capture/focus origin is a supported concrete registered ordinary shell surface or an external app; live origin epochs and HWND/PID/thread identity reject stale or recycled targets
- freezes all currently enumerated monitors before creating capture overlays; normal top/bottom bars, panels, and their tooltips remain in the capture, while snipping overlays and the prior preview are capture-excluded
- binds the first backend-accepted monitor pointer-down to the generation; the crop is converted from trusted native monitor metadata
- publishes automatic Copy immediately after hidden preview preparation and before showing the preview; the reported result remains truthful for committed, warning, rejected, or publication-unknown outcomes
- keeps a non-activating preview with **Copy**, **Save**, and **Dismiss** actions; Save uses a backend native PNG picker and sibling-file atomic publication, and picker cancellation writes nothing
- keeps save operations pinned to their generation/image and refuses replacement while the picker is active
- uses path-free IPC, exact concrete-window authorization, binary per-monitor image responses, scoped snipping capabilities, bounded helper deadlines, and capture/staging budgets

Wry 0.54.4 is locally patched only because released Wry 0.56.1 is incompatible with the current `tauri-runtime-wry ^0.54.0` line. Retain the vendor path and removal-before-drop fix until a compatible official dependency upgrade replaces it.

Snipping has no annotations, spanning mode, autosave, capture history, upload, or renderer-supplied paths/handles. The runtime remains scoped to the existing primary-monitor AppBar shell ownership; multi-monitor capture is a snipping capture operation, not multi-monitor AppBar ownership.

### Keyboard shortcuts

- eight configurable global shortcuts: Search `Ctrl+Space`, Terminal `Alt+Backquote`, Stack Browser `Alt+1`, Speech transcription `Ctrl+D`, Screen snipping `Alt+S`, Process Manager `Alt+P`, Settings `Alt+O`, and Quick Commands `Alt+Q`
- the first five bindings retain their existing behavior; Process Manager and Settings hotkeys and launcher buttons toggle their mounted surfaces. Reopening Process Manager selects Processes; hiding Settings retains its theme draft. Explicit Process Manager task/context-menu requests still show and focus the requested PID
- shortcut edits use an explicit draft/save transaction; **Reset** stages all eight defaults, **Save** applies them together, and **Cancel** restores committed values
- upgrade inference is conservative: an omitted new field keeps its default only when available; if its chord is owned by an existing binding (including a prior `Alt+Q` owner), the existing owner remains active and the newcomer is inactive until repaired. Omitted new fields remain omitted through unrelated settings writes and restart until a successful strict eight-field Save
- the five shortcut IPC commands are Settings-only and require the exact registered, visible, focused Settings instance. Capture retains OS registrations, redirects acknowledged events to Settings without executing actions, and retires on lifecycle loss or lease expiry. Process Manager permissions are unchanged
- failed registration or persistence uses the exact prior verified native snapshot for restoration; partial rollback is reported truthfully rather than claiming inactive slots were restored
- **Custom shortcuts**: **Settings → Keyboard shortcuts → Custom shortcuts** lets you bind up to 16 more chords to actions: toggle or open Search, Terminal, Stack Browser, Quick Commands, Settings, Process Manager, start a snip, run or stop a saved Quick Command, set volume, mute, switch theme, snap the foreground window, open a folder in the Stack Browser, or start voice commands. They use the same capture, Save and Cancel transaction as the eight standard shortcuts and are rejected when they conflict with a standard chord, `Ctrl+A/C/V/X/Y/Z` or `Alt+Space`; a binding that fails to register is reported per row. Pressing a custom shortcut is you acting, so it does not need the automation switch below.

### Process manager

- sortable process metrics
- guarded end-process action
- live process inspection
- two tabs: **Processes** and **System Info**; each opening starts on Processes
- switching tabs preserves the process filter, sort, expanded groups, and viewport
- process rows refresh every 1 second; System Info reads native cache snapshots on a 2-second live, 15-second storage, and 60-second inventory cadence
- System Info shows whole-machine Overview, Storage, Sensors, Network, and Hardware sections. Whole-machine metrics are independent of the process filter; network traffic is shown per adapter and is not misleadingly summed
- System Info is cache-only at IPC read time. Native work is admitted only for the visible, focused, current registered Process Manager instance and is rejected when its open generation or tab revision is stale
- unsupported or unverified readings remain explicitly unavailable. CPU is unavailable on multiple processor groups or more than 64 logical processors; GPU usage is the busiest physical engine rather than adapter-total usage; dedicated VRAM excludes UMA shared memory
- temperatures report unavailable with `provider_not_verified` when no supported already-running provider is verified. JasonShell does not start a sensor provider or request installation/admin access
- storage distinguishes total free space from **Caller-visible capacity (quota-aware)**. Selected drive probes are bounded by a 1,500 ms helper deadline, with limits on roots and concurrent probes; timed-out children are killed and waited/reaped before their slot is released, including indefinite retention when Windows cannot reap them
- hardware inventory is allowlisted: CPU/GPU names, counts, RAM, Windows version, and SMBIOS board/BIOS vendor/version only; serial numbers, MAC addresses, UUIDs, and keys are not collected
- System Info has no battery/history/charts/actions and does not add a launcher, icon, or separate window

### Workspaces and automation

- workspace profiles persist metadata, pins, aliases, declared tasks, startup plans, and reserved restoration status
- workspace activation returns a plan; it does not restore windows or run startup commands
- startup commands are not executed automatically
- automation parsing and validation exist for safe first-party intents
- automation forwarding accepts read-only and UI-navigation verbs, and a fixed set of mutating verbs only when **Settings → Automation → Allow automation to make changes** is on (default off); forwarded payloads are never executed, only validated argv is dispatched through the shared verb registry (see the CLI table below)

### Voice commands

Voice command mode reuses the speech model but matches what you say against a fixed list instead of pasting text. Start it with the **Voice command** shortcut in **Settings → Keyboard shortcuts** (it counts as one of the 16 custom shortcuts) or `jason-shell.exe --allow-local-automation --json voice` with automation changes allowed; press again to finish. Listening stops after 10 seconds. Only exact whole phrases match: `open search|terminal|stack|quick commands|settings|process manager`, `start snip`, `mute`, `unmute`, `toggle mute`, `snap left|right|top|bottom|top left|...`, `maximize window`, `center window`, `restore window`, `search for <text>`, `set volume to <number>`, `run <Quick Command label>`, `stop <Quick Command label>`, and `switch theme to <theme name>`. An ambiguous or unknown phrase does nothing and says so. What was said stays in memory: it is not saved to speech history, the clipboard or logs. Opening panels always works; running or stopping a Quick Command, volume, mute, theme and snap by voice also need **Allow voice commands to make changes** in Settings (off by default).

### Single instance, CLI forwarding, and shell lifecycle

JasonShell runs one shell per Windows session and user. A second launch never starts a second shell: it forwards its arguments to the running one and exits.

```powershell
jason-shell.exe --allow-local-automation search            # toggle centered Search
jason-shell.exe --allow-local-automation terminal          # toggle the terminal panel
jason-shell.exe --allow-local-automation stack             # toggle the Stack Browser
jason-shell.exe --allow-local-automation quick-commands    # toggle Quick Commands
jason-shell.exe --allow-local-automation settings          # open Settings
jason-shell.exe --allow-local-automation process-manager   # open the Process Manager
jason-shell.exe --allow-local-automation snip              # start a screen snip
jason-shell.exe --allow-local-automation providers list    # list built-in search providers
jason-shell.exe --allow-local-automation --json status     # running state as one JSON line
jason-shell.exe --allow-local-automation quick-commands list   # ids and labels of saved Quick Commands
jason-shell.exe --allow-local-automation themes list       # ids and labels of themes
jason-shell.exe --allow-local-automation search query "text"   # open Search with text typed in
jason-shell.exe --help                                     # print help (no shell started)
```

These changing verbs also need **Settings → Automation → Allow automation to make changes** (off by default; only the Settings window can turn it on):

```powershell
jason-shell.exe --allow-local-automation quick-command run <id>    # run a saved Quick Command (input prompts open the panel)
jason-shell.exe --allow-local-automation quick-command stop <id>   # stop its active run
jason-shell.exe --allow-local-automation audio volume 40           # master volume 0-100
jason-shell.exe --allow-local-automation audio mute toggle         # on | off | toggle
jason-shell.exe --allow-local-automation theme set <id>            # switch theme
jason-shell.exe --allow-local-automation window left               # arrange the foreground window (left, right, top, bottom, quarters, thirds, maximize, center, restore)
jason-shell.exe --allow-local-automation speech toggle             # start or stop dictation
jason-shell.exe --allow-local-automation stack open C:\Work        # show an existing folder in the Stack Browser
jason-shell.exe --allow-local-automation voice                     # start or stop voice command mode
```

- Security gates: every verb needs `--allow-local-automation`; changing verbs also need the Settings switch. Changes run one at a time, at most 5 per 10 seconds, and only verb and outcome (never arguments) are audit-logged. `--json` prints one line `{"v":1,"ok":...,"status":...,"code":...,"message":...,"data":...}`. Workspace and destructive verbs are always rejected. `window <layout>` acts on the foreground window, which from a terminal is that terminal.
- Transport: `\\.\pipe\JasonShell-<session>-<SID-hash>`, current-user DACL only, remote clients rejected, 16 KiB frames, 2 s I/O deadlines. The local opt-in flag is required; workspace activation/deletion are rejected over forwarding.
- Exit codes: `0` accepted (a bare second launch is a benign no-op), `2` rejected or unsupported, `3` error or timeout from the running shell, `4` a shell holds the instance mutex but its pipe is unreachable (no second shell is started).
- Output goes to the attached console even though the executable is GUI-subsystem; debug builds may set `JASONSHELL_ALLOW_MULTIPLE_INSTANCES=1` to disable enforcement.
- Explorer restart (`TaskbarCreated`), display/DPI/work-area changes, session lock/disconnect and sleep/resume, AppBar `ABN_*` notifications and `WM_ENDSESSION` are handled by one hidden lifecycle window feeding a debounced, idempotent worker. Fullscreen detection keeps its foreground check but is woken by `ABN_FULLSCREENAPP` and polls at 1 s (250 ms if callback registration failed).
- A same-executable watchdog (`--internal-shell-watchdog`, internal use only) waits for the shell process. If the shell dies while still owning a hidden Explorer taskbar, it shows the taskbar again, restores the recorded baseline work area, and clears the crash marker only after both are verified. It never relaunches the shell.

### Other surfaces

- audio
- calendar
- settings
- tray

## Install, updates and releases

Build an installer with `npm run release:build` (add `-- --dry-run` to print the plan without building; `-- --out <dir>` changes the output folder, default `dist-release/`). It checks that `package.json`, `src-tauri/Cargo.toml`, `src-tauri/tauri.conf.json` and `Cargo.lock` carry one version, builds a per-user NSIS installer (no administrator rights; WebView2 is fetched silently if missing), and writes `SHA256SUMS.txt`, `size-report.txt` and `release-manifest.json` next to it. See [docs/release.md](docs/release.md) for environment variables, the GitHub workflow and what is still unverified.

- **Unsigned by default.** Without a code-signing certificate configured at build time the installer is unsigned, Windows SmartScreen will warn, and the build log and `release-manifest.json` say so. No signing key or certificate is generated or stored in this repository, and no signed release has been published.
- **Install and uninstall never kill the shell.** If JasonShell is running, Setup asks first and then has the shell exit the same way **Exit JasonShell** does (taskbar restored); silent installs refuse instead. Setup does not add JasonShell to Windows startup and does not start it on its own. Uninstall keeps your settings, state and speech models.
- **Updates are opt-in and Settings-only.** **Settings > Updates & power** can check for, download and install an update, but only when the build was configured with a public key and an endpoint (explicit, or derived from the GitHub repository); otherwise it says updates are not configured. Nothing downloads or installs automatically, the package signature is verified, downgrades are refused, and installing needs your confirmation of the exact version, after which the shell exits gracefully and the installer runs.
- Live installer, upgrade, uninstall and update-flow behavior has not been smoke-tested; the consent-gated checklist is in `docs/smoke-test-windows.md`.

Other tooling: `npm run motion:check` verifies the generated spring-motion tokens in `src/ui/tokens.css` against `scripts/generate-motion-tokens.mjs` (`npm run motion:generate` rewrites them; `npm run check` runs the check).

Startup memory: only three of the shell windows (the two bars and search) are created at startup; every other window, including the right-click menu, the dictation indicator and the Quick Command banner, is created on first use (first open is about 160-250 ms) and nothing is built in the background ahead of use. Stateless windows (flyouts, hover previews, the network card, the overlays and Process Manager) are destroyed after 10 minutes hidden; terminal, Stack, Settings and Quick Commands keep their window once opened because state lives in it. A hidden window's web view is also told it is hidden (2 s after the hide) and trimmed to a low memory target (after 1 minute), then restored before the next open shows; the terminal, Stack and Quick Commands are only trimmed, never paused. In an isolated measurement 17 hidden windows used about 1060 MiB against about 479 MiB for the startup set ([details](docs/performance/2026-11-24-tier3-windows.md)).

## Project layout

Verified paths in this repo:

- `src/` - frontend app code
- `src-tauri/` - Rust backend and Tauri integration
- `scripts/` - bootstrap and smoke scripts
- `tests/` - automated tests
- `docs/` - repo documentation

## Config and environment notes

- The repo-local Cargo compiler wrapper preserves a configured Blaze/ra-jit workspace wrapper for application code, but compiles build scripts directly. This avoids the Windows ra-jit build-script stub printing CLI help instead of emitting Tauri's resource/link directives (which can cause startup `0xc0000139`). The native launcher also avoids CMD's 8,191-character argument limit. `npm run tauri`, `npm run cargo:check`, and `npm run cargo:test` prepare it automatically in `.local/`; before invoking Cargo directly in a fresh checkout, run `node scripts/prepare-rustc-wrapper.mjs`. No global Cargo configuration changes are needed. After adding this workaround to an already-built checkout, touch `src-tauri/build.rs` before rebuilding so Cargo replaces any cached stub.
- `JASONSHELL_TERMINAL_SHELL_INTEGRATION=0` disables terminal shell integration
- `JASONSHELL_TERMINAL_SHELL_INTEGRATION=false` also disables it
- `JASONSHELL_TASKBAR_NATIVE_HOOKS=0` disables native taskbar hooks
- Observability: the shell writes a daily-rolling log to `%LOCALAPPDATA%\JasonShell\logs\jasonshell.<date>.log` (7 files kept; non-blocking and lossy, so logging never stalls the UI). `JASONSHELL_LOG` sets the filter in `tracing` env-filter syntax (default `warn,jason_shell=info`; e.g. `JASONSHELL_LOG=debug` or `jason_shell=debug`; an invalid value falls back to the default). At `debug` every IPC command logs its main-thread dispatch time, and slow dispatches (over 50 ms) and UI-thread stalls (probe latency over 100 ms, then 1 s) log at `warn`/`error` at any level. Command arguments, command text, clipboard, transcripts, terminal output, file contents, and environment values are never logged. The existing diagnostics export (`export_diagnostics`) gains an additive `performance` section: per-command dispatch counts/totals/max/p95, UI stall histogram, sampled event payload sizes, and process memory. `npm run perf:baseline` runs the ignored release-mode timing baselines in a separate target directory (`src-tauri/target/perf`) and never touches `src-tauri/target/release`

## Validation

Exact package scripts:

```powershell
npm run dev
npm run build
npm run preview
npm run check
npm run bindings:generate
npm run bindings:check
npm run themes:generate
npm run themes:check
npm run motion:generate
npm run motion:check
npm run release:verify-versions
npm run release:build
npm run test:node
npm run test:component
npm run test
npm run test:text-ratchet
npm run test:browser
npm run test:ram
npm run test:coverage
npm run test:native
npm run test:e2e:live
npm run docs:check
npm run docs:ledger
npm run cargo:fmt
npm run cargo:clippy
npm run validate:fast
npm run hooks:install
npm run test:search
npm run precargo:check
npm run cargo:check
npm run precargo:test
npm run cargo:test
npm run perf:baseline
npm run smoke:runtime
npm run smoke:fullscreen
npm run validate
npm run pretauri
npm run tauri
```

Validation note:

- `npm run test:component` uses `scripts/run-component-tests.mjs` to canonicalize the Windows Vitest CLI drive letter, preventing Node/Vite path-case differences from creating duplicate test collectors. Public commands and forwarded test arguments are unchanged
- Windows native behavior still needs manual smoke
- `npm run validate` runs the CI gates in order (check, docs:check, cargo:fmt, build, component tests, Node tests, browser fixtures, RAM suite, clippy, Rust tests); each stage is reported with its duration, a failure, signal, or spawn error never skips later gates, and any failed non-advisory stage makes the exit nonzero. `npm run validate:fast` runs the quick subset (check, docs:check, cargo:fmt, component and Node tests). `npm run hooks:install` optionally installs a pre-push hook for it. No live smoke is included. Test lanes, the text-test ratchet and the live/native opt-in lanes are documented in `docs/testing/README.md`.
- Reproduce the System Info visible journey with `pwsh -NoProfile -File tests/browser/system-info/run-visible.ps1 -WmuxProcessId <current wmux PID>`. This verifies mocked IPC, fixture navigation/modality events, and trusted CDP observation only; it does not verify native HWND, hardware, process termination, or live shell behavior. Dated snapshots and native acceptance gates live in `docs/weekly-health-remediation-2026-11-16.md`
- `npm run smoke:fullscreen` is part of the expected Windows smoke path
- snipping product/coordinator/save/hotkey/native-registry/runtime tests provide bounded automated evidence; the callback facade's pre-patch RED and current validation status are documented in `docs/evidence/snipping-postmerge-crash-evidence.md`, while the standalone native synthetic-region journey, real mouse/AppBar/mixed-DPI hardware, consumer paste, and crash resolution remain unverified

## Caveats

- prototype, not final shell product
- primary-monitor AppBar reservation is the current runtime target
- multi-monitor support is limited to the opt-in, read-only secondary-monitor task strips (off by default, not yet live-tested on real multi-monitor hardware); the top bar, launchers and the primary shell stay on the primary monitor
- workspace restoration is reserved and not implemented
- workspace startup commands are not executed automatically
- mutating automation verbs need the Settings switch (off by default); workspace and destructive verbs are always rejected
- installer, update flow, lazy-window first open, speech session-end unload, clipboard history, window snap, custom hotkeys and voice commands have automated evidence only; live Windows smoke is pending and consent-gated
- builds are unsigned unless a certificate is configured; the updater is disabled unless a public key and an endpoint (explicit, or derived from the GitHub repository) are configured
- lifecycle handling (Explorer restart, display/DPI, session/power, end-session, watchdog) is covered by unit and hidden-window tests only; live behavior needs consent-gated smoke
- tray behavior needs caution
- native Windows behaviors require manual smoke
- snipping's native journey remains pending; automated fixtures do not prove live HWND discovery, GDI capture, compositor timing, clipboard paste, or AppBar coexistence

## Documentation links

- `master_spec.md` - canonical behavior and architecture
- `package.json` - exact scripts and toolchain entrypoints
- `scripts/bootstrap-windows.ps1` - first-run bootstrap path
- `docs/` - repo docs and smoke references

## Credits

Island weather radar: map rendering by [MapLibre GL JS](https://maplibre.org) (BSD-3-Clause, bundled); base map tiles by [OpenFreeMap](https://openfreemap.org) using the [OpenMapTiles](https://openmaptiles.org) schema (CC-BY 4.0) and [OpenStreetMap](https://www.openstreetmap.org/copyright) data (© OpenStreetMap contributors, ODbL); radar frames by [RainViewer](https://www.rainviewer.com). The map credits these sources on the map at all times.

Speech indicator fluid background adapted in-app from [Rare UI](https://rareui.com)'s [Fluid Orb](https://rareui.com/components/fluidorb), copyright (c) 2026 Swami Malode. Native WebGL only; no added runtime dependencies. Full MIT + Commons Clause + Attribution terms: [`src/lib/speechIndicatorOrb.LICENSE`](src/lib/speechIndicatorOrb.LICENSE). Not distributed as a standalone component or component library.
