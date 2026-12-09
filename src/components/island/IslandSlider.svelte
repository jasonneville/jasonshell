<script lang="ts">
  import { flushSync } from 'svelte';

  // Horizontal slider of the island Media tab (seek and volume, mockup A2): a 20px hit row around a 4px track that
  // thickens on hover, focus and drag, a fill, a hover fill, a thumb and a tooltip above the track. Presentation and
  // pointer / key plumbing only: the parent owns the value, the tooltip text and what a drag or key commits.
  //  * pointer: primary button only, captured; `onscrub(fraction, 'start' | 'move' | 'end')`, a cancel ends at the last
  //    fraction; hover without a drag reports `onhover(fraction | null)`;
  //  * disabled: no focus stop and no scrub, but `ondisabledpointer(true | false)` lets the parent explain why;
  //  * keys go to `onkey(key)` (true = handled, default prevented); the wheel (non-passive) to `onwheelstep(+1 | -1)`.
  // Every handler flushes synchronously, so the thumb, the tooltip and the wave tint follow the pointer in the same frame.
  interface Props {
    kind: 'seek' | 'volume';
    label: string;
    /** Fill and thumb position, 0..1. */
    value: number;
    valuenow: number;
    valuetext: string;
    disabled?: boolean;
    /** A live stream: the track is drawn dashed and empty. */
    live?: boolean;
    tipText: string;
    /** Tooltip anchor, 0..1 along the track. */
    tipX: number;
    tipVisible: boolean;
    tipTestId: string;
    onscrub?: (fraction: number, phase: 'start' | 'move' | 'end') => void;
    onhover?: (fraction: number | null) => void;
    ondisabledpointer?: (inside: boolean) => void;
    onkey?: (key: string) => boolean;
    onwheelstep?: (direction: 1 | -1) => void;
  }
  let { kind, label, value, valuenow, valuetext, disabled = false, live = false, tipText, tipX, tipVisible, tipTestId, onscrub, onhover, ondisabledpointer, onkey, onwheelstep }: Props = $props();

  let track: HTMLElement | undefined = $state();
  let dragId = $state<number | null>(null);
  let hoverAt = $state(0);
  let lastFraction = 0;

  const unit = (fraction: number) => (Number.isFinite(fraction) ? Math.min(1, Math.max(0, fraction)) : 0);

  function fractionAt(event: PointerEvent): number {
    const rect = track?.getBoundingClientRect();
    if (!rect || !(rect.width > 0)) return 0;
    return unit((event.clientX - rect.left) / rect.width);
  }

  function handlePointerDown(event: PointerEvent) {
    if (event.button !== 0) return;
    if (disabled) {
      ondisabledpointer?.(true);
      return;
    }
    event.preventDefault();
    const node = event.currentTarget as HTMLElement;
    node.focus({ preventScroll: true, focusVisible: false } as FocusOptions);
    try {
      node.setPointerCapture(event.pointerId);
    } catch {
      // A synthetic or already-released pointer cannot be captured; the drag still works while over the slider.
    }
    dragId = event.pointerId;
    lastFraction = fractionAt(event);
    onscrub?.(lastFraction, 'start');
    flushSync();
  }

  function handlePointerMove(event: PointerEvent) {
    if (dragId !== null) {
      if (event.pointerId !== dragId) return;
      lastFraction = fractionAt(event);
      onscrub?.(lastFraction, 'move');
    } else if (disabled) {
      ondisabledpointer?.(true);
    } else {
      hoverAt = fractionAt(event);
      onhover?.(hoverAt);
    }
    flushSync();
  }

  function endDrag(event: PointerEvent, cancelled: boolean) {
    if (dragId === null || event.pointerId !== dragId) return;
    const node = event.currentTarget as HTMLElement;
    try {
      if (node.hasPointerCapture?.(event.pointerId)) node.releasePointerCapture(event.pointerId);
    } catch {
      // Already released.
    }
    dragId = null;
    if (!cancelled) lastFraction = fractionAt(event);
    onscrub?.(lastFraction, 'end');
    flushSync();
  }

  /**
   * The drag ends without a pointerup: capture lost (the window hid, the element re-rendered) or the window blurred.
   * Same as a pointercancel: it ends at the last fraction, so a drag never stays stuck.
   */
  function abortDrag() {
    if (dragId === null) return;
    dragId = null;
    onscrub?.(lastFraction, 'end');
    flushSync();
  }

  function handleLostCapture(event: PointerEvent) {
    if (dragId !== null && event.pointerId === dragId) abortDrag();
  }

  function handleLeave(event: PointerEvent) {
    const related = event.relatedTarget as Node | null;
    if (dragId !== null || (related && (event.currentTarget as HTMLElement).contains(related))) return;
    if (disabled) ondisabledpointer?.(false);
    else onhover?.(null);
    flushSync();
  }

  function handleKeydown(event: KeyboardEvent) {
    if (disabled || event.altKey || event.ctrlKey || event.metaKey) return;
    if (!onkey?.(event.key)) return;
    event.preventDefault();
    flushSync();
  }

  /** The wheel listener must be non-passive to keep the page (and the carousel's wheel) from also scrolling. */
  function wheel(node: HTMLElement) {
    const listener = (event: WheelEvent) => {
      if (!onwheelstep || disabled || event.deltaY === 0) return;
      event.preventDefault();
      event.stopPropagation();
      onwheelstep(event.deltaY < 0 ? 1 : -1);
      flushSync();
    };
    node.addEventListener('wheel', listener, { passive: false });
    return () => node.removeEventListener('wheel', listener);
  }
</script>

<svelte:window onblur={abortDrag} />

<div
  class={['island-slider', dragId !== null && 'is-drag', tipVisible && 'show-tip', live && 'is-live']}
  data-kind={kind}
  role="slider"
  tabindex={disabled ? -1 : 0}
  aria-label={label}
  aria-valuemin={0}
  aria-valuemax={100}
  aria-valuenow={valuenow}
  aria-valuetext={valuetext}
  aria-disabled={disabled ? 'true' : undefined}
  style:--val={unit(value)}
  style:--hov={hoverAt}
  style:--tipx={unit(tipX)}
  onpointerdown={handlePointerDown}
  onpointermove={handlePointerMove}
  onpointerup={(event) => endDrag(event, false)}
  onpointercancel={(event) => endDrag(event, true)}
  onlostpointercapture={handleLostCapture}
  onpointerout={handleLeave}
  onpointerleave={handleLeave}
  onkeydown={handleKeydown}
  {@attach wheel}
>
  <div class="island-slider-track" bind:this={track}>
    <div class="island-slider-hover"></div>
    <div class="island-slider-fill"></div>
    <div class="island-slider-thumb"></div>
  </div>
  <div class="island-slider-tip" data-testid={tipTestId} aria-hidden="true" data-visible={tipVisible ? 'true' : 'false'}>{tipText}</div>
</div>

<style>
  .island-slider {
    align-items: center;
    cursor: pointer;
    display: flex;
    height: 20px;
    outline: none;
    position: relative;
    touch-action: none;
  }

  /* White-family roles over the duotone (fg-strong is white there); color-mix keeps the mockup's alphas. */
  .island-slider-track {
    background: color-mix(in srgb, var(--js-fg-strong) 20%, transparent);
    border-radius: var(--js-radius-full);
    height: 4px;
    position: relative;
    width: 100%;
  }

  .island-slider-fill,
  .island-slider-hover {
    border-radius: inherit;
    inset: 0 auto 0 0;
    position: absolute;
  }

  .island-slider-fill {
    background: var(--js-fg-strong);
    width: calc(var(--val) * 100%);
  }

  .island-slider-hover {
    background: color-mix(in srgb, var(--js-fg-strong) 22%, transparent);
    opacity: 0;
    width: calc(var(--hov) * 100%);
  }

  .island-slider-thumb {
    background: var(--js-fg-strong);
    border-radius: var(--js-radius-full);
    box-shadow: 0 1px 4px rgb(0 0 0 / 0.5);
    height: 12px;
    left: calc(var(--val) * 100%);
    margin: -6px 0 0 -6px;
    position: absolute;
    top: 50%;
    transform: scale(0);
    width: 12px;
  }

  .island-slider:is(:hover, :focus-visible, .is-drag) .island-slider-track {
    height: 6px;
  }

  .island-slider:is(:hover, :focus-visible) .island-slider-thumb {
    transform: scale(1);
  }

  .island-slider.is-drag .island-slider-thumb {
    box-shadow: 0 0 0 6px color-mix(in srgb, var(--js-fg-strong) 16%, transparent), 0 1px 4px rgb(0 0 0 / 0.5);
    transform: scale(1.25);
  }

  .island-slider:hover:not(.is-drag) .island-slider-hover {
    opacity: 1;
  }

  .island-slider[data-kind='seek']:not([aria-disabled='true']):is(:hover, .is-drag) .island-slider-fill {
    background: var(--island-wave, var(--js-color-accent));
  }

  .island-slider:focus-visible .island-slider-track {
    outline: 2px solid var(--js-stroke-focus);
    outline-offset: 4px;
  }

  /* The tooltip: a small dark chip above the track (also over a light theme, so its colours are fixed). */
  .island-slider-tip {
    background: rgb(16 18 26 / 0.94);
    border: 1px solid rgb(255 255 255 / 0.14);
    border-radius: var(--js-radius-sm);
    bottom: calc(100% + 4px);
    color: #fff;
    font: var(--js-type-caption);
    font-variant-numeric: tabular-nums;
    left: calc(var(--tipx) * 100%);
    opacity: 0;
    padding: 2px 7px;
    pointer-events: none;
    position: absolute;
    transform: translateX(-50%) translateY(4px);
    white-space: nowrap;
    z-index: 5;
  }

  .island-slider.show-tip .island-slider-tip {
    opacity: 1;
    transform: translateX(-50%) translateY(0);
  }

  .island-slider.is-drag .island-slider-tip {
    font-weight: var(--js-weight-semibold);
  }

  @media (prefers-reduced-motion: no-preference) {
    .island-slider-track {
      transition: height var(--js-duration-fast) ease;
    }

    .island-slider-hover {
      transition: opacity var(--js-duration-fast);
    }

    .island-slider-thumb {
      transition: transform var(--js-duration-fast) ease;
    }

    .island-slider-tip {
      transition: opacity var(--js-duration-fast), transform var(--js-duration-fast);
    }
  }

  .island-slider[aria-disabled='true'] {
    cursor: not-allowed;
  }

  .island-slider[aria-disabled='true'] :is(.island-slider-thumb, .island-slider-hover) {
    display: none;
  }

  .island-slider[aria-disabled='true']:hover .island-slider-track {
    height: 4px;
  }

  .island-slider[aria-disabled='true'] .island-slider-fill {
    background: color-mix(in srgb, var(--js-fg-strong) 60%, transparent);
  }

  /* A live stream has no timeline: an empty dashed track. */
  .island-slider.is-live .island-slider-track {
    background: transparent;
  }

  .island-slider.is-live .island-slider-fill {
    background: transparent;
    border: 1px dashed color-mix(in srgb, var(--js-fg-strong) 34%, transparent);
    width: 100%;
  }

  @media (forced-colors: active) {
    .island-slider-track {
      background: GrayText;
      forced-color-adjust: none;
    }

    .island-slider-fill,
    .island-slider-thumb,
    .island-slider[data-kind='seek']:not([aria-disabled='true']):is(:hover, .is-drag) .island-slider-fill {
      background: Highlight;
    }

    .island-slider-tip {
      background: Canvas;
      border-color: CanvasText;
      color: CanvasText;
    }
  }
</style>
