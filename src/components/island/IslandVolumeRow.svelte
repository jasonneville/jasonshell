<script lang="ts">
  import { flushSync } from 'svelte';
  import type { MediaVolume } from '../../ipc/bindings';
  import { TIP_FLASH_MS, VOLUME_HOLD_MS, VOLUME_STEP, clampPercent, volumeGlyph, volumeKeyTarget } from '../../features/island/mediaTimeline';
  import { IconButton } from '../../ui';
  import IslandSlider from './IslandSlider.svelte';

  // Volume row of the Media tab (mockup A2): a mute button and the source app's mixer slider, nothing else. The level is
  // shown only by the slider itself and by its tooltip while it is used (drag, keys, wheel). A drag applies live; keys
  // step 5 (Page Up / Down 10, Home / End); the wheel steps 5. Set values are held locally for VOLUME_HOLD_MS (and
  // for the whole drag) so the feed's confirmation never snaps the thumb back. Setting a level also unmutes (the backend
  // does the same).
  interface Props {
    volume: MediaVolume;
    onvolume?: (percent: number) => void;
    onmute?: (muted: boolean) => void;
  }
  let { volume, onvolume, onmute }: Props = $props();

  // Material "volume_off / volume_mute / volume_down / volume_up" (24-unit grid), chosen by the effective level.
  const GLYPHS = {
    off: 'M16.5 12c0-1.77-1.02-3.29-2.5-4.03v2.21l2.45 2.45c.03-.2.05-.41.05-.63zm2.5 0c0 .94-.2 1.82-.54 2.64l1.51 1.51C20.63 14.91 21 13.5 21 12c0-4.28-2.99-7.86-7-8.77v2.06c2.89.86 5 3.54 5 6.71zM4.27 3L3 4.27 7.73 9H3v6h4l5 5v-6.73l4.25 4.25c-.67.52-1.42.93-2.25 1.18v2.06c1.38-.31 2.63-.95 3.69-1.81L19.73 21 21 19.73l-9-9L4.27 3zM12 4L9.91 6.09 12 8.18V4z',
    zero: 'M7 9v6h4l5 5V4l-5 5H7z',
    low: 'M18.5 12c0-1.77-1.02-3.29-2.5-4.03v8.05c1.48-.73 2.5-2.25 2.5-4.02zM5 9v6h4l5 5V4L9 9H5z',
    high: 'M3 9v6h4l5 5V4L7 9H3zm13.5 3c0-1.77-1.02-3.29-2.5-4.03v8.05c1.48-.73 2.5-2.25 2.5-4.02zM14 3.23v2.06c2.89.86 5 3.54 5 6.71s-2.11 5.85-5 6.71v2.06c4.01-.91 7-4.49 7-8.77s-2.99-7.86-7-8.77z'
  } as const;

  let local = $state<{ percent: number; muted: boolean } | null>(null);
  let dragging = $state(false);
  let tipVisible = $state(false);
  let lastSent: number | null = null;
  let holdTimer: ReturnType<typeof setTimeout> | undefined;
  let flashTimer: ReturnType<typeof setTimeout> | undefined;

  const shown = $derived(local ?? volume);
  const effective = $derived(shown.muted ? 0 : shown.percent);
  const valuetext = $derived(shown.muted ? `Muted (${shown.percent}%)` : `${effective}%`);

  $effect(() => () => {
    clearTimeout(holdTimer);
    clearTimeout(flashTimer);
  });

  function hold(next: { percent: number; muted: boolean }) {
    local = next;
    clearTimeout(holdTimer);
    holdTimer = setTimeout(() => {
      if (dragging) return;
      local = null;
      flushSync();
    }, VOLUME_HOLD_MS);
  }

  function apply(percent: number) {
    const value = clampPercent(percent);
    hold({ percent: value, muted: false });
    if (dragging && value === lastSent) return;
    lastSent = value;
    onvolume?.(value);
  }

  function flash() {
    clearTimeout(flashTimer);
    tipVisible = true;
    flashTimer = setTimeout(() => {
      tipVisible = false;
      flushSync();
    }, TIP_FLASH_MS);
  }

  function scrub(at: number, phase: 'start' | 'move' | 'end') {
    if (phase === 'start') {
      dragging = true;
      lastSent = null;
      clearTimeout(flashTimer);
    }
    apply(at * 100);
    if (phase === 'end') {
      dragging = false;
      tipVisible = false;
      if (local) hold(local);
    } else {
      tipVisible = true;
    }
  }

  function key(name: string): boolean {
    const next = volumeKeyTarget(name, effective);
    if (next === null) return false;
    apply(next);
    flash();
    return true;
  }

  function wheel(direction: 1 | -1) {
    apply(effective + direction * VOLUME_STEP);
    flash();
  }

  function toggleMute() {
    const muted = !shown.muted;
    hold({ percent: shown.percent, muted });
    onmute?.(muted);
    flushSync();
  }
</script>

<div class="island-volume-row">
  <IconButton
    class="island-volume-mute"
    size="md"
    label={shown.muted ? 'Unmute' : 'Mute'}
    tooltip=""
    aria-pressed={shown.muted}
    onclick={toggleMute}
  >
    <svg class="island-volume-glyph" viewBox="0 0 24 24" aria-hidden="true" focusable="false"><path d={GLYPHS[volumeGlyph(effective)]} /></svg>
  </IconButton>
  <IslandSlider
    kind="volume"
    label="Volume"
    value={effective / 100}
    valuenow={effective}
    {valuetext}
    tipText={`${effective}%`}
    tipX={effective / 100}
    {tipVisible}
    tipTestId="island-volume-tip"
    onscrub={scrub}
    onkey={key}
    onwheelstep={wheel}
  />
</div>

<style>
  .island-volume-row {
    align-items: center;
    display: grid;
    gap: var(--js-space-1-5);
    grid-template-columns: 28px minmax(0, 1fr);
    justify-self: stretch;
    padding-inline: 18px;
  }

  .island-volume-row :global(.island-volume-mute) {
    border-radius: var(--js-radius-full);
    height: 28px;
    min-height: 28px;
    min-width: 28px;
    width: 28px;
  }

  .island-volume-row :global(.island-volume-mute[aria-pressed='true']) {
    color: #ffb3bd;
  }

  .island-volume-glyph {
    display: block;
    fill: currentColor;
    height: 18px;
    width: 18px;
  }

  @media (forced-colors: active) {
    .island-volume-row :global(.island-volume-mute[aria-pressed='true']) {
      color: Mark;
    }
  }
</style>
