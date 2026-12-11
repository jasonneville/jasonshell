<script lang="ts">
  import { onMount, tick, untrack } from 'svelte';
  import { createSubscriber } from 'svelte/reactivity';
  import type { MediaAction } from '../ipc/bindings';
  import { IPC_COMMANDS } from '../ipc/commands';
  import { EVENTS } from '../ipc/events';
  import { invoke } from '../ipc/invoke';
  import { listenHere, subscribeAll } from '../ipc/subscriptions';
  import { iconSrc, markIconFailed } from '../lib/iconFailures.svelte';
  import { stateFeed, type StateFeedKey } from '../lib/stateFeed.svelte';
  import { ISLAND_TABS, createWheelStepper, isEditableTarget, openingTab, requestedTab, slideDirection, stepTab, tabForDigit, type IslandTab } from '../features/island/carousel';
  import { duotonePalette } from '../features/island/duotone';
  import { parseIslandMetrics } from '../features/island/island';
  import { PANEL_DEFAULT_HEIGHT, PANEL_DEFAULT_WIDTH, panelLayout, radarPlacement, type PanelSize } from '../features/island/panelLayout';
  import { hideIslandPanel } from '../lib/islandPanel';
  import { handlePanelEscape } from '../lib/panelEscape';
  import { listenPanelGeometryPlaced } from '../lib/panelGeometryIpc';
  import { MovablePanelChrome, MovablePanelController, PanelGrabDots } from '../ui/movablePanel';
    import { PANEL_WAVEFORM_BARS, createLevelShaper, parseAudioPeak, pushLevel } from '../features/island/waveform';
  import { SETTLE_TICK_MS, clampPercent, settleLevels } from '../features/island/mediaTimeline';
  import { conditionFromCode, conditionLabel, formatTemp, resolveUnits } from '../features/island/weatherModel';
  import { parseMediaSnapshot, playPauseLabel, type MediaSession } from '../features/top-bar/media';
  import { panelEnter, panelExit } from '../ui';
  import IslandCarousel from './island/IslandCarousel.svelte';
  import IslandMediaTab from './island/IslandMediaTab.svelte';
  import IslandNewsTab from './island/IslandNewsTab.svelte';
  import IslandWeatherTab from './island/IslandWeatherTab.svelte';
  import type { GraphView } from './island/WeatherMetricCarousel.svelte';
  import { RadarController } from './island/radarController.svelte';
  import { NewsController } from './island/newsController.svelte';
  import { REFRESH_MS, WeatherController } from './island/weatherController.svelte';
  import { glyphFor } from './island/weatherView';

  // Island panel (window `island-panel`): the flyout under the top-bar island pill (380x600 by default, up to 760x900), a
  // three-tab carousel (direction G): Media, Weather and News. Rust places and sizes the window and owns every piece of state. The
  // panel moves and resizes like the other top-bar panels (src/ui/movablePanel: the carousel header is the move handle, five
  // symmetric rails resize, every step asks Rust through `set_panel_geometry`). The panel measures its own box
  // (ResizeObserver on the root) and lays the tabs out for it (src/features/island/panelLayout.ts, plus @container rules
  // on the `island` container with the same thresholds). The surface follows the
  // `media` and `system-status` feeds only while open (the open event subscribes afresh, the closed event and unmount
  // release); `audio-peak` is held only while open, on the Media tab, playing and with motion allowed. Weather settings
  // come from the `weather` UI-state section and are written only with `save_weather_state`; forecasts come from the
  // `weather_forecast` command (see ./island/weatherController.svelte.ts). News follows the same rules: the `news` section is
  // written only with `save_news_state`, the feed comes from `news_feed` while open on the News tab (./island/newsController.svelte.ts). Track and city text is untrusted and only
  // rendered as text. D1 duotone: on the Media tab, while a session exists, the panel sits on a two-stop gradient map of
  // the cover art (or of a large faint app icon / initial); the stops are clamped dark (src/features/island/duotone.ts),
  // so white text keeps >= 6.3:1 on any cover. On the Weather tab an ambient sky tinted by the condition replaces it.
  const media = stateFeed('media');
  const system = stateFeed('system-status');
  const audioPeak = stateFeed('audio-peak');
  const uid = $props.id();
  const filterId = `island-duotone-${uid}`;
  const titleId = `${uid}-title`;
  const panelId = `${uid}-panel`;
  let releaseFeeds: (() => void) | null = null;
  let dialog: HTMLElement | undefined = $state();
  let panelOpen = $state(false);

  // ---------------------------------------------------------------------------------------------- carousel state
  let tab = $state<IslandTab>('media');
  /** The tab last used in this window's lifetime (null until the first open decided one). */
  let memoryTab: IslandTab | null = null;
  /** Direction the incoming pane slides from; null = an instant swap (open, reduced motion). */
  let slide = $state<'left' | 'right' | null>(null);
  let managerOpen = $state(false);
  /** The Weather tab's "Saved cities" slide-over (it handles its own keys, Escape included). */
  let pickerOpen = $state(false);
  /** Media as it was when the panel last closed: a session that started playing since then opens on Media. */
  let closedMedia: { playing: boolean; key: string } | null = null;
  let mediaCheckUntil = 0;
  let persistedPending = false;
  const wheelStep = createWheelStepper(250);
  const weather = new WeatherController();
  const news = new NewsController();
  const radar = new RadarController();
  let weatherTab: { stepCity: (delta: -1 | 1) => void; closePicker: () => void } | undefined = $state();
  /** The Weather graph's metric and keyboard cursor: UI state only, reset on every open. */
  let graphMetric = $state<GraphView>('temp');
  let graphCursor = $state<number | null>(null);

  // ---------------------------------------------------------------------------------------------- size and layout
  const BORDER = 2;
  /** The window size before anything was measured: the window itself, else the default flyout. */
  const windowFallback = (): PanelSize => {
    const width = typeof window === 'undefined' ? 0 : window.innerWidth;
    const height = typeof window === 'undefined' ? 0 : window.innerHeight;
    return width > BORDER && height > BORDER ? { width, height } : { width: PANEL_DEFAULT_WIDTH, height: PANEL_DEFAULT_HEIGHT };
  };
  let measured = false;
  /** The panel's CONTENT box (the window minus the 2px border), which the layout tiers are defined on. */
  const initialWindow = windowFallback();
  let content = $state.raw<PanelSize>({ width: initialWindow.width - BORDER, height: initialWindow.height - BORDER });
  const layout = $derived(panelLayout(content.width, content.height));
  /** Whole hour-strip rows the active forecast can fill (Rust sends the coming hours from now). */
  const forecastStripRows = $derived(Math.floor(Math.max(0, (weather.activeEntry?.forecast?.hourly.length ?? 0) - 1) / 8));
  const radarPlace = $derived(radarPlacement(content.width, content.height, forecastStripRows));
  /** Move and symmetric resize (Rust applies every step to the window; the ResizeObserver below re-lays the tabs out). */
  const movable = new MovablePanelController();

  function setContent(width: number, height: number) {
    if (!(width > 0) || !(height > 0)) return;
    const next = { width: Math.round(width), height: Math.round(height) };
    if (next.width !== content.width || next.height !== content.height) content = next;
  }

  /** Measure the root: its border box minus the border is the content box (the root's own padding does not count). */
  function observeSize(node: HTMLElement) {
    if (typeof ResizeObserver !== 'function') return;
    const observer = new ResizeObserver((entries) => {
      const entry = entries[entries.length - 1];
      if (!entry) return;
      // Old engines report a single object instead of a list.
      const sizes = entry.borderBoxSize as readonly ResizeObserverSize[] | ResizeObserverSize | undefined;
      const border = sizes && 'length' in sizes ? sizes[0] : (sizes as ResizeObserverSize | undefined);
      measured = true;
      if (border && border.inlineSize > 0) setContent(border.inlineSize - BORDER, border.blockSize - BORDER);
      else setContent(entry.contentRect.width, entry.contentRect.height);
    });
    observer.observe(node);
    return () => observer.disconnect();
  }

  // ------------------------------------------------------------------------------------------------- media state
  const mediaFailed = $derived(media.error !== null || media.status === 'error');
  const snapshot = $derived(mediaFailed ? null : parseMediaSnapshot(media.value));
  const session = $derived(snapshot?.session ?? null);
  const loading = $derived(!mediaFailed && media.value === undefined);
  const status = $derived(system.error !== null || system.status === 'error' ? null : parseIslandMetrics(system.value));

  const title = $derived(session ? session.title.trim() || session.appName : '');
  const subtitle = $derived.by(() => {
    if (!session) return '';
    const artist = session.artist.trim();
    const album = session.album?.trim() ?? '';
    return [artist, album].filter(Boolean).join(' · ');
  });
  const initial = $derived(session?.appName.trim().charAt(0).toUpperCase() ?? '');
  const toggleLabel = $derived(session ? playPauseLabel(session.status) : 'Play');
  const playing = $derived(session?.status === 'playing');

  // Decoration. `iconSrc` drops a URL that just failed to load, so a broken art falls back to the icon, then the initial.
  const artSrc = $derived(iconSrc(session?.artUrl));
  const appIconSrc = $derived(iconSrc(session?.appIconUrl));
  const tone = $derived(session ? duotonePalette(session.artPalette, session.appName) : null);
  const showDuotone = $derived(tab === 'media' && session !== null && tone !== null);
  const table = (channel: 0 | 1 | 2) => {
    if (!tone) return '0 0';
    const value = (hex: string) => (parseInt(hex.slice(1 + channel * 2, 3 + channel * 2), 16) / 255).toFixed(4);
    return `${value(tone.lo)} ${value(tone.hi)}`;
  };

  // Waveform strip.
  const silence = () => new Array<number>(PANEL_WAVEFORM_BARS).fill(0);
  let history = $state.raw<number[]>(silence());
  /** A fresh, valid peak frame has been drawn since the feed was last taken. */
  let peakLive = $state(false);
  /** Key of the last drawn frame: a resubscribe replays the current snapshot, which must not be drawn twice. */
  let lastDrawn: StateFeedKey | null = null;
  const shaper = createLevelShaper();

  const motionQuery = typeof window !== 'undefined' && typeof window.matchMedia === 'function'
    ? window.matchMedia('(prefers-reduced-motion: reduce)')
    : null;
  const subscribeMotion = createSubscriber((update) => {
    if (!motionQuery) return;
    motionQuery.addEventListener?.('change', update);
    return () => motionQuery.removeEventListener?.('change', update);
  });
  const reducedMotion = () => {
    subscribeMotion();
    return motionQuery?.matches ?? false;
  };
  const waveActive = $derived(panelOpen && tab === 'media' && playing && !reducedMotion());
  const waveform = $derived.by(() => {
    if (!playing || reducedMotion()) return 'static';
    return peakLive && audioPeak.error === null && audioPeak.status !== 'error' ? 'live' : 'idle';
  });

  const isNewer = (key: StateFeedKey, last: StateFeedKey | null) =>
    !last || key.epoch > last.epoch || (key.epoch === last.epoch && key.version > last.version);

  /** A seek drag is in progress: the wave holds still (frames are dropped, not queued) until it ends. */
  let scrubbing = false;

  // One applied snapshot steps the history once (no local timer). Frames that land after the strip froze are ignored.
  function stepWaveform(value: unknown) {
    if (!waveActive || scrubbing) return;
    const key = audioPeak.key;
    if (key && !isNewer(key, lastDrawn)) return;
    const peak = parseAudioPeak(value);
    if (peak === null) {
      peakLive = false;
      return;
    }
    lastDrawn = key;
    history = pushLevel(history, shaper.shape(peak), PANEL_WAVEFORM_BARS);
    peakLive = true;
  }

  $effect(() => {
    if (!waveActive) return;
    return untrack(() => {
      const stopFrames = audioPeak.onSnapshot(stepWaveform);
      const releasePeak = audioPeak.start();
      return () => {
        stopFrames();
        releasePeak();
        audioPeak.discard();
        shaper.reset();
        // Pause, reduced motion and the Weather tab keep the drawn history frozen; closing and a vanished session clear it.
        peakLive = false;
      };
    });
  });

  // Paused "settle" (mockup A2): while open on Media with a session that is not playing, the bars sink toward a low tide
  // line one 62ms step at a time instead of freezing. Each step re-arms the next through `history`; once the bars sit on
  // the line nothing is scheduled, and a new history (open, peaks, a reset) re-arms it. Reduced motion: no step at all.
  const settleActive = $derived(panelOpen && tab === 'media' && session !== null && !playing && !reducedMotion());
  $effect(() => {
    if (!settleActive) return;
    const next = settleLevels(history);
    if (next === history) return;
    const timer = setTimeout(() => (history = next as number[]), SETTLE_TICK_MS);
    return () => clearTimeout(timer);
  });

  const rings = $derived([
    { id: 'cpu', label: 'CPU', detail: 'Processor', value: status?.cpuPercent ?? null },
    { id: 'ram', label: 'RAM', detail: 'Memory', value: status?.memoryPercent ?? null }
  ] as const);

  // ----------------------------------------------------------------------------------------------- weather state
  const units = $derived(resolveUnits(weather.state.units, typeof navigator === 'undefined' ? 'en-US' : navigator.language));
  const activeForecast = $derived(weather.activeEntry?.forecast ?? null);
  const peek = $derived.by(() => {
    if (!activeForecast) return null;
    const condition = conditionFromCode(activeForecast.current.weatherCode);
    return {
      temp: formatTemp(activeForecast.current.tempC, units),
      condition: conditionLabel(condition, activeForecast.current.isDay),
      glyph: glyphFor(condition, activeForecast.current.isDay)
    };
  });
  /** Ambient sky of the Weather tab: the condition glyph doubles as the palette key (clear / night / rain ...). */
  const sky = $derived(tab === 'weather' && activeForecast ? glyphFor(conditionFromCode(activeForecast.current.weatherCode), activeForecast.current.isDay) : null);
  const activeCityId = $derived(weather.activeCity?.id ?? null);

  // Fetch the shown city while open (fresh data within ten minutes is reused); never while closed.
  $effect(() => {
    if (!panelOpen || activeCityId === null) return;
    untrack(() => {
      const city = weather.activeCity;
      if (city) weather.ensure(city);
    });
  });

  // While open on the Weather tab: keep the clock current and refresh the shown city every 15 minutes.
  $effect(() => {
    if (!panelOpen || tab !== 'weather') return;
    const clock = setInterval(() => weather.tick(), 30_000);
    const refresh = setInterval(() => {
      const city = weather.activeCity;
      if (city) weather.ensure(city);
    }, REFRESH_MS);
    return () => {
      clearInterval(clock);
      clearInterval(refresh);
    };
  });

  // While open on the News tab: fetch unless the feed is fresh, keep the clock current, refresh every 15 minutes. Leaving the
  // tab or closing the panel stops all of it (no background refresh).
  $effect(() => {
    if (!panelOpen || tab !== 'news') return;
    return untrack(() => news.start());
  });

  // The first open can come before the `weather` section arrived: apply its remembered tab once it does.
  $effect(() => {
    if (!weather.loaded || !panelOpen) return;
    untrack(() => {
      if (!persistedPending) return;
      persistedPending = false;
      if (memoryTab === null && weather.state.lastTab !== 'media') selectTab(weather.state.lastTab, { persist: false, animate: false });
    });
  });

  // ---------------------------------------------------------------------------------------------- tab switching
  const trackKey = (value: MediaSession) => `${value.appName}\u0000${value.title}\u0000${value.artist}`;

  function selectTab(next: IslandTab, options: { focus?: boolean; persist?: boolean; animate?: boolean } = {}) {
    const { focus = false, persist = true, animate = true } = options;
    if (next !== tab) {
      slide = animate && !reducedMotion() ? slideDirection(ISLAND_TABS, tab, next) : null;
      tab = next;
      mediaCheckUntil = 0;
      persistedPending = false;
      if (persist) void weather.save((state) => ({ ...state, lastTab: next }));
    }
    if (persist) memoryTab = next;
    if (focus) void tick().then(() => document.getElementById(`${uid}-tab-${next}`)?.focus());
  }

  const step = (delta: -1 | 1) => selectTab(stepTab(ISLAND_TABS, tab, delta));

  function handleWheel(deltaY: number) {
    const delta = wheelStep(deltaY, performance.now());
    if (delta !== 0) step(delta);
  }

  /** On open: a session that started playing (or a new track) since the panel closed brings Media forward. */
  function checkStartedPlaying(value: unknown) {
    if (!panelOpen || performance.now() > mediaCheckUntil || closedMedia === null) return;
    mediaCheckUntil = 0;
    const current = parseMediaSnapshot(value)?.session;
    if (!current || current.status !== 'playing') return;
    if (closedMedia.playing && closedMedia.key === trackKey(current)) return;
    selectTab(openingTab(tab, true), { persist: false, animate: false });
  }

  function follow(event?: unknown) {
    releaseFeeds?.();
    const releaseMedia = media.start();
    const releaseSystem = system.start();
    releaseFeeds = () => {
      releaseMedia();
      releaseSystem();
    };
    panelOpen = true;
    graphMetric = 'temp';
    graphCursor = null;
    if (!measured) {
      const start = windowFallback();
      setContent(start.width - BORDER, start.height - BORDER);
    }
    weather.tick();
    const persisted: IslandTab | null = weather.loaded ? weather.state.lastTab : null;
    persistedPending = memoryTab === null && persisted === null;
    // The pill asks for its current page: that explicit tab beats the remembered one and the new-track rule.
    const requested = requestedTab(event);
    if (requested !== null) {
      persistedPending = false;
      selectTab(requested, { persist: false, animate: false });
      mediaCheckUntil = 0;
    } else {
      selectTab(openingTab(memoryTab ?? persisted ?? 'media', false), { persist: false, animate: false });
      // The resubscribe answers with the current media snapshot; it decides whether a new track brings Media forward.
      mediaCheckUntil = performance.now() + 1500;
    }
    // Focus lands on the dialog itself so it announces "Island hub, dialog"; Tab then reaches the controls. A pill
    // click opens it, so the movable-panel keyboard ring stays off until the user actually uses the keyboard here.
    dialog?.focus({ preventScroll: true, focusVisible: false } as FocusOptions);
  }

  function stopFollowing() {
    if (panelOpen) closedMedia = session ? { playing: session.status === 'playing', key: trackKey(session) } : { playing: false, key: '' };
    panelOpen = false;
    managerOpen = false;
    pickerOpen = false;
    mediaCheckUntil = 0;
    news.release();
    movable.flush();
    radar.release();
    releaseFeeds?.();
    releaseFeeds = null;
    // The next open starts from silence.
    history = silence();
    scrubbing = false;
  }

  const CAPABILITY = { previous: 'canPrevious', playPause: 'canPlayPause', next: 'canNext' } as const;

  function send(action: MediaAction) {
    // A disabled button sends nothing, even if a synthetic click reaches it.
    if (!session?.[CAPABILITY[action]]) return;
    void invoke(IPC_COMMANDS.mediaControl, { action }).catch((error) => console.error(`Island panel: media ${action} failed`, error));
  }

  // Seek, volume and mute return once issued; the confirmed values arrive with the `media` feed (the tab holds its own
  // optimistic value meanwhile). Like `send`, a source that cannot do it gets nothing.
  function seek(positionMs: number) {
    const duration = session?.durationMs ?? null;
    if (!session?.canSeek || duration === null || !Number.isFinite(positionMs)) return;
    const value = Math.round(Math.min(duration, Math.max(0, positionMs)));
    void invoke(IPC_COMMANDS.mediaSeek, { positionMs: value }).catch((error) => console.error('Island panel: media seek failed', error));
  }

  function setVolume(percent: number) {
    if (!session?.volume || !Number.isFinite(percent)) return;
    void invoke(IPC_COMMANDS.mediaSetVolume, { percent: clampPercent(percent) }).catch((error) => console.error('Island panel: media volume failed', error));
  }

  function setMute(muted: boolean) {
    if (!session?.volume) return;
    void invoke(IPC_COMMANDS.mediaSetMute, { muted: muted === true }).catch((error) => console.error('Island panel: media mute failed', error));
  }

  function handleKeydown(event: KeyboardEvent) {
    // The city manager and the city picker handle their own Escape (clear the text, then close) and prevent the default.
    if (event.defaultPrevented) return;
    if (event.key === 'Escape') {
      if (pickerOpen) {
        if (weatherTab) weatherTab.closePicker();
        else pickerOpen = false;
        return;
      }
      if (managerOpen) {
        managerOpen = false;
        return;
      }
      handlePanelEscape(event, () => hideIslandPanel().catch((error) => console.error('Island panel: hide failed', error)));
      return;
    }
    if (managerOpen || pickerOpen || isEditableTarget(event.target)) return;
    if (event.ctrlKey && !event.altKey && !event.metaKey && (event.key === 'PageDown' || event.key === 'PageUp')) {
      event.preventDefault();
      step(event.key === 'PageDown' ? 1 : -1);
      return;
    }
    if (event.ctrlKey || event.altKey || event.metaKey) return;
    const digit = tabForDigit(ISLAND_TABS, event.key);
    // Digits are ignored while the News reader is open.
    if (digit && !(tab === 'news' && news.readerOpen)) {
      selectTab(digit);
      return;
    }
    if (tab === 'weather' && (event.key === ']' || event.key === '[')) weatherTab?.stepCity(event.key === ']' ? 1 : -1);
  }

  onMount(() => {
    const unsubscribe = subscribeAll([
      () => listenHere(EVENTS.islandPanelOpen, follow),
      () => listenHere(EVENTS.islandPanelClosed, stopFollowing),
      () => listenPanelGeometryPlaced((geometry) => movable.applyPlaced(geometry))
    ]);
    const stopMediaFrames = media.onSnapshot((value) => {
      // A vanished session clears the strip, so the next track never shows the last one's bars.
      if (!parseMediaSnapshot(value)?.session) history = silence();
      checkStartedPlaying(value);
    });
    return () => {
      stopMediaFrames();
      stopFollowing();
      unsubscribe();
    };
  });
</script>

<svelte:window onkeydown={handleKeydown} />

<div
  class={['island-panel', (showDuotone || sky) && 'has-backdrop']}
  id="island-panel"
  role="dialog"
  aria-label="Island hub"
  tabindex="-1"
  data-tab={tab}
  data-sky={sky ?? undefined}
  data-panel-tier={layout.tier}
  bind:this={dialog}
  {@attach observeSize}
  {@attach movable.root}
  {@attach panelEnter('top', { fromScale: { x: 0.24, y: 0.3 } })}
  {@attach panelExit()}
>
  {#if showDuotone && session && tone}
    <div class="island-backdrop" data-testid="island-backdrop" data-art={artSrc ? 'image' : 'app'} aria-hidden="true" style:--island-duo-lo={tone.lo}>
      <svg class="island-backdrop-defs" width="0" height="0" focusable="false">
        <filter id={filterId} color-interpolation-filters="sRGB" x="0" y="0" width="100%" height="100%">
          <feColorMatrix type="matrix" values="0.2126 0.7152 0.0722 0 0  0.2126 0.7152 0.0722 0 0  0.2126 0.7152 0.0722 0 0  0 0 0 1 0" />
          <feComponentTransfer>
            <feFuncR type="table" tableValues={table(0)} />
            <feFuncG type="table" tableValues={table(1)} />
            <feFuncB type="table" tableValues={table(2)} />
          </feComponentTransfer>
        </filter>
      </svg>
      <div class="island-backdrop-art" style:filter={`url(#${filterId})`}>
        {#if artSrc}
          <img class="island-backdrop-image" src={artSrc} alt="" decoding="async" onerror={() => markIconFailed(artSrc ?? '')} />
        {:else if appIconSrc}
          <img class="island-backdrop-icon" src={appIconSrc} alt="" decoding="async" onerror={() => markIconFailed(appIconSrc ?? '')} />
        {:else}
          <span class="island-backdrop-initial">{initial}</span>
        {/if}
      </div>
      <div class="island-backdrop-scrim"></div>
    </div>
  {/if}

  {#if sky}
    <div class="island-sky" data-testid="weather-sky" aria-hidden="true">
      <i class="island-sky-glow"></i>
      <i class="island-sky-light"></i>
      <i class="island-sky-scrim"></i>
    </div>
  {/if}

  <IslandCarousel
    tabs={ISLAND_TABS}
    current={tab}
    {titleId}
    {panelId}
    idPrefix={uid}
    {peek}
    inert={managerOpen || pickerOpen}
    onselect={(next, focus) => selectTab(next, { focus })}
    onstep={step}
    onwheel={handleWheel}
    {@attach movable.handle}
  >
    {#snippet lead()}<PanelGrabDots />{/snippet}
  </IslandCarousel>

  {#key tab}
    <div class="island-tabpanel" role="tabpanel" id={panelId} aria-labelledby={titleId} data-slide={slide ?? undefined}>
      {#if tab === 'media'}
        <IslandMediaTab
          {session}
          {loading}
          failed={mediaFailed}
          {title}
          {subtitle}
          {initial}
          {artSrc}
          {appIconSrc}
          {toggleLabel}
          {playing}
          {history}
          {waveform}
          accent={tone?.accent}
          {rings}
          onsend={send}
          onseek={seek}
          onvolume={setVolume}
          onmute={setMute}
          onscrubchange={(active) => (scrubbing = active)}
        />
      {:else if tab === 'news'}
        <IslandNewsTab controller={news} {layout} open={panelOpen} />
      {:else}
        <IslandWeatherTab
          bind:this={weatherTab}
          controller={weather}
          {units}
          {layout}
          {radar}
          {radarPlace}
          open={panelOpen}
          bind:managerOpen
          bind:pickerOpen
          bind:metric={graphMetric}
          bind:cursor={graphCursor}
        />
      {/if}
    </div>
  {/key}

</div>

<!-- Window chrome (rails, readout, announcement): fixed to the window, outside the dialog's spring-in transform. -->
<MovablePanelChrome controller={movable} />

<style>
  :global(:root) {
    --js-panel-plate: var(--js-surface-flyout);
  }

  .island-panel {
    /* Weather accents on the plain panel (no sky: loading, empty, error, light themes). */
    --island-rain: var(--js-color-accent);
    --island-curve: var(--js-color-accent);
    --island-warn-text: var(--js-fg);
    background: var(--js-surface-flyout);
    border: 1px solid var(--js-color-border);
    box-shadow: var(--js-elevation-3), var(--js-inset-highlight);
    box-sizing: border-box;
    color: var(--js-fg);
    /* The layout container of every tab: @container island rules use the same tier widths as panelLayout.ts. */
    container: island / size;
    display: flex;
    flex-direction: column;
    gap: var(--js-space-2);
    height: 100vh;
    min-width: 0;
    isolation: isolate;
    overflow: hidden;
    /* Full-bleed panes: the header and each pane carry their own side padding, so a sliding pane spans the window. */
    padding: var(--js-space-3) 0;
    position: relative;
    /* The flyout grows out of the pill above it. */
    transform-origin: top center;
    width: 100%;
  }

  /* The dialog takes focus only programmatically, on open; its own ring would outline the whole window. */
  .island-panel:focus {
    outline: none;
  }

  /* One pane at a time; a switch slides the incoming pane in from the side it travels from (none under reduced motion). */
  .island-tabpanel {
    display: flex;
    flex: 1 1 auto;
    flex-direction: column;
    min-height: 0;
    min-width: 0;
    padding-inline: var(--js-space-4);
    position: relative;
    z-index: 1;
  }

  @container island (min-width: 678px) {
    .island-tabpanel {
      padding-inline: var(--js-space-5);
    }
  }

  .island-tabpanel[data-slide='left'] {
    animation: island-pane-from-right var(--js-duration-slow) var(--js-ease-decelerate);
  }

  .island-tabpanel[data-slide='right'] {
    animation: island-pane-from-left var(--js-duration-slow) var(--js-ease-decelerate);
  }

  @keyframes island-pane-from-right {
    from {
      opacity: 0;
      transform: translateX(var(--js-space-4));
    }
  }

  @keyframes island-pane-from-left {
    from {
      opacity: 0;
      transform: translateX(calc(var(--js-space-4) * -1));
    }
  }

  /* Reduced motion: an instant swap. The app-wide rule shortens every transition to 1ms, but a tab switch recolours the
     whole panel (sky on, duotone off), so inside the panel nothing transitions at all. */
  @media (prefers-reduced-motion: reduce) {
    .island-tabpanel[data-slide] {
      animation: none;
    }

    .island-panel,
    .island-panel :global(*),
    .island-panel :global(*::before),
    .island-panel :global(*::after) {
      transition: none !important;
    }
  }

  /* D1 duotone backdrop: the art (or the app stand-in) through a two-stop gradient map, under a light bottom scrim that
     settles the rings. Every pixel is a blend of the clamped stops, so white text keeps >= 6.3:1 on any cover. */
  .island-backdrop {
    background: var(--island-duo-lo);
    inset: 0;
    overflow: hidden;
    pointer-events: none;
    position: absolute;
    z-index: 0;
  }

  .island-backdrop-defs {
    height: 0;
    position: absolute;
    width: 0;
  }

  /* Without art the stand-in is a dark grey field with a blurred light behind a large faint icon or initial; the gradient
     map turns it into the app's duotone. (CSS gradients are banned in UI chrome: blur and shadow do the shading.) */
  .island-backdrop-art {
    background: #2a2a2a;
    inset: 0;
    overflow: hidden;
    position: absolute;
  }

  .island-backdrop[data-art='app'] .island-backdrop-art::before {
    background: #a0a0a0;
    border-radius: var(--js-radius-full);
    content: '';
    filter: blur(48px);
    height: 14rem;
    position: absolute;
    right: -3rem;
    top: -5rem;
    width: 14rem;
  }

  .island-backdrop-image {
    display: block;
    height: 100%;
    object-fit: cover;
    width: 100%;
  }

  .island-backdrop-icon,
  .island-backdrop-initial {
    opacity: 0.6;
    position: absolute;
    right: -1.5rem;
    top: -1.25rem;
  }

  .island-backdrop-icon {
    height: 11rem;
    object-fit: contain;
    width: 11rem;
  }

  /* A title-size glyph scaled up, so the stand-in needs no new type size. */
  .island-backdrop-initial {
    color: #e6e6e6;
    font: var(--js-type-title);
    right: 3rem;
    top: 2.5rem;
    transform: scale(7);
    transform-origin: center;
  }

  /* Bottom scrim as a soft inset shadow: settles the rings at the foot of the tall panel. */
  .island-backdrop-scrim {
    background: rgb(9 11 18 / 0.05);
    box-shadow: inset 0 -12rem 9rem -2rem rgb(9 11 18 / 0.34);
    inset: 0;
    position: absolute;
  }

  /* Ambient sky (Weather tab): a dark base in the condition's hue, a broad blurred glow from the top and a smaller light
     (sun, moon or storm) in the corner. Solid fills shaped by blur only; every pixel stays dark enough that the white
     text roles keep >= 4.5:1 (the brightest glow core is about L 0.07). */
  .island-panel[data-sky] {
    --island-sky-base: #10182a;
    --island-sky-glow: #22406a;
    --island-sky-light: transparent;
    --island-rain: #9fb6ff;
    --island-curve: #a9c1ff;
    --island-warn-text: #ffe7b0;
    /* The city sheet and its field stay dark over the sky in every theme (the text roles above are white). */
    --island-sheet-bg: #182030;
    --js-surface-sunken: rgb(0 0 0 / 0.28);
  }

  .island-panel[data-sky='clear'] { --island-sky-base: #101a30; --island-sky-glow: #24467c; --island-sky-light: #6a5220; --island-curve: #ffd37a; }
  .island-panel[data-sky='night'] { --island-sky-base: #0e1028; --island-sky-glow: #23275e; --island-sky-light: #2a3166; }
  .island-panel[data-sky='partly'] { --island-sky-base: #111a2e; --island-sky-glow: #2a4166; --island-sky-light: #574520; --island-curve: #ffd37a; }
  .island-panel[data-sky='partly-night'] { --island-sky-base: #0f1229; --island-sky-glow: #262b55; }
  .island-panel[data-sky='cloudy'] { --island-sky-base: #151920; --island-sky-glow: #343c4a; --island-curve: #c9d4e6; }
  .island-panel[data-sky='fog'] { --island-sky-base: #16191f; --island-sky-glow: #383e48; --island-curve: #c9d4e6; }
  .island-panel[data-sky='drizzle'] { --island-sky-base: #101927; --island-sky-glow: #263a56; }
  .island-panel[data-sky='rain'] { --island-sky-base: #0f1727; --island-sky-glow: #21406a; }
  .island-panel[data-sky='snow'] { --island-sky-base: #131b28; --island-sky-glow: #384860; --island-curve: #e3ecff; }
  .island-panel[data-sky='storm'] { --island-sky-base: #130e23; --island-sky-glow: #3a2a62; --island-sky-light: #4a3a12; --island-curve: #cdb8ff; }

  .island-sky {
    background: var(--island-sky-base);
    inset: 0;
    overflow: hidden;
    pointer-events: none;
    position: absolute;
    z-index: 0;
  }

  .island-sky i {
    border-radius: var(--js-radius-full);
    position: absolute;
  }

  .island-sky-glow {
    background: var(--island-sky-glow);
    filter: blur(64px);
    height: 70%;
    left: -25%;
    top: -35%;
    width: 150%;
  }

  .island-sky-light {
    background: var(--island-sky-light);
    filter: blur(40px);
    height: 9rem;
    right: -3rem;
    top: -3rem;
    width: 9rem;
  }

  .island-sky .island-sky-scrim {
    border-radius: 0;
    box-shadow: inset 0 -10rem 8rem -3rem rgb(6 8 14 / 0.35);
    inset: 0;
  }

  /* Over a backdrop (duotone or sky, both always dark) the panel's roles turn white-family; hover fills follow. */
  @media (forced-colors: none) {
    .island-panel.has-backdrop {
      --js-fg-strong: #ffffff;
      --js-fg: rgb(255 255 255 / 0.94);
      /* Worst case under any cover is a highlight stop at L 0.115 (no scrim): white at 0.94 / 0.9 / 0.84 alpha composites
         to 5.7 / 5.3 / 4.7:1 there, and the danger pink to 4.69:1, so every small text role stays >= 4.5:1. */
      --js-fg-muted: rgb(255 255 255 / 0.9);
      --js-fg-subtle: rgb(255 255 255 / 0.84);
      --js-fg-on-hover: #ffffff;
      --js-fg-danger: #ffd2d8;
      --js-fill-control: rgb(255 255 255 / 0.14);
      --js-fill-subtle: rgb(255 255 255 / 0.06);
      --js-fill-hover: rgb(255 255 255 / 0.18);
      --js-fill-pressed: rgb(255 255 255 / 0.26);
      --js-stroke-soft: rgb(255 255 255 / 0.12);
      color: var(--js-fg);
    }
  }

  @media (forced-colors: active) {
    .island-backdrop,
    .island-sky {
      display: none;
    }
  }
</style>
