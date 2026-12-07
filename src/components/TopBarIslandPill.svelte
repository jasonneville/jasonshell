<script lang="ts">
  import { onMount, tick, untrack } from 'svelte';
  import { createSubscriber } from 'svelte/reactivity';
  import { IPC_COMMANDS } from '../ipc/commands';
  import { EVENTS } from '../ipc/events';
  import { invoke } from '../ipc/invoke';
  import { listenHere, subscribeAll } from '../ipc/subscriptions';
  import { getInitialShellPreferences } from '../lib/shellPreferences';
  import { stateFeed } from '../lib/stateFeed.svelte';
  import { islandAlert, islandAriaLabel, islandPillState, parseIslandMetrics } from '../features/island/island';
  import { followCenterCollision } from '../features/island/islandCollision';
  import { WAVEFORM_BARS, createLevelShaper, parseAudioPeak, pushLevel } from '../features/island/waveform';
  import { parseMediaSnapshot } from '../features/top-bar/media';
  import { followConfirmedPreferences } from '../features/top-bar/topBarWidgetPreferences';

  // The island pill: one black capsule centered in the bar (outside the reorderable controls and the flex-end row). The
  // capsule is a plain wrapper around two buttons: a play/pause button (only while a session is playing or paused) and
  // the main pill button, which shows the media state as glyphs only (waveform, or a dot when idle) and glows when CPU or
  // memory is high; the numbers live in its accessible name and in the panel. The main button opens the `island-panel`
  // native window, which Rust places below the bar; `island-panel:closed` collapses the pill. The play/pause button and
  // a middle click on the main button toggle play/pause without touching the panel. The `media` and `system-status` feeds
  // are held only while the `mediaWidget` preference is on, decided from the confirmed preference.
  // While media plays, the bars are a live scrolling waveform of the default output's peak level: the `audio-peak` feed
  // (~30 Hz, linear 0..1) is held only while playing and not under reduced motion; each new frame is auto-ranged by a
  // level shaper (heights relative to the recent range, so loud mastered music still moves) and shifts the history one
  // slot left (newest on the right). Paused shows static dimmed bars; a feed error or a missing/malformed frame
  // falls back to the CSS equalizer loop.
  const media = stateFeed('media');
  const system = stateFeed('system-status');
  let enabled = $state(getInitialShellPreferences().mediaWidget);
  let ready = $state(false);
  let open = $state(false);
  /** A crowded bar reaches the middle: the pill gives way as a whole, like the other chips on a narrow bar. */
  let crowded = $state(false);
  let capsuleElement = $state<HTMLElement>();
  let playButton = $state<HTMLButtonElement>();
  let mainButton = $state<HTMLButtonElement>();
  const watchCrowding = (element: HTMLElement) => followCenterCollision(element, (collides) => { crowded = collides; });

  const audioPeak = stateFeed('audio-peak');
  /** Smallest drawn bar, so silence still reads as a row of dots rather than an empty gap. */
  const MIN_BAR_SCALE = 0.16;
  const silence = () => Array.from({ length: WAVEFORM_BARS }, () => 0);
  let history = $state.raw<number[]>(silence());
  /** A valid peak frame has arrived since the feed was last taken. */
  let peakLive = $state(false);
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

  onMount(() => {
    const stopPreferences = followConfirmedPreferences((preferences) => {
      enabled = preferences.mediaWidget;
      ready = true;
      // The pill leaves with its expanded state; the panel closes on its own (focus loss).
      if (!enabled) open = false;
    }, 'Top bar island');
    const stopListening = subscribeAll([() => listenHere(EVENTS.islandPanelClosed, () => { open = false; })]);
    return () => {
      stopPreferences();
      stopListening();
    };
  });

  $effect(() => {
    if (!ready || !enabled) return;
    return untrack(() => {
      const releaseMedia = media.start();
      const releaseSystem = system.start();
      return () => {
        releaseMedia();
        releaseSystem();
      };
    });
  });

  const session = $derived.by(() => {
    if (media.error !== null || media.status === 'error') return null;
    return parseMediaSnapshot(media.value)?.session ?? null;
  });
  const status = $derived.by(() => {
    if (system.error !== null || system.status === 'error') return null;
    return parseIslandMetrics(system.value);
  });
  const cpu = $derived(status?.cpuPercent ?? null);
  const memory = $derived(status?.memoryPercent ?? null);
  const pillState = $derived(islandPillState(session));
  const alert = $derived(islandAlert(cpu, memory));
  const label = $derived(islandAriaLabel(session, cpu, memory));
  const waveActive = $derived(ready && enabled && pillState === 'playing' && !reducedMotion());

  // Held only while the waveform is drawn. Each applied snapshot steps the history once (the feed calls back per frame,
  // even for a repeated level, and never for error frames), so there is no local timer.
  function stepWaveform(value: unknown) {
    const peak = parseAudioPeak(value);
    if (peak === null) {
      peakLive = false;
      return;
    }
    history = pushLevel(history, shaper.shape(peak));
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
        // No stale level survives a pause: the next play starts from silence and waits for a fresh frame.
        audioPeak.discard();
        shaper.reset();
        history = silence();
        peakLive = false;
      };
    });
  });

  const waveform = $derived.by(() => {
    if (!waveActive) return undefined;
    const healthy = peakLive && audioPeak.error === null && audioPeak.status !== 'error';
    return healthy ? 'live' : 'fallback';
  });
  const barScale = (level: number) => {
    const clamped = Number.isFinite(level) ? Math.min(1, Math.max(0, level)) : 0;
    return `scaleY(${Math.max(clamped, MIN_BAR_SCALE).toFixed(3)})`;
  };

  async function toggle(event: MouseEvent) {
    if (open) {
      open = false;
      await invoke(IPC_COMMANDS.hideIslandPanel).catch((error) => console.error('Failed to hide the island panel', error));
      return;
    }
    // The panel centres under the whole capsule (play button included), not only the main button.
    const rect = (capsuleElement ?? (event.currentTarget as HTMLElement)).getBoundingClientRect();
    open = true;
    try {
      await invoke(IPC_COMMANDS.showIslandPanel, { request: { anchorLeft: rect.left, anchorWidth: rect.width, toggle: true } });
    } catch (error) {
      open = false;
      console.error('Failed to show the island panel', error);
    }
  }

  // The play button leaves when the session goes idle; if it held focus, hand focus to the main button instead of
  // dropping it to the document. Runs before the DOM update, while the play button is still focused.
  $effect.pre(() => {
    if (pillState !== 'idle') return;
    untrack(() => {
      if (!playButton || document.activeElement !== playButton) return;
      void tick().then(() => mainButton?.focus());
    });
  });

  function playPause() {
    if (!session?.canPlayPause) return;
    void invoke(IPC_COMMANDS.mediaControl, { action: 'playPause' }).catch((error) => console.error('Island play/pause failed', error));
  }

  function middleClick(event: MouseEvent) {
    if (event.button !== 1) return;
    event.preventDefault();
    playPause();
  }
</script>

{#if ready && enabled}
  <div class="top-bar-island-capsule" bind:this={capsuleElement} data-crowded={crowded || undefined} {@attach watchCrowding}>
    {#if pillState !== 'idle'}
      <button
        type="button"
        class="top-bar-island-play"
        bind:this={playButton}
        aria-label={pillState === 'playing' ? 'Pause' : 'Play'}
        disabled={!session?.canPlayPause}
        onclick={playPause}
      >
        <svg viewBox="0 0 12 12" aria-hidden="true" focusable="false">
          {#if pillState === 'playing'}
            <rect x="2.5" y="2" width="2.5" height="8" rx="0.75" />
            <rect x="7" y="2" width="2.5" height="8" rx="0.75" />
          {:else}
            <path d="M3.5 2.2v7.6a.6.6 0 0 0 .9.5l6-3.8a.6.6 0 0 0 0-1L4.4 1.7a.6.6 0 0 0-.9.5Z" />
          {/if}
        </svg>
      </button>
    {/if}
    <button
      type="button"
      class="top-bar-island"
      bind:this={mainButton}
      data-state={pillState}
      data-alert={alert ?? undefined}
      data-crowded={crowded || undefined}
      aria-haspopup="dialog"
      aria-controls="island-panel"
      aria-expanded={open}
      aria-label={label}
      onclick={(event) => void toggle(event)}
      onauxclick={middleClick}
      onmousedown={(event) => { if (event.button === 1) event.preventDefault(); }}
    >
      {#if pillState === 'idle'}
        <span class="top-bar-island-dot" aria-hidden="true"></span>
      {:else}
        <span class="top-bar-island-eq" data-waveform={waveform} aria-hidden="true">
          {#each history as level, index (index)}<i style:transform={waveform === 'live' ? barScale(level) : undefined}></i>{/each}
        </span>
      {/if}
      {#if alert}<span class="top-bar-island-alert" aria-hidden="true"></span>{/if}
    </button>
  </div>
{/if}

<style>
  /* Island pill: one near-black capsule absolutely centered in the bar. It sits outside the flex-end row, so the
     controls and the clock never move for it. The capsule is a plain wrapper that owns the position, the look, the glow
     and the crowding; inside it a round play/pause button (accent glyph) sits before the main pill button. Glyphs only:
     a live waveform while media plays (static and dimmed when paused), a dim dot when idle, and an error (CPU) or warning
     (memory) glow at 85% or more. Motion is transform-only and stops when paused, idle or under reduced motion. */
  .top-bar-island-capsule {
    --island-glow: transparent;
    align-items: center;
    background: color-mix(in oklch, var(--js-color-surface-sunken) 25%, black);
    border: 1px solid var(--js-stroke-soft);
    border-radius: var(--js-radius-full);
    box-shadow: 0 0 0 1px var(--island-glow), 0 0 var(--js-space-2) var(--island-glow);
    display: inline-flex;
    gap: var(--js-space-0-5);
    height: min(1.4rem, calc(100% - var(--js-space-1)));
    justify-content: center;
    left: 50%;
    min-height: 1.25rem;
    min-width: 4.5rem;
    padding: 0 var(--js-space-0-5);
    position: absolute;
    top: 50%;
    transform: translate(-50%, -50%);
    transition: border-color var(--js-duration-fast) var(--js-ease-standard), box-shadow var(--js-duration-normal) var(--js-ease-standard);
    z-index: 1;
  }

  .top-bar-island-capsule:has(.top-bar-island[data-state='idle']) {
    min-width: 2.75rem;
  }

  .top-bar-island-capsule:has(.top-bar-island:hover, .top-bar-island[aria-expanded='true']) {
    border-color: var(--js-stroke-accent);
  }

  .top-bar-island-capsule:has(.top-bar-island:is([data-alert='cpu'], [data-alert='both'])) {
    --island-glow: color-mix(in srgb, var(--js-status-error) 60%, transparent);
    border-color: var(--island-glow);
  }

  .top-bar-island-capsule:has(.top-bar-island[data-alert='memory']) {
    --island-glow: color-mix(in srgb, var(--js-status-warning) 55%, transparent);
    border-color: var(--island-glow);
  }

  .top-bar-island-play,
  .top-bar-island {
    align-items: center;
    background: transparent;
    border: 0;
    border-radius: var(--js-radius-full);
    color: var(--js-fg);
    cursor: pointer;
    display: inline-flex;
    flex: 0 0 auto;
    justify-content: center;
    margin: 0;
    padding: 0;
    transition: background-color var(--js-duration-fast) var(--js-ease-standard), box-shadow var(--js-duration-fast) var(--js-ease-standard);
  }

  .top-bar-island-play:focus-visible,
  .top-bar-island:focus-visible {
    box-shadow: var(--js-focus-ring);
    outline: none;
  }

  /* Round hit target at the leading end of the capsule; the glyph carries the accent. */
  .top-bar-island-play {
    color: var(--js-topbar-island-accent);
    height: 1.1rem;
    width: 1.1rem;
  }

  .top-bar-island-play svg {
    fill: currentColor;
    height: 0.7rem;
    width: 0.7rem;
  }

  .top-bar-island-play:hover:not(:disabled) {
    background: color-mix(in srgb, var(--js-topbar-island-accent) 20%, transparent);
  }

  .top-bar-island-play:active:not(:disabled) svg {
    transform: scale(0.88);
  }

  .top-bar-island-play:disabled {
    cursor: default;
    opacity: 0.4;
  }

  .top-bar-island {
    flex: 1 1 auto;
    gap: var(--js-space-1-5);
    height: 1.1rem;
    padding: 0 var(--js-space-1-5);
  }

  .top-bar-island-dot {
    background: var(--js-fg-subtle);
    border-radius: var(--js-radius-full);
    height: var(--js-space-1-5);
    width: var(--js-space-3);
  }

  /* Waveform: thin bars centred in the box and scaled about their middle, so each level grows up and down at once and
     the row reads as a scrolling peak waveform (newest on the right). `data-waveform='live'` bars take an inline
     scaleY from the audio-peak history and glide between ~30 Hz steps; `fallback` (feed error, no valid frame yet)
     runs the staggered equalizer loop; no attribute (paused, reduced motion) leaves the static heights below. */
  .top-bar-island-eq {
    align-items: center;
    display: inline-flex;
    flex: 0 0 auto;
    gap: var(--js-space-0-5);
    height: 0.9rem;
  }

  .top-bar-island-eq i {
    background: var(--js-topbar-island-accent);
    border-radius: var(--js-radius-full);
    flex: 0 0 auto;
    height: 100%;
    transform: scaleY(0.4);
    transform-origin: center;
    width: 2px;
  }

  .top-bar-island-eq i:nth-child(1) { transform: scaleY(0.3); }
  .top-bar-island-eq i:nth-child(2) { transform: scaleY(0.55); }
  .top-bar-island-eq i:nth-child(3) { transform: scaleY(0.8); }
  .top-bar-island-eq i:nth-child(4) { transform: scaleY(0.45); }
  .top-bar-island-eq i:nth-child(5) { transform: scaleY(0.95); }
  .top-bar-island-eq i:nth-child(6) { transform: scaleY(0.6); }
  .top-bar-island-eq i:nth-child(7) { transform: scaleY(0.75); }
  .top-bar-island-eq i:nth-child(8) { transform: scaleY(0.4); }
  .top-bar-island-eq i:nth-child(9) { transform: scaleY(0.25); }

  /* About one and a half feed steps, linear: consecutive frames blend instead of snapping, yet beats keep their height. */
  .top-bar-island-eq[data-waveform='live'] i {
    transition: transform var(--js-duration-waveform-frame) linear;
  }

  .top-bar-island[data-state='playing'] .top-bar-island-eq[data-waveform='fallback'] i {
    animation: top-bar-island-eq var(--js-duration-spin) var(--js-ease-standard) infinite alternate;
  }

  .top-bar-island[data-state='playing'] .top-bar-island-eq[data-waveform='fallback'] i:nth-child(2) { animation-delay: calc(var(--js-duration-spin) / -3); }
  .top-bar-island[data-state='playing'] .top-bar-island-eq[data-waveform='fallback'] i:nth-child(3) { animation-delay: calc(var(--js-duration-spin) / -1.5); }
  .top-bar-island[data-state='playing'] .top-bar-island-eq[data-waveform='fallback'] i:nth-child(4) { animation-delay: calc(var(--js-duration-spin) / -6); }
  .top-bar-island[data-state='playing'] .top-bar-island-eq[data-waveform='fallback'] i:nth-child(5) { animation-delay: calc(var(--js-duration-spin) / -1.2); }
  .top-bar-island[data-state='playing'] .top-bar-island-eq[data-waveform='fallback'] i:nth-child(6) { animation-delay: calc(var(--js-duration-spin) / -2); }
  .top-bar-island[data-state='playing'] .top-bar-island-eq[data-waveform='fallback'] i:nth-child(7) { animation-delay: calc(var(--js-duration-spin) / -4); }
  .top-bar-island[data-state='playing'] .top-bar-island-eq[data-waveform='fallback'] i:nth-child(8) { animation-delay: calc(var(--js-duration-spin) / -1.3); }
  .top-bar-island[data-state='playing'] .top-bar-island-eq[data-waveform='fallback'] i:nth-child(9) { animation-delay: calc(var(--js-duration-spin) / -2.4); }

  .top-bar-island[data-state='paused'] .top-bar-island-eq {
    opacity: 0.5;
  }

  .top-bar-island-alert {
    background: var(--js-status-error);
    border-radius: var(--js-radius-full);
    flex: 0 0 auto;
    height: var(--js-space-1-5);
    width: var(--js-space-1-5);
  }

  .top-bar-island[data-alert='memory'] .top-bar-island-alert {
    background: var(--js-status-warning);
  }

  @keyframes top-bar-island-eq {
    from { transform: scaleY(0.25); }
    to { transform: scaleY(1); }
  }

  /* Hidden, not removed: the box keeps its place so the collision check can tell when the bar has room again. */
  .top-bar-island-capsule[data-crowded] {
    visibility: hidden;
  }

  /* Same breakpoint as the widget groups: on a narrow bar the pin rail and controls need the middle. */
  @media (max-width: 600px) {
    /* The main button is hidden too, not only its wrapper, so its own computed style says it is gone. */
    .top-bar-island-capsule,
    .top-bar-island { display: none; }
  }

  @media (prefers-reduced-motion: reduce) {
    .top-bar-island-capsule,
    .top-bar-island-play,
    .top-bar-island,
    .top-bar-island-eq i,
    .top-bar-island[data-state='playing'] .top-bar-island-eq[data-waveform] i {
      animation: none;
      transition: none;
    }

    .top-bar-island-play:active:not(:disabled) svg {
      transform: none;
    }
  }

  @media (forced-colors: active) {
    .top-bar-island-capsule {
      background: ButtonFace;
      border-color: ButtonText;
      box-shadow: none;
    }

    .top-bar-island-capsule:has(.top-bar-island[data-alert]) {
      border-color: Mark;
      outline: 2px solid Mark;
    }

    .top-bar-island-play,
    .top-bar-island {
      background: transparent;
      color: ButtonText;
    }

    .top-bar-island-play:focus-visible,
    .top-bar-island:focus-visible {
      outline: 2px solid Highlight;
      outline-offset: 1px;
    }

    .top-bar-island-play:disabled {
      color: GrayText;
    }

    .top-bar-island :is(.top-bar-island-dot, .top-bar-island-eq i, .top-bar-island-alert) {
      background: ButtonText;
    }
  }
</style>
