<script lang="ts">
  import { flushSync, untrack } from 'svelte';
  import { MIN_BAR_SCALE } from '../../features/island/waveform';
  import {
    OPTIMISTIC_HOLD_MS, POSITION_TICK_MS, TIP_FLASH_MS, formatClock, playheadAt, seekKeyTarget, waveTint
  } from '../../features/island/mediaTimeline';
  import type { MediaSession } from '../../features/top-bar/media';
  import IslandSlider from './IslandSlider.svelte';

  // A2 "Scrub Preview" seek block of the Media tab: the ambient wave (48 bars of loudness history, 170px tall, rising
  // from the seek bar so the bar is its baseline), the seek slider and the times under its ends. Bars left of the
  // playhead read as played; hovering or dragging paints the bars between the playhead and the target white (forward,
  // "preview") or pale (back). Seeking commits once, on release or per key; the elapsed label previews the drag. A
  // committed seek is held locally until the feed catches up (or OPTIMISTIC_HOLD_MS), so the bar never snaps back.
  // Live streams (`isLive`) show a LIVE badge and a dashed, disabled track. A source without a timeline that is not live
  // gets a plain disabled track and no times; apps that cannot seek explain why on hover or press.
  interface Props {
    session: MediaSession;
    history: number[];
    waveform: 'static' | 'idle' | 'live';
    accent: string | undefined;
    onseek?: (positionMs: number) => void;
    /** A seek drag started (true) or ended (false): the surface holds the wave still meanwhile. */
    onscrubchange?: (active: boolean) => void;
  }
  let { session, history, waveform, accent, onseek, onscrubchange }: Props = $props();

  const CAUGHT_UP_MS = 1_000;

  let now = $state(Date.now());
  /** A committed seek the feed has not confirmed yet: the target and when it was sent. */
  let pending = $state<{ target: number; at: number } | null>(null);
  /** Drag target (ms) while the seek bar is dragged. */
  let drag = $state<number | null>(null);
  /** Hover position along the bar (0..1) while the pointer is over it without a drag. */
  let hover = $state<number | null>(null);
  let tip = $state({ text: '', x: 0, visible: false });
  let remaining = $state(false);
  let flashTimer: ReturnType<typeof setTimeout> | undefined;

  const playing = $derived(session.status === 'playing');
  const duration = $derived(session.durationMs !== null && session.durationMs > 0 ? session.durationMs : null);
  /** A live stream (the parser sets `isLive` only together with a missing duration). */
  const live = $derived(session.isLive);
  const canSeek = $derived(session.canSeek && duration !== null);
  const feedHead = $derived(playheadAt(session, now));
  const pendingHead = $derived(
    pending && duration !== null ? Math.min(duration, pending.target + (playing ? Math.max(0, now - pending.at) : 0)) : null
  );
  const caughtUp = $derived(pendingHead !== null && feedHead !== null && Math.abs(feedHead - pendingHead) < CAUGHT_UP_MS);
  /** The playhead (ms): the held seek until the feed confirms it, else the extrapolated feed. */
  const position = $derived((caughtUp ? null : pendingHead) ?? feedHead ?? 0);
  const shown = $derived(drag ?? position);
  const fraction = $derived(duration === null ? 0 : shown / duration);
  /** Without a timeline (live or not) every bar reads as played: there is no position to split the wave at. */
  const playhead = $derived(duration === null ? 1 : position / duration);
  const target = $derived(canSeek && duration !== null ? (drag !== null ? drag / duration : hover) : null);
  const tints = $derived(history.map((_, index) => waveTint(index, history.length, playhead, target)));
  const valuetext = $derived(
    live ? 'Live stream, seeking unavailable' : duration === null ? 'Seeking unavailable' : `${formatClock(shown)} of ${formatClock(duration)}${canSeek ? '' : ', seeking not supported'}`
  );
  const totalText = $derived(duration === null ? '' : remaining ? `-${formatClock(duration - shown)}` : formatClock(duration));
  const totalLabel = $derived(
    duration === null ? '' : remaining ? `Remaining ${formatClock(duration - shown)}, show duration` : `Duration ${formatClock(duration)}, show remaining`
  );

  // The elapsed label ticks while playing (and while a held seek waits for the feed); paused, nothing runs.
  $effect(() => {
    if (!((playing && duration !== null) || pending)) return;
    const timer = setInterval(() => {
      now = Date.now();
      if (pending && (caughtUp || now - pending.at >= OPTIMISTIC_HOLD_MS)) pending = null;
      flushSync();
    }, POSITION_TICK_MS);
    return () => clearInterval(timer);
  });

  $effect(() => () => clearTimeout(flashTimer));

  const barScale = (level: number) => {
    const clamped = Number.isFinite(level) ? Math.min(1, Math.max(0, level)) : 0;
    return `scaleY(${Math.max(clamped, MIN_BAR_SCALE).toFixed(3)})`;
  };

  function showTip(text: string, x: number) {
    clearTimeout(flashTimer);
    tip = { text, x, visible: true };
  }

  function hideTip() {
    clearTimeout(flashTimer);
    tip.visible = false;
  }

  function flashTip(text: string, x: number) {
    showTip(text, x);
    flashTimer = setTimeout(() => {
      tip.visible = false;
      flushSync();
    }, TIP_FLASH_MS);
  }

  function commit(positionMs: number) {
    if (duration === null) return;
    const value = Math.round(Math.min(duration, Math.max(0, positionMs)));
    now = Date.now();
    pending = { target: value, at: now };
    onseek?.(value);
  }

  /** Ends a drag without committing: the slider and the surface's wave hold are released. */
  function endScrub() {
    const active = drag !== null;
    drag = null;
    hover = null;
    hideTip();
    if (active) onscrubchange?.(false);
  }

  function scrub(at: number, phase: 'start' | 'move' | 'end') {
    // An end always releases the drag (the source may have lost seeking mid-drag); only a seekable source commits.
    if (phase === 'end') {
      const wasDragging = drag !== null;
      endScrub();
      if (wasDragging && canSeek && duration !== null) commit(at * duration);
      return;
    }
    if (!canSeek || duration === null) return;
    if (phase === 'start') onscrubchange?.(true);
    drag = at * duration;
    showTip(formatClock(drag), at);
  }

  function hoverAt(at: number | null) {
    if (drag !== null || !canSeek || duration === null) return;
    hover = at;
    if (at === null) hideTip();
    else showTip(formatClock(at * duration), at);
  }

  function explainDisabled(inside: boolean) {
    if (live) return;
    if (inside) showTip(`${session.appName} does not support seeking`, duration === null ? 0.5 : playhead);
    else hideTip();
  }

  // The source stopped supporting seeks (or lost its timeline): cancel an active drag and drop the held seek.
  $effect(() => {
    if (canSeek) return;
    untrack(() => {
      if (drag !== null) endScrub();
      pending = null;
    });
  });

  function key(name: string): boolean {
    if (!canSeek || duration === null) return false;
    const next = seekKeyTarget(name, position, duration);
    if (next === null) return false;
    commit(next);
    flashTip(formatClock(next), next / duration);
    return true;
  }

  function toggleRemaining() {
    remaining = !remaining;
    flushSync();
  }

  // A drag in progress when the tab goes away still releases the surface's wave hold.
  $effect(() => () => {
    if (drag !== null) onscrubchange?.(false);
  });
</script>

<div class="island-seekrow" style:--island-wave={accent}>
  <div class="island-wave-anchor">
    <div class="island-waveform" data-testid="island-waveform" aria-hidden="true" data-state={playing ? 'playing' : 'paused'} data-waveform={waveform}>
      {#each history as level, index}<i data-tint={tints[index]} style:transform={barScale(level)}></i>{/each}
    </div>
    <IslandSlider
      kind="seek"
      label="Seek"
      value={fraction}
      valuenow={Math.round(fraction * 100)}
      {valuetext}
      disabled={!canSeek}
      {live}
      tipText={tip.text}
      tipX={tip.x}
      tipVisible={tip.visible}
      tipTestId="island-seek-tip"
      onscrub={scrub}
      onhover={hoverAt}
      ondisabledpointer={explainDisabled}
      onkey={key}
    />
  </div>
  <div class="island-times">
    {#if live}
      <span class="island-live-badge">LIVE</span>
    {:else if duration !== null}
      <span class="island-time" data-testid="island-elapsed">{formatClock(shown)}</span>
      <button class="island-time island-time-toggle" type="button" aria-label={totalLabel} onclick={toggleRemaining}>{totalText}</button>
    {/if}
  </div>
</div>

<style>
  .island-seekrow {
    display: grid;
    justify-self: stretch;
    min-width: 0;
    position: relative;
  }

  .island-wave-anchor {
    position: relative;
  }

  /* The ambient wave: behind the hero (z-index -1 inside its isolated stack), its foot on the middle of the seek row so
     the bar is the baseline. Bars grow from the bottom. It spans the whole panel (the `island` size container) at every
     size, centred on the column, while the seek bar and the rest stay in the capped column. */
  .island-waveform {
    align-items: flex-end;
    bottom: 50%;
    color: var(--island-wave, var(--js-color-accent));
    display: flex;
    gap: 2px;
    height: 170px;
    left: 50%;
    opacity: 0.28;
    transform: translateX(-50%);
    width: 100cqw;
    pointer-events: none;
    position: absolute;
    z-index: -1;
  }

  .island-waveform i {
    background: currentColor;
    border-radius: var(--js-radius-full) var(--js-radius-full) 0 0;
    flex: 1 1 0;
    height: 100%;
    min-width: 1px;
    opacity: 0.42;
    transform: scaleY(0.16);
    transform-origin: 50% 100%;
  }

  @media (prefers-reduced-motion: no-preference) {
    .island-waveform {
      transition: opacity var(--js-duration-slow) linear;
    }

    .island-waveform i {
      transition:
        transform var(--js-duration-waveform-frame) linear,
        opacity var(--js-duration-fast),
        background var(--js-duration-fast);
    }
  }

  .island-waveform i[data-tint='played'] {
    opacity: 1;
  }

  .island-waveform i[data-tint='preview'] {
    background: var(--js-fg-strong);
    opacity: 0.95;
  }

  .island-waveform i[data-tint='back'] {
    background: var(--js-fg-strong);
    opacity: 0.7;
  }

  /* Paused ("settle"): the bars sink toward a low tide line (the surface drives it) and the wave dims a quarter. */
  .island-waveform[data-state='paused'] {
    opacity: calc(0.28 * 0.75);
  }

  .island-times {
    align-items: center;
    display: flex;
    justify-content: space-between;
    margin-top: -2px;
  }

  .island-time {
    color: var(--js-fg-subtle);
    font: var(--js-type-caption);
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }

  .island-time-toggle {
    background: transparent;
    border: 0;
    border-radius: var(--js-radius-sm);
    cursor: pointer;
    padding: 0 3px;
  }

  .island-time-toggle:hover {
    background: var(--js-fill-hover);
    color: var(--js-fg-strong);
  }

  .island-time-toggle:focus-visible {
    outline: 2px solid var(--js-stroke-focus);
    outline-offset: 2px;
  }

  .island-live-badge {
    align-items: center;
    color: var(--js-fg-strong);
    display: inline-flex;
    font: var(--js-type-caption);
    font-weight: var(--js-weight-semibold);
    gap: 5px;
    letter-spacing: 0.06em;
    margin-left: auto;
    white-space: nowrap;
  }

  .island-live-badge::before {
    background: #ff6b6b;
    border-radius: var(--js-radius-full);
    box-shadow: 0 0 0 3px rgb(255 107 107 / 0.22);
    content: '';
    height: 6px;
    width: 6px;
  }

  @media (forced-colors: none) {
    :global(.island-panel.has-backdrop) :is(.island-time, .island-live-badge) {
      text-shadow: 0 1px 2px rgb(0 0 0 / 0.45);
    }
  }

  @media (forced-colors: active) {
    .island-waveform i {
      background: CanvasText;
      forced-color-adjust: none;
    }

    .island-waveform i:is([data-tint='preview'], [data-tint='back']) {
      background: Highlight;
    }

    .island-live-badge::before {
      background: Mark;
      forced-color-adjust: none;
    }
  }
</style>
