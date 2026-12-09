# Island media tab: settings opportunities and Windows API surface (audit, 2026-12-09)

Read-only audit. Question: "For the media page in the island, what other playback/audio/media settings can I add? I'm not sure what Windows exposes."

Confidence legend for Windows API claims: **High** = documented public API the auditor is confident about; **Medium** = public API but behaviour is app/driver dependent or details unverified; **Low/Undocumented** = private COM, registry or reverse-engineered interface. No live Windows/WinRT run was performed (none assigned); all code claims below are from reading source.

---

## 1. Summary

- Today the Media tab exposes exactly: art/app icon, title/artist/album, paused/live badges, seek bar with extrapolated playhead and loudness wave, prev / play-pause / next, and a per-app mixer volume + mute row. There is **one** media-related setting in the whole app: the `mediaWidget` on/off switch ("Now playing island") on the Bars & clock page.
- The backend already uses only a slice of GSMTC: it reads `PlaybackStatus`, `IsPlayPauseToggleEnabled/IsNextEnabled/IsPreviousEnabled/IsPlaybackPositionEnabled`, title/artist/album/thumbnail and Start/End/Position/LastUpdated, and calls only `TryTogglePlayPause`, `TrySkipNext/Previous` and `TryChangePlaybackPosition`. **Shuffle, repeat, playback rate, stop, rewind/fast-forward, explicit play/pause, PlaybackType, AlbumArtist/Subtitle/TrackNumber/Genres and Min/MaxSeekTime are all available from the same objects and are unused.** These are the cheapest wins (no new crate features, same worker).
- A second, separate Core Audio module (`src-tauri/src/audio.rs`) already implements master volume, output/input device listing and **default-device switching via the undocumented `IPolicyConfig`**, plus a per-app session list, but only for the `audio-panel` window. The island cannot subscribe to the `audio` feed today (`state_feed/topics.rs:45`). Reusing it gives the island an output-device switcher and master volume cheaply.
- Windows does **not** publicly expose: EQ, loudness equalization toggle, enhancements toggle, spatial-sound format selection, exclusive-mode toggle, crossfade, lyrics, queue/up-next, like/favourite, track URL/ID, or the per-app output-device assignment (that one is undocumented `IAudioPolicyConfigFactory`).
- Key code issues: the OS "current" session always wins even when paused and another app is playing (Medium); the wave meter is whole-device, not the media app (Medium, documented); per-app volume is not event-driven and only covers the default `eConsole` render endpoint (Medium, documented); control failures are swallowed to `console.error` with no UI feedback (Low/Medium); wheel volume step ignores `deltaY` magnitude so precision touchpads jump (Low/Medium); `IsPlayPauseToggleEnabled` is the only play/pause gate (Suspected Low); Min/MaxSeekTime ignored (Low).

Top recommended settings (detail in section 4): (1) source selection policy + pin/blocklist, (2) shuffle + repeat buttons, (3) output device switcher, (4) per-app meter for the wave + wave on/off, (5) volume step size / wheel behaviour, (6) playback speed (podcast/video apps), (7) auto-pause on headphone/device change, (8) display options (art on/off, album line, remaining-time default, extra metadata).

---

## 2. Current state (verified in source)

### 2.1 Backend: `media` feed (GSMTC + Core Audio)

| What | Evidence |
|---|---|
| Transport actions accepted from the renderer are only `PlayPause`, `Next`, `Previous` | `src-tauri/src/media_session.rs:50-56` (`MediaAction`) |
| Worker requests: `Transport`, `Seek(f64)`, `Volume{scalar,claim}`, `Mute(bool)` | `media_session.rs:66-72` |
| Commands `media_control` (top-bar + island), `media_seek`, `media_set_volume`, `media_set_mute` (island only), each `authorize` + `while_running` + 3 s bounded reply | `media_session.rs:282-349`; `src-tauri/ipc/commands.json:876-913` |
| Event-driven worker: manager `SessionsChanged`, `CurrentSessionChanged`; per session `MediaPropertiesChanged`, `PlaybackInfoChanged`, `TimelinePropertiesChanged`. No polling | `media_session.rs:460-495`, `540-548` |
| Session choice: OS `GetCurrentSession()` by COM identity **first, regardless of status**; else `choose_session` (current id, first playing, first) | `media_session.rs:641-672`; `media_session/model.rs:234-240` |
| Snapshot fields read: AUMID -> display name, `PlaybackStatus`, `IsPlayPauseToggleEnabled`, `IsNextEnabled`, `IsPreviousEnabled`, `IsPlaybackPositionEnabled`, `Title`, `Artist`, `AlbumTitle`, thumbnail (art + palette), Start/End/Position/LastUpdatedTime, per-app volume | `media_session.rs:696-764`, `767-781` |
| Wire type `MediaSession` (no shuffle/repeat/rate/type/genre/track #) | `media_session/model.rs:45-72` |
| Control gate: checks the matching `Is*Enabled`, then fire-and-forget `Try*Async` (`.map(drop)`, result not awaited) | `media_session.rs:858-879` |
| Seek: re-reads timeline, requires `IsPlaybackPositionEnabled` + known duration, clamps to `[Start, Start+duration]`; Min/MaxSeekTime not consulted | `media_session.rs:788-806`; `model.rs:141-148` |
| Per-app volume: `IMMDeviceEnumerator::GetDefaultAudioEndpoint(eRender, eConsole)` -> `IAudioSessionManager2` -> session enumerator, matched to AUMID by package family or exe stem; read = first active match; set applies to all matches and **always unmutes** | `media_session/volume.rs:74-124`, `127-148`, `151-159`, `169-186`; matching rules `model.rs:170-196` |
| Volume re-read only on full refresh or after our own command; timeline ticks skip it | `media_session.rs:588-599`, `829-855` |

### 2.2 Backend: `audio-peak` feed (wave)

- `IAudioMeterInformation::GetPeakValue` on the **default render endpoint** (whole device mix), 33 ms poll (`audio_peak/policy.rs:3`), endpoint re-resolved every 2 s (`src-tauri/src/audio_peak.rs:137-164`). `master_spec.md:444` documents "the whole device mix, not just the now-playing app".

### 2.3 Backend: `audio` feed / Sound panel (separate module, not wired to the island)

- `src-tauri/src/audio.rs:6-13` `AudioState { master_volume_percent, output_devices, input_devices, default_output/input_device_id, sessions }`; commands `set_master_volume`, `set_app_volume`, `set_default_audio_input_device`, `set_default_audio_output_device` (`audio.rs:91-192`), allowed for `audio-panel` only (`commands.json:1428-1475`).
- Default-device switching uses **undocumented `IPolicyConfig`** (`CLSID 870af99c-...`, hand-written vtable) for all three roles (`audio.rs:268-345`, `682-697`).
- `audio` feed is a 2 s poll, not `IMMNotificationClient`/`IAudioEndpointVolumeCallback` (`state_feed/sources.rs:21`, `162`); topic admits only `audio-panel` (`state_feed/topics.rs:45`).
- Automation/CLI has `audio volume N` and `audio mute on|off|toggle` but **no media transport actions** (`src-tauri/src/automation.rs:142-143`).

### 2.4 Renderer

| What | Evidence |
|---|---|
| Media tab layout: art/icon/initial, title (2-line clamp), artist · album, app icon + name, Paused / Live badges | `src/components/island/IslandMediaTab.svelte:50-75` |
| Transport: prev / play-pause / next only, disabled from `can*` flags | `IslandMediaTab.svelte:77-87` |
| Volume row shown only when `session.volume` non-null | `IslandMediaTab.svelte:88-90` |
| Scrubber: 48-bar loudness wave, hover/drag preview, commit on release, optimistic hold 1.5 s, live badge, "does not support seeking" tip; elapsed/remaining toggle is local state (not persisted) | `IslandMediaScrubber.svelte:10-16`, `38`, `62-65`, `103-109` |
| Seek keys 5 s / 30 s; volume keys 5 / 10; wheel 5 (constants, not settings) | `src/features/island/mediaTimeline.ts:8-13` |
| Volume row: mute button + slider, 800 ms optimistic hold, wheel one step per event | `IslandVolumeRow.svelte:44-98`; `IslandSlider.svelte:127-137` |
| Commands invoked fire-and-forget; failures only `console.error` | `src/components/IslandPanelSurface.svelte:361-384` |
| Wave runs only while open, Media tab, playing, motion allowed; paused "settle" animation | `IslandPanelSurface.svelte:168-221` |
| Strict payload parser; unknown fields ignored, so new optional fields are backwards-compatible | `src/features/top-bar/media.ts:37-79` |

### 2.5 Settings and persistence (where a new media setting would live)

- Only media setting: `mediaWidget: boolean` (default `true`) in `ShellPreferences` (`src/lib/shellPreferences.ts:51-52`, `166`, `477`), switch on Bars & clock page (`src/features/settings/pages/BarsClockPage.svelte:47-57`), searchable via `settingsRegistry.ts:58` and inline toggle `settingsInlineControls.ts:36,83`.
- Preferences persist in the `preferences` section of `ui_state`; Rust validates only "is an object, <= 64 KiB" (`src-tauri/src/ui_state.rs:755-763`). All shape validation is in the renderer normaliser (`shellPreferences.ts`, e.g. `normalizeTopBarWidgets` at `69-73`). So renderer-only media preferences are cheap: add a `media` sub-object + normaliser + Settings controls.
- The island's own persisted state is the `weather` section (cities, units, `lastTab: "media"|"weather"`), validated in Rust (`ui_state.rs:651-710`). Weather settings are edited in-island (city manager), not in Settings. There is **no media settings page or in-island media settings popover** today.
- Backend-honoured settings (session pinning/blocklist, auto-pause) need the media worker to read them. The worker currently reads no preferences; the pattern to copy is `island_glance::ui_state_changed` (`ui_state.rs:901-902`) which re-reads a section on change, or pass the choice as a command argument.

---

## 3. Windows API surface

### 3.1 GSMTC (`Windows.Media.Control`, feature `Media_Control` already enabled, `Cargo.toml:67`)

| API | What it gives | Used now? | Confidence |
|---|---|---|---|
| `GlobalSystemMediaTransportControlsSessionManager.GetSessions()` / `GetCurrentSession()` / `SessionsChanged` / `CurrentSessionChanged` | All registered sessions + the OS-chosen current one | Yes (choice only, list not exposed) | High |
| `Session.SourceAppUserModelId` | AUMID of source app (basis for pinning/blocklist, icons) | Yes | High (Firefox gives a hashed id, `master_spec.md:514`) |
| `PlaybackInfo.PlaybackStatus` | Closed/Opened/Changing/Stopped/Playing/Paused | Yes | High |
| `PlaybackInfo.Controls.Is{Play,Pause,Stop,Record,FastForward,Rewind,Next,Previous,ChannelUp,ChannelDown,PlayPauseToggle,Shuffle,Repeat,PlaybackRate,PlaybackPosition}Enabled` | Per-capability flags | Only PlayPauseToggle/Next/Previous/PlaybackPosition | High |
| `PlaybackInfo.IsShuffleActive` (`IReference<bool>`), `AutoRepeatMode` (`IReference<MediaPlaybackAutoRepeatMode>`: None/Track/List), `PlaybackRate` (`IReference<double>`), `PlaybackType` (Unknown/Music/Video/Image) | Current shuffle / repeat / speed / content type; may be null | No | High for API; **Medium for availability** - many apps (notably Chromium browsers via Media Session) report shuffle/repeat disabled; Spotify and Windows Media Player support varies by version |
| `Session.TryPlayAsync / TryPauseAsync / TryStopAsync / TryRecordAsync / TryFastForwardAsync / TryRewindAsync / TryChangeChannelUpAsync / TryChangeChannelDownAsync` | Explicit controls | No (toggle only) | High |
| `Session.TryChangeShuffleActiveAsync(bool)`, `TryChangeAutoRepeatModeAsync(mode)`, `TryChangePlaybackRateAsync(double)` | Set shuffle / repeat / speed | No | High API; app honours it only if the matching `Is*Enabled` is true |
| `Session.TryChangePlaybackPositionAsync(ticks)` | Seek | Yes | High |
| `TimelineProperties.StartTime/EndTime/Position/LastUpdatedTime/MinSeekTime/MaxSeekTime` | Timeline + legal seek window | Min/MaxSeekTime unused | High |
| `MediaProperties.Title/Subtitle/Artist/AlbumTitle/AlbumArtist/AlbumTrackCount/TrackNumber/Genres/PlaybackType/Thumbnail` | Metadata | Title/Artist/AlbumTitle/Thumbnail only | High API; **many apps leave Genres/TrackNumber empty** |
| `Session.MediaPropertiesChanged / PlaybackInfoChanged / TimelinePropertiesChanged` | Events | Yes | High |
| Per-session volume, output device, lyrics, queue, like/rating, track URL/ID, chapter list | **Not exposed by GSMTC** | n/a | High |

### 3.2 Core Audio (`Win32_Media_Audio`, `Win32_Media_Audio_Endpoints` enabled, `Cargo.toml:97-98`)

| API | What it gives | Used now? | Confidence |
|---|---|---|---|
| `IMMDeviceEnumerator::EnumAudioEndpoints / GetDefaultAudioEndpoint(flow, role)` | Device list, defaults per role (eConsole/eMultimedia/eCommunications) | Yes (`audio.rs`, island uses eConsole only) | High |
| `IMMNotificationClient` (`RegisterEndpointNotificationCallback`): `OnDefaultDeviceChanged`, `OnDeviceStateChanged`, `OnDeviceAdded/Removed`, `OnPropertyValueChanged` | Event-driven device changes; basis for auto-pause on unplug and to drop the 2 s re-resolve lag | **No** (nothing registers it; grep found no implementor) | High |
| `IAudioEndpointVolume`: `Get/SetMasterVolumeLevelScalar`, `Get/SetMute`, `GetVolumeRange` (dB), `GetVolumeStepInfo`, `VolumeStepUp/Down`, `GetChannelCount`, `Get/SetChannelVolumeLevelScalar`, `QueryHardwareSupport`, `RegisterControlChangeNotify` (`IAudioEndpointVolumeCallback`) | Master volume/mute, **balance** (per-channel), hardware step size, event-driven volume | Master vol/mute only (`audio.rs`), polled | High. Balance caveat: a driver with a hardware volume control may change behaviour; mono/multichannel endpoints have >2 channels |
| `IAudioMeterInformation` on endpoint: `GetPeakValue`, `GetMeteringChannelCount`, `GetChannelsPeakValues` | Device peak, per-channel peaks (stereo meter) | Peak only (`audio_peak.rs`) | High |
| `IAudioMeterInformation` obtained by `QueryInterface` from an `IAudioSessionControl` | **Per-app peak** (the media app only) | No | Medium-High (widely used by mixer apps; confirm on target players) |
| `IAudioSessionManager2::GetSessionEnumerator`, `RegisterSessionNotification` (`IAudioSessionNotification`) | Session list, new-session events | Enumerate only | High |
| `IAudioSessionControl::RegisterAudioSessionNotification` (`IAudioSessionEvents`: `OnSimpleVolumeChanged`, `OnStateChanged`, `OnSessionDisconnected`, `OnChannelVolumeChanged`, `OnDisplayNameChanged`, `OnIconPathChanged`) | Event-driven per-app volume/mute/state | **No** (documented known limit, `master_spec.md:514`) | High |
| `ISimpleAudioVolume` | Per-app volume/mute | Yes | High |
| `IChannelAudioVolume` (QI from session control) | **Per-app balance** / per-channel | No | High API; Medium UX value |
| `IAudioSessionControl2::SetDuckingPreference` | Opt **own** sessions out of comms ducking only | n/a | High (cannot change other apps) |
| `IPolicyConfig` / `IPolicyConfigVista` (`SetDefaultEndpoint`, `SetEndpointVisibility`, `SetDeviceFormat`, `SetPropertyValue`) | Switch default device (already used), hide devices, change shared-mode format | Default switch yes | **Undocumented**; stable since Vista in practice, but no contract |
| `IAudioPolicyConfigFactory` (`SetPersistedDefaultAudioEndpoint`, per-process) via `RoGetActivationFactory("Windows.Media.Internal.AudioPolicyConfig")` | **Per-app output device** (Settings > App volume and device preferences) | No | **Undocumented; IID changed between Win10 builds (pre-21H2 vs later)** - high breakage risk |
| Endpoint property store (`PKEY_AudioEndpoint_FormFactor`, `PKEY_AudioEndpoint_JackSubType`, `PKEY_AudioEngine_DeviceFormat`, `PKEY_AudioEndpoint_Disable_SysFx`) | Read form factor (headphones vs speakers), mix format, whether enhancements disabled | Friendly name only | High for reads. **Writing** Disable_SysFx needs admin / undocumented path |
| `ISpatialAudioClient` | Lets an *app rendering audio* emit spatial objects; **does not select** Windows Sonic/Dolby Atmos for the endpoint | No | High that format selection is not public |

### 3.3 Other Windows surfaces relevant to a media page

| Surface | Availability | Confidence |
|---|---|---|
| Media keys (`VK_MEDIA_PLAY_PAUSE`, `VK_MEDIA_NEXT_TRACK`, `VK_VOLUME_UP`...) | System already routes them to the current GSMTC session. A shell can register custom global hotkeys (the app has `custom_hotkeys.rs`) mapped to its own `media_control`, which allows *targeting the pinned session* instead of the OS one | High |
| Focus Assist / Do Not Disturb | Read-only via `SHQueryUserNotificationState` (`notification_center` already reads it, `notification_center.rs:10`). Setting Focus Assist is undocumented (WNF). Useful as a condition ("suppress track-change toast during Focus Assist") | High read / Undocumented write |
| Toast on track change | App's own notification centre / `UI_Notifications` feature enabled (`Cargo.toml:70`) | High |
| Bluetooth headset battery | No dedicated public "audio device battery" API on Win10. Options: `Windows.Devices.Enumeration` property `{104EA319-6EE2-4701-BD47-8DDBF425BBE5} 2` (what Settings shows; semi-documented, feature `Devices_Enumeration` not enabled) or BLE GATT Battery Service (only BLE devices, needs `Devices_Bluetooth_GenericAttributeProfile`). Mapping BT device -> audio endpoint is heuristic | Medium/Low |
| Mono audio (accessibility) | Registry `HKCU\Software\Microsoft\Multimedia\Audio\AccessibilityMonoMixState`; no public API; may need audio service restart to apply | Undocumented |
| Communications ducking preference ("When Windows detects communications activity") | Registry `HKCU\Software\Microsoft\Multimedia\Audio\UserDuckingPreference` (read is safe; writing is unsupported) | Low/Undocumented |
| EQ, loudness equalization, bass boost, room correction, virtual surround | Implemented as driver/APO enhancements; **no public API** to toggle or configure. Third-party EQ requires installing an APO (Equalizer APO) - out of scope | High (that it is not exposed) |
| Exclusive-mode allow/priority toggles | Device property-page settings; no public setter | High (not exposed) |
| Crossfade, gapless, replay gain, lyrics, queue | App-internal; not exposed by Windows | High |
| Sleep timer | No Windows API needed: a shell-side timer that calls `TryPauseAsync` (or fades `ISimpleAudioVolume` first) | High |

---

## 4. Candidate settings

Feasibility: **Easy** = existing worker/objects, no new crate feature; **Moderate** = new event sink, new wire fields or cross-window feed; **Hard** = undocumented API or new subsystem. Effort S/M/L.

| # | Setting / feature | API / source | Feasibility here | Effort | Risk / caveats | Priority |
|---|---|---|---|---|---|---|
| 1 | **Source selection policy**: "Follow Windows" (today) / "Prefer playing session" / "Pin app X"; plus **ignore list** (e.g. hide Teams, browser video) | `GetSessions`, `SourceAppUserModelId`, `PlaybackStatus` | Easy-Moderate: `pick()` (`media_session.rs:641-672`) and `choose_session` (`model.rs:234-240`) are pure and tested; worker needs the preference (new arg or ui_state read). Expose `sessions: [{appName, appIconUrl, status}]` for a picker | M | AUMID-based; Firefox hashed id is unstable; pinned app absent -> fall back. Must not log AUMIDs with track text | **P1** |
| 2 | **In-tab source switcher** (chip/dropdown listing all sessions when >1) | same as 1 | Moderate: new command `media_select_session {appId}` (island-only), session list on wire (16 KiB cap is fine) | M | Selection is shell-local; media keys still go to OS current unless #10 | P1 |
| 3 | **Shuffle and repeat buttons** (None -> List -> Track) | `IsShuffleActive`, `AutoRepeatMode`, `Controls.IsShuffleEnabled/IsRepeatEnabled`, `TryChangeShuffleActiveAsync`, `TryChangeAutoRepeatModeAsync` | Easy: add to `MediaAction`/`Request`, read in `build()`, gate like `control()` (`media_session.rs:858-879`). `PlaybackInfoChanged` already triggers refresh | S | Hidden when not enabled; many apps report disabled. Setting: "Show shuffle/repeat when supported" | **P1** |
| 4 | **Output device switcher** in the volume row (+ optional master volume) | `audio.rs` device list + `set_default_audio_output_device` (IPolicyConfig) | Moderate: admit `island-panel` on `audio` topic (`topics.rs:45`) and commands in `commands.json`/capabilities; or a small island-specific command | M | **Undocumented IPolicyConfig** (already shipped in Sound panel, so no new risk class); 2 s poll lag; changes all three roles | **P1** |
| 5 | **Wave source**: "Media app only" vs "All system audio"; **wave on/off** | Per-session `IAudioMeterInformation` (QI from session control) vs current endpoint meter | Moderate: `audio_peak.rs` needs the matched session (reuse `volume.rs` matching) | M | Per-session meter needs a matched session (Firefox -> fall back to device). Off switch is renderer-only (S) | P1 (toggle) / P2 (per-app) |
| 6 | **Volume step size** (1/2/5/10) and **wheel behaviour** (step per notch vs proportional; invert) | Renderer constants `mediaTimeline.ts:12-13`, `IslandSlider.svelte:127-137` | Easy (renderer prefs) | S | Fix precision-touchpad issue (see 5.5) at the same time | **P1** |
| 7 | **Playback speed** (0.5x-2x) | `PlaybackRate`, `IsPlaybackRateEnabled`, `TryChangePlaybackRateAsync` | Easy (same as #3) | S | Mostly podcast/video apps; browsers vary. Show only when enabled | P2 |
| 8 | **Auto-pause when headphones disconnect / default output changes** | `IMMNotificationClient::OnDefaultDeviceChanged` + `OnDeviceStateChanged`, `PKEY_AudioEndpoint_FormFactor` (Headphones/Headset), then `TryPauseAsync` | Moderate-Hard: new COM sink on an MTA thread that runs even when the island is closed (current media worker only runs while subscribed, `media_session.rs:174-181`) | M-L | Must not pause when user deliberately switches; only pause on headphone-class device *removal*. Needs worker lifetime change; BT drop-outs can be transient | P2 |
| 9 | **Display options**: show/hide album art (use app icon), show album line, default elapsed vs remaining, show app source line, show extra metadata (album artist, track n/m, genre) | `MediaProperties.AlbumArtist/TrackNumber/AlbumTrackCount/Genres`; renderer | Easy (renderer prefs; metadata needs 3-4 new optional wire fields) | S | Many apps leave fields empty -> render only when present. Art off also saves decode work (could skip `art::read_art`) | P2 |
| 10 | **Media hotkeys / CLI** targeting the shell's chosen session (play/pause, next, prev, volume +/- of the media app) | `custom_hotkeys.rs`, `automation.rs:142-143` pattern | Moderate | M | Do not hijack hardware media keys by default (the OS already handles them) | P2 |
| 11 | **Seek step** (5/10/15/30 s) and **skip-back/forward buttons** (podcast style) | Renderer `SEEK_STEP_MS` (`mediaTimeline.ts:8-9`) + `media_seek`; or `TryRewind/FastForward` when enabled | Easy | S | Seek requires `canSeek` | P2 |
| 12 | **Track-change toast** (with Focus Assist respect) | Internal notification centre + `SHQueryUserNotificationState` | Moderate: worker must detect title change while island closed - today the worker stops without subscribers (pill subscribes while `mediaWidget` on) | M | Spotify etc. already toast; default off | P3 |
| 13 | **Sleep timer** (pause after N min / end of track, optional fade) | Timer + `TryPauseAsync`; fade via `ISimpleAudioVolume` | Moderate: must live in Rust (renderer closes) | M | Restore volume after fade; cancel on manual control | P3 |
| 14 | **Balance** (L/R) for device or app | `IAudioEndpointVolume::SetChannelVolumeLevelScalar` or `IChannelAudioVolume` | Moderate | M | Multichannel endpoints, hardware volume; user confusion if left unbalanced - show reset | P3 |
| 15 | **Stereo peak meter** (L/R) | `GetChannelsPeakValues` | Moderate | S-M | Doubles payload; cosmetic | P3 |
| 16 | **Explicit Stop button** | `IsStopEnabled`, `TryStopAsync` | Easy | S | Rarely useful | P3 |
| 17 | **"Unmute on volume change"** toggle (today forced) | `volume.rs:151-159` | Easy | S | Matches Windows mixer behaviour by default; keep default | P3 |
| 18 | **Per-app output device** for the media app | `IAudioPolicyConfigFactory` | **Hard / undocumented**, IID differs per Win10 build | L | High breakage risk; recommend not doing | Avoid |
| 19 | EQ / loudness eq / enhancements / spatial format / exclusive mode / mono audio | none public | Not feasible (or undocumented registry/IPolicyConfig writes needing admin/service restart) | - | Could only deep-link `ms-settings:sound` / `mmsys.cpl` | Link only |
| 20 | Bluetooth headset battery in volume row | `Devices.Enumeration` property / BLE GATT | Hard: new crate features, device-to-endpoint mapping heuristic | L | Unreliable on Win10 for classic BT | P3 / defer |
| 21 | Lyrics, queue, like/heart | not exposed | Not feasible without per-app integrations (Spotify Web API etc.) | - | Out of scope for OS-level shell | Avoid |

Suggested "Media" settings group (Settings > Bars & clock, or a new "Island" page, plus an in-tab gear like the weather city manager):
`Source: Follow Windows | Prefer playing | Pin [app]`, `Ignored apps [list]`, `Show shuffle & repeat`, `Show playback speed`, `Waveform: Off | All audio | Media app`, `Volume step`, `Scroll wheel adjusts volume [on/off]`, `Seek step`, `Show album art`, `Time display: Elapsed/Remaining`, `Pause when headphones disconnect`.

---

## 5. Issues in current code

### MEDIA-01: OS "current" session wins even when paused while another app plays (Medium, S, Confirmed)
Evidence: `src-tauri/src/media_session.rs:659-665` returns the `GetCurrentSession()` match before `choose_session` is consulted; `model.rs:234-240` "first playing" only applies when current is absent.
Problem: Windows' current session is the most recently active one, not necessarily the playing one. Pausing a YouTube tab then starting Spotify can leave the island showing (and controlling) the paused tab until Windows re-ranks. Transport buttons then act on the wrong app.
Recommendation: make the policy a setting (#1); for "Prefer playing" pick the OS current only if it is playing, else the first playing session, else the OS current. Keep `pick` pure by passing the policy into `choose_session` and extend its tests.

### MEDIA-02: Wave visualises whole-device audio, not the media app (Medium, M, Confirmed; documented limit)
Evidence: `src-tauri/src/audio_peak.rs:137-147` (`GetDefaultAudioEndpoint(eRender, eConsole)` -> endpoint meter); `master_spec.md:444`.
Problem: notification sounds, a call, or a game animate the "now playing" wave; a muted media app (mixer mute) still shows a moving wave if anything else plays.
Recommendation: per-session `IAudioMeterInformation` for the matched session with device fallback; expose as setting #5.

### MEDIA-03: Per-app volume is stale after external changes and limited to default eConsole endpoint (Medium, M, Confirmed; documented limit)
Evidence: `media_session/volume.rs:79` (`eRender, eConsole` only); re-read only on full refresh / own command (`media_session.rs:588-599`, `850-852`); `master_spec.md:514`.
Problem: changing the app volume in the Windows mixer or with the app's own slider (if it drives the session volume) is not reflected until the next track/playback event. An app routed to a non-default device via "App volume and device preferences" gets `volume: null`, so the volume row silently disappears (`IslandMediaTab.svelte:88`).
Recommendation: register `IAudioSessionEvents` on matched sessions (OnSimpleVolumeChanged -> `Msg::Timeline`-style light update with volume) and release on session change; optionally enumerate all active render endpoints when no match on the default.

### MEDIA-04: Control failures are invisible to the user (Low-Medium, S, Confirmed)
Evidence: `src/components/IslandPanelSurface.svelte:364`, `373`, `378`, `383` (`.catch(... console.error ...)` only); backend returns `unavailable`/`timeout` (`media_session.rs:261-279`).
Problem: a 3 s timeout or "That media control is not available" leaves the button looking like it worked; optimistic holds (volume 800 ms, seek 1.5 s) then snap back with no explanation.
Recommendation: surface a transient `InlineStatus` / tooltip on failure (the scrubber already has a tip mechanism), and for `unavailable` on volume, hide the row until the next snapshot.

### MEDIA-05: Wheel step ignores delta magnitude (Low-Medium, S, Confirmed)
Evidence: `src/components/island/IslandSlider.svelte:127-133` (every non-zero `deltaY` event = one step), `IslandVolumeRow.svelte:95-98` (5 points per call).
Problem: precision touchpads and smooth-scroll mice emit many small wheel events per gesture, so a light two-finger swipe can move volume 30-60 points; also each event invokes `media_set_volume` (coalesced latest-wins in Rust, `media_session.rs:326-331`, so correctness holds but UX jumps).
Recommendation: accumulate `deltaY` (normalising `deltaMode`) and step per ~100 px / 1 notch; make step size a setting (#6).

### MEDIA-06: Play/pause gate uses only `IsPlayPauseToggleEnabled` (Low, S, Suspected)
Evidence: `media_session.rs:754` (`can_play_pause`), `864-875` (toggle only).
Problem: an app that enables `IsPlayEnabled`/`IsPauseEnabled` but not the toggle flag would show a disabled play button although GSMTC could play/pause it.
Recommendation: `can_play_pause = toggle || (paused && play) || (playing && pause)`, and call `TryPlayAsync`/`TryPauseAsync` when the toggle is not enabled. Settle with: log (debug, no track text) the three flags for Spotify, Chrome, Edge, Groove/Media Player, VLC.

### MEDIA-07: Seek ignores MinSeekTime/MaxSeekTime (Low, S, Confirmed)
Evidence: `media_session.rs:767-775` reads Start/End/Position/LastUpdated only; `model.rs:141-148` clamps to `[start, start+duration]`.
Problem: apps with a restricted seek window (ads, partially buffered/live-with-DVR streams) may reject or clamp the request; UI shows the target anyway until the 1.5 s hold expires.
Recommendation: read `MinSeekTime`/`MaxSeekTime` and clamp to them; expose them so the scrubber can shade the unseekable range.

### MEDIA-08: Fire-and-forget WinRT calls report success before the app acts (Low, S, Confirmed by design)
Evidence: `media_session.rs:802-805`, `874-878` (`.map(drop)` on the `IAsyncOperation<bool>`).
Problem: `Try*Async` returns `false` when the app declines; the command still returns `Ok`. Combined with MEDIA-04 the user gets no signal. Acceptable today because the feed corrects state, but new controls (shuffle/repeat/rate) will feel broken on apps that accept the flag but decline the change.
Recommendation: for new toggles, await the operation with a short bound (as `fetch_properties` already does, `media_session.rs:676-692`) and map `false` to `unavailable`.

### MEDIA-09: Volume set applies to every matched session of the exe (Low, S, Confirmed)
Evidence: `media_session/volume.rs:169-186`, matching by exe stem `model.rs:178-195`.
Problem: for a browser, the island's slider changes all audio sessions of that browser (e.g. a call in another tab), not just the playing tab; GSMTC cannot identify the tab's audio session.
Recommendation: document in UI copy ("Chrome volume"), or prefer only active sessions when setting.

---

## 6. Suggested roadmap

1. **Quick wins (S each, renderer + small backend)**: shuffle/repeat (+ explicit play/pause fallback, MEDIA-06), playback speed, Min/MaxSeekTime (MEDIA-07), failure feedback (MEDIA-04), wheel accumulation + volume/seek step prefs (MEDIA-05, #6, #11), display toggles (#9). Add a `media` sub-object to `ShellPreferences` with a normaliser and a "Media" expander in Settings (next to the existing `mediaWidget` switch).
2. **Source control (M)**: session list on the wire, selection policy + pin/ignore list (MEDIA-01, #1, #2), island-only `media_select_session` command; register in `commands.json`, capabilities and `master_spec.md`.
3. **Audio integration (M)**: admit `island-panel` to `audio` topic or add island-specific device commands for the output switcher (#4); convert `audio` feed and media volume to events (`IMMNotificationClient`, `IAudioEndpointVolumeCallback`, `IAudioSessionEvents`) (MEDIA-03); per-app meter for the wave (MEDIA-02, #5).
4. **Background behaviours (M-L)**: auto-pause on headphone removal (#8), sleep timer (#13), track-change toast (#12), media hotkeys/CLI (#10). These need a small always-on media/audio service rather than the subscribe-scoped worker.
5. **Do not build**: per-app output device via `IAudioPolicyConfigFactory`, EQ/enhancement/spatial toggles, lyrics/queue. Offer "Open Windows sound settings" (`ms-settings:sound`, `ms-settings:apps-volume`) links instead.

Validation notes for any of the above: the live WinRT/Core Audio path is explicitly unverified against real players (`master_spec.md:512`, `514`); each new GSMTC capability needs a manual matrix (Spotify, Chrome/Edge YouTube, Firefox, Windows Media Player, VLC) with human consent per AGENTS.md.

---

## 7. Open questions

1. Should source pinning/ignore lists also redirect the hardware media keys (requires hooking keys, risky) or only the island/pill controls?
2. Where should media settings live: the Bars & clock page next to "Now playing island", a new "Island" settings page, or an in-tab gear (like the weather city manager)? Background features (auto-pause, sleep timer) argue for the Settings page.
3. Is reusing undocumented `IPolicyConfig` from the island acceptable (it already ships in the Sound panel), or should the island only deep-link to the Sound panel?
4. Is per-app (media app only) waveform preferred over whole-system, given it disappears for unmatched apps (Firefox)?
5. For auto-pause on disconnect: pause only on headphone/headset form-factor removal, or on any default-device change?
6. Should the media worker keep running while the island and pill are both closed (needed for toasts, auto-pause, sleep timer), given the current demand-driven lifetime design?

---

## Coverage

Inspected: `src-tauri/src/media_session.rs` (full), `media_session/model.rs` (full), `media_session/volume.rs` (full), `src-tauri/src/audio_peak.rs` (full), `src-tauri/src/audio.rs` (outline, commands 76-255, IPolicyConfig 268-345, 682-697), `state_feed/sources.rs` and `topics.rs` (audio/media topic lines), `src-tauri/Cargo.toml` windows features, `src-tauri/ipc/commands.json` (media entries), `ui_state.rs` (preferences/weather validation), `automation.rs` (audio CLI lines), `src/components/island/IslandMediaTab.svelte` (full), `IslandVolumeRow.svelte` (full), `IslandSlider.svelte` (wheel/keys), `IslandMediaScrubber.svelte` (1-150), `src/features/top-bar/media.ts` (full), `src/features/island/mediaTimeline.ts` (full), `IslandPanelSurface.svelte` (118-387), `src/lib/shellPreferences.ts` (preferences shape/defaults), `BarsClockPage.svelte`, settings registry hits, `master_spec.md` media lines (242, 444, 511-514).

Not inspected: `media_session/art.rs`, `art_policy.rs`, `palette.rs`; `IslandMediaScrubber.svelte` 150-357; `AudioPanelSurface.svelte` beyond labels; `TopBarIslandPill.svelte`; tests (Rust and browser specs); `src-tauri/src/ipc/bindings.rs`. No live Windows run; Windows API claims are from documented API knowledge (confidence marked inline), not measured.

Out-of-lane observations:
- `AudioState` (`audio.rs:6-13`) carries `master_volume_percent` but not master mute, although `AudioMasterState` (`audio.rs:17-20`) reads it; the Sound panel may not show mute state.
- `audio` feed polls every 2 s (`state_feed/sources.rs:21`) and `audio-peak` re-resolves the endpoint every 2 s; both could be event-driven with `IMMNotificationClient`.
