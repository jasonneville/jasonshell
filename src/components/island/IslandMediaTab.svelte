<script lang="ts">
  import type { MediaAction } from '../../ipc/bindings';
  import { markIconFailed } from '../../lib/iconFailures.svelte';
  import { ISLAND_ALERT_THRESHOLD, ringFraction, ringPercentText } from '../../features/island/island';
  import { MIN_BAR_SCALE, PANEL_WAVEFORM_BARS } from '../../features/island/waveform';
  import type { MediaSession } from '../../features/top-bar/media';
  import { IconButton, InlineStatus, Skeleton } from '../../ui';
  import StatusGlyph from '../icons/StatusGlyph.svelte';

  // Tall Media tab of the island panel: a large cover tile, the track text and app source, the 32-bar live strip and the
  // transport, centred in the room above the CPU/RAM rings, which sit pinned to the bottom. In a resized panel it stays one
  // centred column (at most 26rem wide) and the cover grows with the panel height (112px at 600, capped at 176px).
  // Presentation only: the surface owns the feeds, the waveform history and the commands.
  interface Ring { id: 'cpu' | 'ram'; label: string; detail: string; value: number | null }
  interface Props {
    session: MediaSession | null;
    loading: boolean;
    failed: boolean;
    title: string;
    subtitle: string;
    initial: string;
    artSrc: string | null | undefined;
    appIconSrc: string | null | undefined;
    toggleLabel: string;
    playing: boolean;
    history: number[];
    waveform: 'static' | 'idle' | 'live';
    accent: string | undefined;
    rings: readonly Ring[];
    onsend: (action: MediaAction) => void;
  }
  let { session, loading, failed, title, subtitle, initial, artSrc, appIconSrc, toggleLabel, playing, history, waveform, accent, rings, onsend }: Props = $props();

  const fade = (index: number) => (0.3 + (0.7 * index) / (PANEL_WAVEFORM_BARS - 1)).toFixed(3);
  const barScale = (level: number) => {
    const clamped = Number.isFinite(level) ? Math.min(1, Math.max(0, level)) : 0;
    return `scaleY(${Math.max(clamped, MIN_BAR_SCALE).toFixed(3)})`;
  };
</script>

<div class="island-media-tab">
  <section class="island-media">
    {#if loading}
      <div class="island-art island-art-placeholder" aria-hidden="true"></div>
      <Skeleton class="island-media-skeleton" lines={3} height="12px" />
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
      <div class="island-waveform" data-testid="island-waveform" aria-hidden="true" data-state={playing ? 'playing' : 'paused'} data-waveform={waveform} style:--island-wave={accent}>
        {#each history as level, index}<i style:opacity={fade(index)} style:transform={barScale(level)}></i>{/each}
      </div>
      <div class="island-transport">
        <IconButton class="island-transport-button" size="lg" label="Previous track" tooltip="" disabled={!session.canPrevious} onclick={() => onsend('previous')}>
          <StatusGlyph name="skip_previous" />
        </IconButton>
        <IconButton class="island-transport-button island-transport-toggle" variant="primary" size="lg" label={toggleLabel} tooltip="" disabled={!session.canPlayPause} onclick={() => onsend('playPause')}>
          <StatusGlyph name={toggleLabel === 'Pause' ? 'pause' : 'play'} />
        </IconButton>
        <IconButton class="island-transport-button" size="lg" label="Next track" tooltip="" disabled={!session.canNext} onclick={() => onsend('next')}>
          <StatusGlyph name="skip_next" />
        </IconButton>
      </div>
    {:else}
      <div class="island-art island-art-placeholder" aria-hidden="true"><StatusGlyph name="play" /></div>
      <div class="island-media-meta">
        <p class="island-media-title">Nothing playing</p>
        {#if failed}
          <InlineStatus tone="error">Media status unavailable</InlineStatus>
        {:else}
          <p class="island-media-hint">Play something in Spotify, a browser or another media app.</p>
        {/if}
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
  .island-media-tab {
    display: flex;
    flex-direction: column;
    gap: var(--js-space-3);
    height: 100%;
    margin-inline: auto;
    max-inline-size: 26rem;
    min-height: 0;
    width: 100%;
  }

  /* The hero block takes the room the rings leave and sits centred in it. */
  .island-media {
    align-content: center;
    display: grid;
    flex: 1 1 auto;
    gap: var(--js-space-3);
    justify-items: center;
    min-height: 0;
    min-width: 0;
    text-align: center;
  }

  .island-media-row {
    display: grid;
    gap: var(--js-space-3);
    justify-items: center;
    min-width: 0;
    width: 100%;
  }

  /* The cover itself (unfiltered), else the app icon on a control tile, else the app's initial on the accent tile. */
  .island-art {
    align-items: center;
    background: var(--js-fill-accent);
    border-radius: var(--js-radius-lg);
    color: var(--js-fg-on-accent);
    display: flex;
    flex: 0 0 auto;
    font: var(--js-type-display);
    /* 112px in the default window, growing a quarter of the extra panel height (cqh of the `island` container). */
    height: clamp(112px, calc(112px + (100cqh - 574px) * 0.25), 176px);
    justify-content: center;
    margin-block-end: var(--js-space-1);
    overflow: hidden;
    width: clamp(112px, calc(112px + (100cqh - 574px) * 0.25), 176px);
  }

  .island-art img {
    display: block;
    height: 100%;
    object-fit: cover;
    width: 100%;
  }

  .island-art-image {
    box-shadow: 0 10px 30px rgb(0 0 0 / 0.45), inset 0 0 0 1px rgb(255 255 255 / 0.08);
  }

  .island-art-icon {
    background: var(--js-fill-control);
  }

  .island-art-icon img {
    height: 3rem;
    object-fit: contain;
    width: 3rem;
  }

  .island-art-placeholder {
    background: var(--js-fill-control);
    color: var(--js-fg-subtle);
  }

  .island-art-placeholder :global(.status-glyph) {
    height: 2.25rem;
    width: 2.25rem;
  }

  .island-media :global(.island-media-skeleton) {
    justify-self: stretch;
    margin-inline: var(--js-space-8);
  }

  .island-media-meta {
    display: grid;
    gap: var(--js-space-0-5);
    justify-items: center;
    min-width: 0;
    width: 100%;
  }

  .island-media-title,
  .island-media-subtitle,
  .island-media-hint,
  .island-media-app {
    margin: 0;
    max-width: 100%;
    min-width: 0;
  }

  .island-media-title {
    color: var(--js-fg-strong);
    font: var(--js-type-subtitle);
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
    font: var(--js-type-body);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .island-media-source {
    align-items: center;
    display: flex;
    gap: var(--js-space-1-5);
    justify-content: center;
    margin-block-start: var(--js-space-1);
    max-width: 100%;
    min-width: 0;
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

  .island-media-hint {
    color: var(--js-fg-muted);
    font: var(--js-type-caption);
  }

  /* The live strip: its own row, centred on the transport axis. Bars grow from the bottom; older (left) bars fade. */
  .island-waveform {
    align-items: flex-end;
    color: var(--island-wave, var(--js-color-accent));
    display: flex;
    gap: 2px;
    height: 20px;
    transition: opacity var(--js-duration-fast) linear;
    width: min(100%, 16rem);
  }

  /* From the medium tier on the strip spans the (capped) column. */
  @container island (min-width: 518px) {
    .island-waveform {
      width: 100%;
    }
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
    gap: var(--js-space-4);
    justify-content: center;
  }

  .island-transport :global(.island-transport-button) {
    border-radius: var(--js-radius-full);
  }

  .island-transport :global(.island-transport-toggle) {
    height: calc(var(--js-control-lg) + var(--js-space-2));
    width: calc(var(--js-control-lg) + var(--js-space-2));
  }

  .island-transport :global(.island-transport-button:disabled) {
    opacity: 0.4;
  }

  .island-system {
    border-top: 1px solid var(--js-stroke-soft);
    display: grid;
    flex: 0 0 auto;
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

  /* Over the duotone backdrop (the surface sets it on the dialog) the text gets a soft shadow. */
  @media (forced-colors: none) {
    :global(.island-panel.has-backdrop) :is(.island-media-title, .island-media-subtitle, .island-media-app, .island-ring-label, .island-ring-value, .island-ring-detail) {
      text-shadow: 0 1px 2px rgb(0 0 0 / 0.45);
    }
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

    .island-media-title {
      color: CanvasText;
    }

    .island-waveform i {
      background: CanvasText;
      forced-color-adjust: none;
    }
  }
</style>
