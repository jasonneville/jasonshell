<script lang="ts">
  import { onMount } from 'svelte';
  import type { MediaAction } from '../ipc/bindings';
  import { IPC_COMMANDS } from '../ipc/commands';
  import { EVENTS } from '../ipc/events';
  import { invoke } from '../ipc/invoke';
  import { listenHere, subscribeAll } from '../ipc/subscriptions';
  import { stateFeed } from '../lib/stateFeed.svelte';
  import { ISLAND_ALERT_THRESHOLD, parseIslandMetrics, ringFraction, ringPercentText } from '../features/island/island';
  import { parseMediaSnapshot, playPauseLabel } from '../features/top-bar/media';
  import { IconButton, InlineStatus, Skeleton, panelEnter, panelExit } from '../ui';
  import StatusGlyph from './icons/StatusGlyph.svelte';

  // Island panel (window `island-panel`): the flyout that hangs under the top-bar island pill. Rust places the window
  // below the bar and owns every piece of state; the surface follows the `media` and `system-status` feeds only while it
  // is open (the open event subscribes afresh, the closed event and unmount release). Transport buttons are commands
  // whose effect shows up in the next frame (no optimistic labels). Track text is untrusted and only rendered as text.
  const media = stateFeed('media');
  const system = stateFeed('system-status');
  let releaseFeeds: (() => void) | null = null;
  let dialog: HTMLElement | undefined = $state();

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
    // Focus lands on the dialog itself so it announces "Now playing and system, dialog"; Tab then reaches the buttons.
    dialog?.focus({ preventScroll: true });
  }

  function stopFollowing() {
    releaseFeeds?.();
    releaseFeeds = null;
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
    return () => {
      stopFollowing();
      unsubscribe();
    };
  });
</script>

<svelte:window onkeydown={handleKeydown} />

<div
  class="island-panel"
  id="island-panel"
  role="dialog"
  aria-label="Now playing and system"
  tabindex="-1"
  bind:this={dialog}
  {@attach panelEnter('top', { fromScale: { x: 0.24, y: 0.3 } })}
  {@attach panelExit()}
>
  <section class="island-media" aria-label="Media">
    {#if loading}
      <div class="island-media-row">
        <div class="island-art island-art-placeholder" aria-hidden="true"></div>
        <Skeleton class="island-media-skeleton" lines={3} height="12px" />
      </div>
    {:else if session}
      <div class="island-media-row">
        <div class="island-art" data-testid="island-art" aria-hidden="true">{initial}</div>
        <div class="island-media-meta">
          <p class="island-media-title" title={title}>{title}</p>
          {#if subtitle}<p class="island-media-subtitle" title={subtitle}>{subtitle}</p>{/if}
          <p class={['island-media-app', session.status === 'playing' && 'is-playing']}>{session.appName}</p>
        </div>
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
    overflow: hidden;
    padding: var(--js-space-3) var(--js-space-4);
    /* The flyout grows out of the pill above it. */
    transform-origin: top center;
    width: 100%;
  }

  /* The dialog takes focus only programmatically, on open; its own ring would outline the whole window. */
  .island-panel:focus {
    outline: none;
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

  /* No thumbnails exist in the media feed: the app's initial on a flat accent tile stands in for album art. */
  .island-art {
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

  .island-media-app::before {
    background: var(--js-fg-subtle);
    border-radius: var(--js-radius-full);
    content: '';
    flex: 0 0 auto;
    height: var(--js-space-1-5);
    width: var(--js-space-1-5);
  }

  .island-media-app.is-playing::before {
    background: var(--js-fg-success);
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
  }
</style>
