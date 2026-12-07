<script lang="ts">
  import { onMount, untrack } from 'svelte';
  import { createSubscriber } from 'svelte/reactivity';
  import type { MediaAction } from '../ipc/bindings';
  import { IPC_COMMANDS } from '../ipc/commands';
  import { EVENTS } from '../ipc/events';
  import { invoke } from '../ipc/invoke';
  import { listenHere, subscribeAll } from '../ipc/subscriptions';
  import { iconSrc, markIconFailed } from '../lib/iconFailures.svelte';
  import { stateFeed, type StateFeedKey } from '../lib/stateFeed.svelte';
  import { duotonePalette } from '../features/island/duotone';
  import { ISLAND_ALERT_THRESHOLD, parseIslandMetrics, ringFraction, ringPercentText } from '../features/island/island';
  import { MIN_BAR_SCALE, PANEL_WAVEFORM_BARS, createLevelShaper, parseAudioPeak, pushLevel } from '../features/island/waveform';
  import { parseMediaSnapshot, playPauseLabel } from '../features/top-bar/media';
  import { IconButton, InlineStatus, Skeleton, panelEnter, panelExit } from '../ui';
  import StatusGlyph from './icons/StatusGlyph.svelte';

  // Island panel (window `island-panel`): the flyout that hangs under the top-bar island pill. Rust places the window
  // below the bar and owns every piece of state; the surface follows the `media` and `system-status` feeds only while it
  // is open (the open event subscribes afresh, the closed event and unmount release). Transport buttons are commands
  // whose effect shows up in the next frame (no optimistic labels). Track text is untrusted and only rendered as text.
  // D1 duotone: while a session exists the panel sits on a two-stop gradient map of the cover art (or, without art, of a
  // large faint app icon / initial). The stops are clamped dark (src/features/island/duotone.ts), so white text keeps
  // >= 6.3:1 on any cover. Art and icon URLs come only from the sanitised feed fields and are bound as `src` only.
  // A centred 32-bar strip under the meta row draws the `audio-peak` history (newest on the right, older bars fading);
  // the feed is held only while the panel is open, the session is playing and motion is allowed.
  const media = stateFeed('media');
  const system = stateFeed('system-status');
  const audioPeak = stateFeed('audio-peak');
  const uid = $props.id();
  const filterId = `island-duotone-${uid}`;
  let releaseFeeds: (() => void) | null = null;
  let dialog: HTMLElement | undefined = $state();
  let panelOpen = $state(false);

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
  const waveActive = $derived(panelOpen && playing && !reducedMotion());
  const waveform = $derived.by(() => {
    if (!playing || reducedMotion()) return 'static';
    return peakLive && audioPeak.error === null && audioPeak.status !== 'error' ? 'live' : 'idle';
  });

  const isNewer = (key: StateFeedKey, last: StateFeedKey | null) =>
    !last || key.epoch > last.epoch || (key.epoch === last.epoch && key.version > last.version);

  // One applied snapshot steps the history once (no local timer). Frames that land after the strip froze are ignored.
  function stepWaveform(value: unknown) {
    if (!waveActive) return;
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
        // Pause and reduced motion keep the drawn history frozen; closing and a vanished session clear it elsewhere.
        peakLive = false;
      };
    });
  });

  const fade = (index: number) => (0.3 + (0.7 * index) / (PANEL_WAVEFORM_BARS - 1)).toFixed(3);
  const barScale = (level: number) => {
    const clamped = Number.isFinite(level) ? Math.min(1, Math.max(0, level)) : 0;
    return `scaleY(${Math.max(clamped, MIN_BAR_SCALE).toFixed(3)})`;
  };

  const rings = $derived([
    { id: 'cpu', label: 'CPU', detail: 'Processor', value: status?.cpuPercent ?? null },
    { id: 'ram', label: 'RAM', detail: 'Memory', value: status?.memoryPercent ?? null }
  ] as const);

  function follow() {
    releaseFeeds?.();
    const releaseMedia = media.start();
    const releaseSystem = system.start();
    releaseFeeds = () => {
      releaseMedia();
      releaseSystem();
    };
    panelOpen = true;
    // Focus lands on the dialog itself so it announces "Now playing and system, dialog"; Tab then reaches the buttons.
    dialog?.focus({ preventScroll: true });
  }

  function stopFollowing() {
    panelOpen = false;
    releaseFeeds?.();
    releaseFeeds = null;
    // The next open starts from silence.
    history = silence();
  }

  const CAPABILITY = { previous: 'canPrevious', playPause: 'canPlayPause', next: 'canNext' } as const;

  function send(action: MediaAction) {
    // A disabled button sends nothing, even if a synthetic click reaches it.
    if (!session?.[CAPABILITY[action]]) return;
    void invoke(IPC_COMMANDS.mediaControl, { action }).catch((error) => console.error(`Island panel: media ${action} failed`, error));
  }

  function handleKeydown(event: KeyboardEvent) {
    if (event.key !== 'Escape') return;
    void invoke(IPC_COMMANDS.hideIslandPanel).catch((error) => console.error('Island panel: hide failed', error));
  }

  onMount(() => {
    const unsubscribe = subscribeAll([
      () => listenHere(EVENTS.islandPanelOpen, follow),
      () => listenHere(EVENTS.islandPanelClosed, stopFollowing)
    ]);
    // A vanished session clears the strip, so the next track never shows the last one's bars.
    const stopMediaFrames = media.onSnapshot((value) => {
      if (!parseMediaSnapshot(value)?.session) history = silence();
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
  class={['island-panel', tone && 'has-backdrop']}
  id="island-panel"
  role="dialog"
  aria-label="Now playing and system"
  tabindex="-1"
  bind:this={dialog}
  {@attach panelEnter('top', { fromScale: { x: 0.24, y: 0.3 } })}
  {@attach panelExit()}
>
  {#if session && tone}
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

  <section class="island-media" aria-label="Media">
    {#if loading}
      <div class="island-media-row">
        <div class="island-art island-art-placeholder" aria-hidden="true"></div>
        <Skeleton class="island-media-skeleton" lines={3} height="12px" />
      </div>
    {:else if session}
      <div class="island-media-row">
        <div class={['island-art', artSrc ? 'island-art-image' : appIconSrc && 'island-art-icon']} data-testid="island-art" aria-hidden="true">
          {#if artSrc}
            <img src={artSrc} alt="" decoding="async" onerror={() => markIconFailed(artSrc ?? '')} />
          {:else if appIconSrc}
            <img src={appIconSrc} alt="" decoding="async" onerror={() => markIconFailed(appIconSrc ?? '')} />
          {:else}
            {initial}
          {/if}
        </div>
        <div class="island-media-meta">
          <p class="island-media-title" title={title}>{title}</p>
          {#if subtitle}<p class="island-media-subtitle" title={subtitle}>{subtitle}</p>{/if}
          <div class="island-media-source">
            {#if appIconSrc}
              <img class="island-media-app-icon" src={appIconSrc} alt="" width="16" height="16" decoding="async" onerror={() => markIconFailed(appIconSrc ?? '')} />
            {/if}
            <p class="island-media-app">
              <span class="island-media-app-name">{session.appName}</span>
              {#if session.status === 'paused'}<span class="island-media-state">Paused</span>{/if}
            </p>
          </div>
        </div>
      </div>
      <div class="island-waveform" data-testid="island-waveform" aria-hidden="true" data-state={playing ? 'playing' : 'paused'} data-waveform={waveform} style:--island-wave={tone?.accent}>
        {#each history as level, index}<i style:opacity={fade(index)} style:transform={barScale(level)}></i>{/each}
      </div>
      <div class="island-transport">
        <IconButton class="island-transport-button" size="lg" label="Previous track" tooltip="" disabled={!session.canPrevious} onclick={() => send('previous')}>
          <StatusGlyph name="skip_previous" />
        </IconButton>
        <IconButton class="island-transport-button island-transport-toggle" variant="primary" size="lg" label={toggleLabel} tooltip="" disabled={!session.canPlayPause} onclick={() => send('playPause')}>
          <StatusGlyph name={toggleLabel === 'Pause' ? 'pause' : 'play'} />
        </IconButton>
        <IconButton class="island-transport-button" size="lg" label="Next track" tooltip="" disabled={!session.canNext} onclick={() => send('next')}>
          <StatusGlyph name="skip_next" />
        </IconButton>
      </div>
    {:else}
      <div class="island-media-row">
        <div class="island-art island-art-placeholder" aria-hidden="true"><StatusGlyph name="play" /></div>
        <div class="island-media-meta">
          <p class="island-media-title">Nothing playing</p>
          {#if mediaFailed}
            <InlineStatus tone="error">Media status unavailable</InlineStatus>
          {:else}
            <p class="island-media-hint">Play something in Spotify, a browser or another media app.</p>
          {/if}
        </div>
      </div>
    {/if}
  </section>

  <section class="island-system" aria-label="System">
    {#each rings as ring (ring.id)}
      {@const alert = ring.value !== null && ring.value >= ISLAND_ALERT_THRESHOLD}
      <div class={['island-ring', `island-ring-${ring.id}`]} data-testid={`island-ring-${ring.id}`} data-alert={alert ? 'true' : undefined}>
        <svg class="island-ring-arc" viewBox="0 0 36 36" aria-hidden="true" focusable="false">
          <circle class="island-ring-track" cx="18" cy="18" r="15.9155" pathLength="100" />
          {#if ring.value !== null}
            <circle class="island-ring-fill" cx="18" cy="18" r="15.9155" pathLength="100" stroke-dasharray={`${ringFraction(ring.value) * 100} 100`} />
          {/if}
        </svg>
        <span class="island-ring-label">{ring.label}</span>
        <span class="island-ring-value">{ringPercentText(ring.value)}</span>
        <span class="island-ring-detail">{ring.value === null ? 'unavailable' : alert ? `${ring.detail}, high` : ring.detail}</span>
      </div>
    {/each}
  </section>
</div>

<style>
  :global(:root) {
    --js-panel-plate: var(--js-surface-flyout);
  }

  .island-panel {
    background: var(--js-surface-flyout);
    border: 1px solid var(--js-color-border);
    box-shadow: var(--js-elevation-3), var(--js-inset-highlight);
    box-sizing: border-box;
    color: var(--js-fg);
    display: flex;
    flex-direction: column;
    gap: var(--js-space-3);
    height: 100vh;
    min-width: 0;
    isolation: isolate;
    overflow: hidden;
    padding: var(--js-space-3) var(--js-space-4);
    position: relative;
    /* The flyout grows out of the pill above it. */
    transform-origin: top center;
    width: 100%;
  }

  /* The dialog takes focus only programmatically, on open; its own ring would outline the whole window. */
  .island-panel:focus {
    outline: none;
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

  /* Light bottom scrim (about 5% at the top to 32% at the bottom) as a soft inset shadow, which settles the rings. */
  .island-backdrop-scrim {
    background: rgb(9 11 18 / 0.05);
    box-shadow: inset 0 -9rem 7rem -2rem rgb(9 11 18 / 0.3);
    inset: 0;
    position: absolute;
  }

  .island-media,
  .island-system {
    position: relative;
    z-index: 1;
  }

  /* Over the backdrop the panel's roles turn white-family (the backdrop is always dark); hover fills follow. */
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
      --js-fill-hover: rgb(255 255 255 / 0.18);
      --js-fill-pressed: rgb(255 255 255 / 0.26);
      --js-stroke-soft: rgb(255 255 255 / 0.14);
      color: var(--js-fg);
    }

    .island-panel.has-backdrop :is(.island-media-title, .island-media-subtitle, .island-media-app, .island-ring-label, .island-ring-value, .island-ring-detail) {
      text-shadow: 0 1px 2px rgb(0 0 0 / 0.45);
    }
  }

  /* The media block takes the room the rings leave and sits centred in it, so short and two-line titles both balance. */
  .island-media {
    align-content: center;
    display: grid;
    flex: 1 1 auto;
    gap: var(--js-space-2);
    min-height: 0;
    min-width: 0;
  }

  .island-media-row {
    align-items: center;
    display: grid;
    gap: var(--js-space-3);
    grid-template-columns: auto minmax(0, 1fr);
    min-width: 0;
  }

  /* The cover itself (unfiltered), else the app icon on a control tile, else the app's initial on the accent tile. */
  .island-art {
    flex: 0 0 auto;
    overflow: hidden;
    align-items: center;
    background: var(--js-fill-accent);
    border-radius: var(--js-radius-lg);
    color: var(--js-fg-on-accent);
    display: flex;
    font: var(--js-type-title);
    height: 3.25rem;
    justify-content: center;
    width: 3.25rem;
  }

  .island-art img {
    display: block;
    height: 100%;
    object-fit: cover;
    width: 100%;
  }

  .island-art-image {
    box-shadow: 0 2px 10px rgb(0 0 0 / 0.35);
  }

  .island-art-icon {
    background: var(--js-fill-control);
  }

  .island-art-icon img {
    height: 1.75rem;
    object-fit: contain;
    width: 1.75rem;
  }

  .island-art-placeholder {
    background: var(--js-fill-control);
    color: var(--js-fg-subtle);
  }

  .island-art-placeholder :global(.status-glyph) {
    height: 1.5rem;
    width: 1.5rem;
  }

  .island-media-row :global(.island-media-skeleton) {
    min-width: 0;
  }

  .island-media-meta {
    display: grid;
    gap: var(--js-space-0-5);
    min-width: 0;
  }

  .island-media-title,
  .island-media-subtitle,
  .island-media-hint,
  .island-media-app {
    margin: 0;
    min-width: 0;
  }

  .island-media-title {
    color: var(--js-fg-strong);
    font: var(--js-type-body-strong);
    overflow-wrap: anywhere;
    /* Long titles clamp to two lines; the title attribute keeps the whole text. */
    display: -webkit-box;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    overflow: hidden;
  }

  .island-media-subtitle {
    color: var(--js-fg-muted);
    font: var(--js-type-caption);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .island-media-app {
    align-items: center;
    color: var(--js-fg-subtle);
    display: flex;
    font: var(--js-type-caption);
    gap: var(--js-space-1);
    overflow: hidden;
    white-space: nowrap;
  }

  .island-media-source {
    align-items: center;
    display: flex;
    gap: var(--js-space-1-5);
    min-width: 0;
  }

  .island-media-app-icon {
    flex: 0 0 auto;
    height: 1rem;
    object-fit: contain;
    width: 1rem;
  }

  .island-media-app-name {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .island-media-state {
    flex: 0 0 auto;
  }

  .island-media-state::before {
    content: '·';
    margin-inline-end: var(--js-space-1);
  }

  /* The live strip: its own row, centred on the transport axis. Bars grow from the bottom; older (left) bars fade. */
  .island-waveform {
    align-items: flex-end;
    color: var(--island-wave, var(--js-color-accent));
    display: flex;
    gap: 2px;
    height: 18px;
    margin-inline: auto;
    transition: opacity var(--js-duration-fast) linear;
    width: min(100%, 16rem);
  }

  .island-waveform i {
    background: currentColor;
    border-radius: var(--js-radius-full);
    flex: 1 1 0;
    height: 100%;
    min-width: 1px;
    transform: scaleY(0.16);
    transform-origin: 50% 100%;
  }

  /* About one and a half feed steps, linear: consecutive frames blend instead of snapping. */
  .island-waveform[data-waveform='live'] i {
    transition: transform var(--js-duration-press) /* 50ms */ linear;
  }

  .island-waveform[data-state='paused'] {
    opacity: 0.42;
  }

  .island-transport {
    align-items: center;
    display: flex;
    gap: var(--js-space-3);
    justify-content: center;
  }

  .island-transport :global(.island-transport-button) {
    border-radius: var(--js-radius-full);
  }

  .island-transport :global(.island-transport-toggle) {
    height: calc(var(--js-control-lg) + var(--js-space-1));
    width: calc(var(--js-control-lg) + var(--js-space-1));
  }

  .island-transport :global(.island-transport-button:disabled) {
    opacity: 0.4;
  }

  .island-media-hint {
    color: var(--js-fg-muted);
    font: var(--js-type-caption);
  }

  .island-system {
    border-top: 1px solid var(--js-stroke-soft);
    display: grid;
    gap: var(--js-space-4);
    grid-template-columns: repeat(2, minmax(0, 1fr));
    padding-top: var(--js-space-3);
  }

  .island-ring {
    --ring-color: var(--js-color-accent);
    align-items: center;
    column-gap: var(--js-space-3);
    display: grid;
    grid-template-areas: 'ring label' 'ring detail';
    grid-template-columns: 2.75rem minmax(0, 1fr);
    grid-template-rows: auto auto;
    min-width: 0;
  }

  .island-ring-ram {
    --ring-color: var(--js-fg-success);
  }

  .island-ring[data-alert='true'] {
    --ring-color: var(--js-status-error);
  }

  .island-ring-arc {
    grid-area: ring;
    height: 2.75rem;
    transform: rotate(-90deg);
    width: 2.75rem;
  }

  .island-ring-track,
  .island-ring-fill {
    fill: none;
    stroke-width: 3.5;
  }

  .island-ring-track {
    stroke: var(--js-fill-control);
  }

  .island-ring-fill {
    stroke: var(--ring-color);
    stroke-linecap: round;
  }

  .island-ring-value {
    color: var(--js-fg-strong);
    font: var(--js-type-caption);
    font-variant-numeric: tabular-nums;
    font-weight: var(--js-weight-semibold);
    grid-area: ring;
    justify-self: center;
  }

  .island-ring-label {
    align-self: end;
    color: var(--js-fg-muted);
    font: var(--js-type-caption);
    font-weight: var(--js-weight-semibold);
    grid-area: label;
    letter-spacing: 0.04em;
  }

  .island-ring-detail {
    align-self: start;
    color: var(--js-fg-subtle);
    font: var(--js-type-caption);
    grid-area: detail;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .island-ring[data-alert='true'] :is(.island-ring-label, .island-ring-detail) {
    color: var(--js-fg-danger);
  }

  @media (forced-colors: active) {
    .island-ring-fill {
      stroke: Highlight;
    }

    .island-ring[data-alert='true'] .island-ring-fill {
      stroke: Mark;
    }

    .island-art {
      border: 1px solid CanvasText;
    }

    .island-backdrop {
      display: none;
    }

    .island-media-title {
      color: CanvasText;
    }

    .island-waveform i {
      background: CanvasText;
      forced-color-adjust: none;
    }
  }
</style>
