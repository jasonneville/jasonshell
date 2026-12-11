<script lang="ts">
  import { untrack } from 'svelte';
  import { createSubscriber } from 'svelte/reactivity';
  import WeatherGlyph from './WeatherGlyph.svelte';
  import { RADAR_RETRY_MS, type RadarController } from './radarController.svelte';
  import { createRadarMap, loadMapLibre, type RadarMapHandle, type RadarViewState } from './radarMap';
  import { RADAR_ATTRIBUTION, RADAR_HOME_ZOOM, RADAR_MAX_ZOOM, RADAR_MIN_ZOOM, mapLanguage } from './radarStyle';
  import type { WeatherCity } from './weatherController.svelte';
  import { userClock } from './weatherView';

  // Radar map of the Weather tab: a MapLibre vector base map (OpenFreeMap, greyscale, labels in the user's language) under
  // the RainViewer precipitation frames of the last hour, with the city marker, the frame time and Play / Pause (paused
  // on the newest frame until the user presses Play; only that frame's tiles load before the first Play, and a panel
  // close resets it). The map pans by dragging or with the arrow keys and zooms (4 .. 11) with the wheel, the buttons
  // or + / -; Recenter (or 0 / Home) returns to the city at zoom 7, as does a city change. The map is built while the
  // panel is open and this card is shown, and destroyed when either ends (a reopen builds a fresh one).
  // Rust lists the frames (RadarController) and proxies every tile; nothing is requested while the panel is closed.
  interface Props {
    controller: RadarController;
    city: WeatherCity | null;
    /** The panel is open (nothing is requested or animated while it is closed). */
    open: boolean;
  }
  let { controller, city, open }: Props = $props();

  const PAN_STEP = 64;
  /** The zoom limits apply to the real zoom: a wheel-zoomed 10.6 (shown as 11) can still zoom in. */
  const EPSILON = 0.001;

  const motionQuery = typeof window !== 'undefined' && typeof window.matchMedia === 'function'
    ? window.matchMedia('(prefers-reduced-motion: reduce)')
    : null;
  const subscribeMotion = createSubscriber((update) => {
    motionQuery?.addEventListener?.('change', update);
    return () => motionQuery?.removeEventListener?.('change', update);
  });
  const reducedMotion = () => {
    subscribeMotion();
    return motionQuery?.matches ?? false;
  };

  /** The OpenMapTiles label language (browser languages; fixed for the life of the card). */
  const language = mapLanguage();

  const latitude = $derived(Number(city?.latitude));
  const longitude = $derived(Number(city?.longitude));
  const located = $derived(city !== null && Number.isFinite(latitude) && Number.isFinite(longitude));

  const frames = $derived(controller.frames);
  /** The shown frame: the newest until the loop (or nothing) moves it; a new list starts again at the newest. */
  let frameIndex = $derived(Math.max(0, frames.length - 1));
  /** The loop is paused until the user presses Play (not persisted; a remount starts paused again). */
  let userPlaying = $state(false);
  /** Set by the first Play: until then only the newest frame's tiles are loaded by the map. */
  let started = $state(false);
  const playing = $derived(open && frames.length > 1 && userPlaying);
  const mapFrames = $derived(started ? frames : frames.slice(-1));
  const frame = $derived(frames[Math.min(frameIndex, frames.length - 1)] ?? null);
  const time = $derived(frame ? userClock(frame.time * 1000) : '');

  /** The map could not start or lost its GPU context (no WebGL): the card reads "Radar unavailable". */
  let mapFailed = $state(false);
  const unavailable = $derived(mapFailed || (controller.failed && !controller.received));
  const showMap = $derived(open && located && !unavailable && controller.received);

  let host = $state<HTMLElement>();
  let handle = $state.raw<RadarMapHandle | null>(null);
  let view = $state.raw<RadarViewState | null>(null);
  let dragging = $state(false);
  /** The real (unrounded) zoom the view rests at or is easing to: Zoom in / out disable only at the true limits. */
  const exactZoom = $derived(view?.targetZoom ?? view?.zoom ?? RADAR_HOME_ZOOM);
  const zoom = $derived(Math.round(view?.zoom ?? RADAR_HOME_ZOOM));

  // Ask for the frame list while open (the controller reuses a fresh list and retries a failure after a minute).
  $effect(() => {
    if (!open) return;
    const ask = () => untrack(() => controller.ensure());
    ask();
    const refresh = setInterval(ask, RADAR_RETRY_MS);
    return () => {
      clearInterval(refresh);
      // A reopen tries the map again (a lost GPU context may be back).
      mapFailed = false;
      // The card stays mounted while the panel is closed: a reopen is paused (newest frame only) again.
      userPlaying = false;
      started = false;
    };
  });

  // Build the map once its box exists; destroy it when the card goes (closed panel, other tab, failure).
  $effect(() => {
    const container = host;
    if (!container) return;
    const start = untrack(() => ({ city: { latitude, longitude }, reducedMotion: reducedMotion() }));
    let cancelled = false;
    let created: RadarMapHandle | null = null;
    let stopView: (() => void) | null = null;
    loadMapLibre()
      .then(() => {
        if (cancelled) return;
        try {
          created = createRadarMap(container, {
            lang: language,
            city: start.city,
            reducedMotion: start.reducedMotion,
            onFail: () => { mapFailed = true; }
          });
        } catch {
          container.replaceChildren();
          mapFailed = true;
          return;
        }
        stopView = created.onView((next) => { view = next; });
        handle = created;
      })
      .catch(() => {
        if (!cancelled) mapFailed = true;
      });
    return () => {
      cancelled = true;
      stopView?.();
      created?.destroy();
      container.replaceChildren();
      handle = null;
      view = null;
      dragging = false;
    };
  });

  // A city change recentres on the new city at the home zoom.
  $effect(() => {
    const map = handle;
    if (!map || !located) return;
    const next = { latitude, longitude };
    untrack(() => map.setCity(next));
  });

  $effect(() => {
    handle?.setFrames(mapFrames);
  });

  $effect(() => {
    handle?.showFrame(started ? Math.min(frameIndex, frames.length - 1) : mapFrames.length - 1);
  });

  // The loop: one frame every 600 ms, holding the newest a little longer.
  $effect(() => {
    if (!playing) return;
    const last = frames.length - 1;
    const timer = setTimeout(() => {
      frameIndex = frameIndex >= last ? 0 : frameIndex + 1;
    }, frameIndex >= last ? 1400 : 600);
    return () => clearTimeout(timer);
  });

  function toggle() {
    if (!playing) started = true;
    userPlaying = !playing;
  }

  // ------------------------------------------------------------------------------------------------------ input
  const onButton = (target: EventTarget | null) => Boolean((target as Element | null)?.closest?.('button'));

  /** Grabbing cursor from press to release (the release may land outside the map). */
  function pointerdown(event: PointerEvent) {
    if (event.button !== 0 || !handle || onButton(event.target)) return;
    dragging = true;
    const release = () => {
      dragging = false;
      window.removeEventListener('pointerup', release);
      window.removeEventListener('pointercancel', release);
    };
    window.addEventListener('pointerup', release);
    window.addEventListener('pointercancel', release);
  }

  /** The wrapper is the one focus target of the map: focus that lands on the canvas moves back to it. */
  function focusin(event: FocusEvent) {
    const wrapper = event.currentTarget as HTMLElement;
    if (event.target !== wrapper && !onButton(event.target)) wrapper.focus({ preventScroll: true });
  }

  /** MapLibre zooms on the wheel itself; this only keeps the gesture from paging the carousel or scrolling the panel. */
  function wheelGuard(surface: HTMLElement) {
    const onwheel = (event: WheelEvent) => event.stopPropagation();
    surface.addEventListener('wheel', onwheel, { passive: false });
    return () => surface.removeEventListener('wheel', onwheel);
  }

  function keydown(event: KeyboardEvent) {
    if (!handle || onButton(event.target) || event.altKey || event.ctrlKey || event.metaKey) return;
    const pan = { ArrowLeft: [-PAN_STEP, 0], ArrowRight: [PAN_STEP, 0], ArrowUp: [0, -PAN_STEP], ArrowDown: [0, PAN_STEP] }[event.key];
    if (pan) handle.panBy(pan[0]!, pan[1]!);
    else if (event.key === '+' || event.key === '=') handle.zoomBy(1);
    else if (event.key === '-' || event.key === '_') handle.zoomBy(-1);
    else if (event.key === '0' || event.key === 'Home') handle.recenter();
    else return;
    event.preventDefault();
  }

  // ---------------------------------------------------------------------------------------------------- credits
  const uid = $props.id();
  const creditsId = `${uid}-credits`;
  let creditsBox = $state<HTMLElement>();
  /** Pinned open by a click; peeked by hover or keyboard focus. */
  let creditsPinned = $state(false);
  let creditsPeek = $state(false);
  const creditsShown = $derived(showMap && (creditsPinned || creditsPeek));

  function toggleCredits() {
    if (creditsPinned) {
      creditsPinned = false;
      creditsPeek = false;
    } else {
      creditsPinned = true;
    }
  }

  function closeCredits() {
    creditsPinned = false;
    creditsPeek = false;
  }

  /** Escape closes the credit first (document listeners run before the panel's window one, which skips handled keys). */
  function creditsKeydown(event: KeyboardEvent) {
    if (event.key !== 'Escape' || !creditsShown || event.defaultPrevented) return;
    event.preventDefault();
    closeCredits();
  }

  function creditsOutside(event: PointerEvent) {
    if (!creditsPinned) return;
    const target = event.target as Node | null;
    if (target && creditsBox?.contains(target)) return;
    closeCredits();
  }

  const cityName = $derived(city?.name ?? 'the city');
  /** Read on demand by assistive tech (not announced on every frame). */
  const summary = $derived(frame
    ? `Radar loop, frame ${Math.min(frameIndex, frames.length - 1) + 1} of ${frames.length}, ${time}${playing ? ', playing' : ', paused'}. Zoom ${zoom}${view?.atHome ? `, centred on ${cityName}` : ''}.`
    : '');
</script>

<section class="weather-radar" data-testid="weather-radar" aria-label="Radar">
  <!-- The map is one focusable widget (role application) that takes pointer drags, the wheel and keys itself. -->
  <!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
  <div
    class={['weather-radar-map', dragging && 'is-dragging']}
    data-testid="weather-radar-map"
    data-no-drag
    data-zoom={view ? zoom : undefined}
    data-language={language}
    role="application"
    aria-roledescription="map"
    aria-label={`Radar map of ${cityName}. Drag or use the arrow keys to pan, plus and minus to zoom, 0 to recenter.`}
    tabindex="0"
    onpointerdown={pointerdown}
    onkeydown={keydown}
    onfocusin={focusin}
    {@attach wheelGuard}
  >
    {#if showMap}
      <div class="weather-radar-canvas" bind:this={host}></div>
      {#if handle}
        <div class="weather-radar-zoom">
          <button type="button" aria-label="Zoom in" title="Zoom in" disabled={exactZoom >= RADAR_MAX_ZOOM - EPSILON} onclick={() => handle?.zoomBy(1)}>
            <svg width="12" height="12" viewBox="0 0 12 12" aria-hidden="true" focusable="false"><path d="M6 2v8M2 6h8" /></svg>
          </button>
          <button type="button" aria-label="Zoom out" title="Zoom out" disabled={exactZoom <= RADAR_MIN_ZOOM + EPSILON} onclick={() => handle?.zoomBy(-1)}>
            <svg width="12" height="12" viewBox="0 0 12 12" aria-hidden="true" focusable="false"><path d="M2 6h8" /></svg>
          </button>
          <button type="button" aria-label="Recenter" title="Recenter on the city" disabled={view?.atHome ?? true} onclick={() => handle?.recenter()}>
            <svg width="12" height="12" viewBox="0 0 12 12" aria-hidden="true" focusable="false"><circle cx="6" cy="6" r="3.2" /><path d="M6 0.8v1.8M6 9.4v1.8M0.8 6h1.8M9.4 6h1.8" /></svg>
          </button>
        </div>
        {#if frames.length}
          <p class="weather-radar-sr">{summary}</p>
          <div class="weather-radar-bar">
            <button
              type="button"
              class="weather-radar-play"
              aria-label={playing ? 'Pause radar loop' : 'Play radar loop'}
              title={playing ? 'Pause' : 'Play'}
              onclick={toggle}
            >
              {#if playing}
                <svg width="12" height="12" viewBox="0 0 12 12" aria-hidden="true" focusable="false"><rect x="2.5" y="2" width="2.5" height="8" rx="0.6" /><rect x="7" y="2" width="2.5" height="8" rx="0.6" /></svg>
              {:else}
                <svg width="12" height="12" viewBox="0 0 12 12" aria-hidden="true" focusable="false"><path d="M3.5 2.2v7.6a.5.5 0 0 0 .76.43l6.1-3.8a.5.5 0 0 0 0-.86l-6.1-3.8a.5.5 0 0 0-.76.43z" /></svg>
              {/if}
            </button>
            <span class="weather-radar-time" data-testid="weather-radar-time">{time}</span>
            <span class="weather-radar-steps" aria-hidden="true">
              {#each frames as item, f (item.time)}<i class={[f === frameIndex && 'is-shown']}></i>{/each}
            </span>
          </div>
        {:else}
          <p class="weather-radar-note" role="status">No radar data right now</p>
        {/if}
      {:else}
        <div class="weather-radar-state">
          <WeatherGlyph name="m-precip" size={16} />
          <p role="status">Loading radar</p>
        </div>
      {/if}
    {:else if unavailable}
      <div class="weather-radar-state">
        <WeatherGlyph name="offline" size={18} />
        <p role="status">Radar unavailable</p>
      </div>
    {:else}
      <div class="weather-radar-state">
        <WeatherGlyph name="m-precip" size={16} />
        <p role="status">Loading radar</p>
      </div>
    {/if}
  </div>
  <!-- Map credits: an info button over the map's top-left corner (the zoom buttons hold the top-right, the play bar the
       bottom-left), outside the application role. Hover or keyboard focus shows the credit; a click pins it until a
       second click, a click elsewhere or Escape. -->
  {#if showMap}
    <!-- svelte-ignore a11y_no_static_element_interactions (hover only previews what the button shows) -->
    <div
      class="weather-radar-credits"
      bind:this={creditsBox}
      onpointerenter={() => { creditsPeek = true; }}
      onpointerleave={() => { creditsPeek = false; }}
    >
      <button
        type="button"
        class="weather-radar-info"
        data-testid="weather-radar-credits-button"
        aria-label="Map credits"
        aria-expanded={creditsShown}
        aria-controls={creditsId}
        onclick={toggleCredits}
        onfocus={(event) => { if ((event.currentTarget as HTMLElement).matches(':focus-visible')) creditsPeek = true; }}
        onblur={() => { creditsPeek = false; }}
      >
        <svg width="14" height="14" viewBox="0 0 14 14" aria-hidden="true" focusable="false"><circle cx="7" cy="7" r="6" /><path d="M7 6.2v4" /><circle class="dot" cx="7" cy="4.1" r="0.6" /></svg>
      </button>
      <p class="weather-radar-credit" id={creditsId} data-testid="weather-radar-credit" hidden={!creditsShown}>{RADAR_ATTRIBUTION}</p>
    </div>
  {/if}
</section>

<svelte:document onpointerdown={creditsOutside} onkeydown={creditsKeydown} />

<style>
  .weather-radar {
    display: flex;
    flex-direction: column;
    min-height: 0;
    min-width: 0;
    position: relative;
  }

  .weather-radar-map {
    background: #0e1420;
    border: 1px solid var(--js-stroke-soft);
    border-radius: var(--js-radius-md);
    cursor: grab;
    flex: 1 1 0;
    isolation: isolate;
    min-height: 0;
    overflow: hidden;
    position: relative;
    touch-action: none;
    user-select: none;
  }

  .weather-radar-map.is-dragging {
    cursor: grabbing;
  }

  .weather-radar-map:focus-visible {
    outline: 2px solid var(--js-stroke-focus);
    outline-offset: 1px;
  }

  /* The MapLibre container. The library's own stylesheet is not loaded: these few rules are all the map needs, and the
     canvas inherits the wrapper's grab / grabbing cursor. */
  .weather-radar-canvas {
    border-radius: inherit;
    inset: 0;
    overflow: hidden;
    position: absolute;
  }

  .weather-radar-canvas :global(.maplibregl-canvas) {
    left: 0;
    outline: none;
    position: absolute;
    top: 0;
  }

  .weather-radar-canvas :global(.maplibregl-marker) {
    left: 0;
    position: absolute;
    top: 0;
    will-change: transform;
  }

  .weather-radar-sr {
    clip-path: inset(50%);
    height: 1px;
    margin: 0;
    overflow: hidden;
    position: absolute;
    white-space: nowrap;
    width: 1px;
  }

  .weather-radar-canvas :global(.weather-radar-marker) {
    background: var(--js-color-accent);
    border: 2px solid #fff;
    border-radius: var(--js-radius-full);
    box-shadow: 0 0 0 4px rgb(0 0 0 / 0.35);
    height: 10px;
    pointer-events: none;
    width: 10px;
  }

  .weather-radar-zoom {
    background: rgb(10 14 22 / 0.72);
    border-radius: var(--js-radius-md);
    cursor: default;
    display: grid;
    padding: var(--js-space-0-5);
    position: absolute;
    right: var(--js-space-1-5);
    top: var(--js-space-1-5);
  }

  .weather-radar-zoom button {
    align-items: center;
    background: transparent;
    border: 0;
    border-radius: var(--js-radius-sm);
    color: #f2f5fb;
    cursor: pointer;
    display: inline-flex;
    height: var(--js-space-6);
    justify-content: center;
    padding: 0;
    width: var(--js-space-6);
  }

  .weather-radar-zoom svg {
    fill: none;
    stroke: currentColor;
    stroke-linecap: round;
    stroke-width: 1.6;
  }

  .weather-radar-zoom button:hover:not(:disabled) {
    background: rgb(255 255 255 / 0.18);
  }

  .weather-radar-zoom button:disabled {
    cursor: default;
    opacity: 0.38;
  }

  .weather-radar-zoom button:focus-visible {
    outline: 2px solid var(--js-stroke-focus);
    outline-offset: 0;
  }

  .weather-radar-bar,
  .weather-radar-zoom {
    cursor: default;
  }

  /* The bar and notes sit on the map, which is always dark: fixed light-on-dark colours keep them legible in every theme. */
  .weather-radar-bar {
    align-items: center;
    background: rgb(10 14 22 / 0.72);
    border-radius: var(--js-radius-full);
    bottom: var(--js-space-1-5);
    color: #f2f5fb;
    display: flex;
    font: var(--js-type-caption);
    font-variant-numeric: tabular-nums;
    gap: var(--js-space-1-5);
    left: var(--js-space-1-5);
    max-width: calc(100% - var(--js-space-3));
    padding: var(--js-space-0-5) var(--js-space-2) var(--js-space-0-5) var(--js-space-0-5);
    position: absolute;
  }

  .weather-radar-play {
    align-items: center;
    background: rgb(255 255 255 / 0.14);
    border: 0;
    border-radius: var(--js-radius-full);
    color: inherit;
    cursor: pointer;
    display: inline-flex;
    flex: 0 0 auto;
    height: var(--js-space-6);
    justify-content: center;
    padding: 0;
    width: var(--js-space-6);
  }

  .weather-radar-play svg {
    fill: currentColor;
  }

  .weather-radar-play:hover {
    background: rgb(255 255 255 / 0.26);
  }

  .weather-radar-play:focus-visible {
    outline: 2px solid var(--js-stroke-focus);
    outline-offset: 1px;
  }

  .weather-radar-time {
    white-space: nowrap;
  }

  .weather-radar-steps {
    display: inline-flex;
    gap: 3px;
  }

  .weather-radar-steps i {
    background: rgb(255 255 255 / 0.3);
    border-radius: var(--js-radius-full);
    height: 4px;
    width: 4px;
  }

  .weather-radar-steps i.is-shown {
    background: #fff;
  }

  .weather-radar-note {
    background: rgb(10 14 22 / 0.72);
    border-radius: var(--js-radius-full);
    color: #f2f5fb;
    /* Where the play bar sits when there are frames (the credits button holds the top-left corner). */
    bottom: var(--js-space-1-5);
    font: var(--js-type-caption);
    left: var(--js-space-1-5);
    margin: 0;
    padding: var(--js-space-0-5) var(--js-space-2);
    position: absolute;
    white-space: nowrap;
  }

  .weather-radar-state {
    align-content: center;
    color: #c9d2e3;
    display: grid;
    font: var(--js-type-caption);
    gap: var(--js-space-1);
    inset: 0;
    justify-items: center;
    position: absolute;
  }

  .weather-radar-state p {
    margin: 0;
  }

  /* Map credits: a round info button in the top-left corner (same chip colours as the zoom group, so it reads over rain
     too) and, while shown, the full credit below it. The credit wraps instead of truncating and leaves room for the zoom
     buttons at the right. */
  .weather-radar-credits {
    left: calc(var(--js-space-1-5) + 1px);
    max-width: calc(100% - var(--js-space-6) - var(--js-space-1) - 2 * var(--js-space-1-5) - var(--js-space-2) - 2px);
    position: absolute;
    top: calc(var(--js-space-1-5) + 1px);
  }

  .weather-radar-info {
    align-items: center;
    background: rgb(10 14 22 / 0.72);
    border: 0;
    border-radius: var(--js-radius-full);
    color: #c9d2e3;
    cursor: pointer;
    display: inline-flex;
    height: var(--js-space-6);
    justify-content: center;
    padding: 0;
    width: var(--js-space-6);
  }

  .weather-radar-info svg {
    fill: none;
    stroke: currentColor;
    stroke-linecap: round;
    stroke-width: 1.4;
  }

  .weather-radar-info svg .dot {
    fill: currentColor;
    stroke-width: 0.8;
  }

  .weather-radar-info:hover,
  .weather-radar-info[aria-expanded='true'] {
    background: rgb(10 14 22 / 0.9);
    color: #f2f5fb;
  }

  .weather-radar-info:focus-visible {
    outline: 2px solid var(--js-stroke-focus);
    outline-offset: 1px;
  }

  .weather-radar-credit[hidden] {
    display: none;
  }

  .weather-radar-credit {
    background: rgb(10 14 22 / 0.86);
    border-radius: var(--js-radius-sm);
    color: #c9d2e3;
    font: var(--js-type-caption);
    margin: var(--js-space-1) 0 0;
    overflow-wrap: anywhere;
    padding: var(--js-space-0-5) var(--js-space-1-5);
    width: max-content;
    max-width: 100%;
  }

  @media (forced-colors: active) {
    .weather-radar-map {
      border-color: CanvasText;
    }

    .weather-radar-bar,
    .weather-radar-note {
      background: Canvas;
      border: 1px solid CanvasText;
      color: CanvasText;
      forced-color-adjust: none;
    }

    .weather-radar-zoom {
      background: Canvas;
      border: 1px solid CanvasText;
      forced-color-adjust: none;
    }

    .weather-radar-zoom button {
      color: ButtonText;
    }

    .weather-radar-zoom button:disabled {
      color: GrayText;
      opacity: 1;
    }

    .weather-radar-play {
      background: ButtonFace;
      border: 1px solid ButtonText;
      color: ButtonText;
      forced-color-adjust: none;
    }

    .weather-radar-steps i {
      background: GrayText;
    }

    .weather-radar-steps i.is-shown,
    .weather-radar-canvas :global(.weather-radar-marker) {
      background: Highlight;
      forced-color-adjust: none;
    }

    .weather-radar-info {
      background: ButtonFace;
      border: 1px solid ButtonText;
      color: ButtonText;
      forced-color-adjust: none;
    }

    .weather-radar-credit {
      background: Canvas;
      border: 1px solid CanvasText;
      color: CanvasText;
      forced-color-adjust: none;
    }

    .weather-radar-state {
      color: CanvasText;
    }
  }
</style>
