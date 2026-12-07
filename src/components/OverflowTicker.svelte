<script lang="ts">
  import { untrack } from 'svelte';

  let { text }: { text: string } = $props();
  let viewport: HTMLSpanElement;
  let content: HTMLSpanElement;

  const ENGAGEMENT_DELAY_MS = 600;
  const TRAVEL_PIXELS_PER_SECOND = 40;
  const END_HOLD_MS = 2000;
  const ORIGIN_HOLD_MS = 3000;
  const PREVIEW_CONNECTED_CLASS = 'task-button-preview-connected';

  // Plain (non-reactive) engagement state: it only drives the Web Animations API, never the template.
  let hovered = false;
  let focused = false;
  let engaged = false;
  let host: HTMLButtonElement | null = null;
  let observer: ResizeObserver | null = null;
  let classObserver: MutationObserver | null = null;
  let motionPreference: MediaQueryList | null = null;
  let animation: Animation | null = null;
  let revealTimer: ReturnType<typeof setTimeout> | undefined;
  let animatedOverflow = 0;

  function reset() {
    clearTimeout(revealTimer);
    revealTimer = undefined;
    animation?.cancel();
    animation = null;
    animatedOverflow = 0;
    viewport.classList.remove('moving');
  }

  function update() {
    // The tile's hover preview is connected: it already carries the full title, so the title must not scroll under it.
    if (host?.classList.contains(PREVIEW_CONNECTED_CLASS) || (!hovered && !focused) || motionPreference?.matches) {
      reset();
      return;
    }

    // Keep fractional intrinsic width stable across inline/inline-block.
    // scrollWidth rounds up and would restart motion after the display change.
    const titleWidth = content.getBoundingClientRect().width;
    const overflow = Math.max(0, titleWidth - viewport.clientWidth);
    if (overflow <= 0) {
      reset();
      return;
    }
    if (animation && animatedOverflow === overflow) return;
    reset();

    const travelMs = overflow / TRAVEL_PIXELS_PER_SECOND * 1000;
    const duration = travelMs * 2 + END_HOLD_MS + ORIGIN_HOLD_MS;
    const origin = 'translateX(0px)';
    const end = `translateX(-${overflow}px)`;
    animatedOverflow = overflow;
    animation = content.animate([
      { transform: origin, offset: 0 },
      { transform: end, offset: travelMs / duration },
      { transform: end, offset: (travelMs + END_HOLD_MS) / duration },
      { transform: origin, offset: (travelMs * 2 + END_HOLD_MS) / duration },
      { transform: origin, offset: 1 }
    ], { delay: ENGAGEMENT_DELAY_MS, duration, iterations: Infinity, easing: 'linear' });
    // Preserve genuine ellipsis during the initial delay, then expose only
    // the moving text inside the same fixed-width clipping viewport.
    revealTimer = setTimeout(() => {
      viewport.classList.add('moving');
      revealTimer = undefined;
    }, ENGAGEMENT_DELAY_MS);
  }

  /** First hover or focus: create the observers once; they are reused for every later text change. */
  function engage() {
    if (engaged) return;
    engaged = true;
    motionPreference = window.matchMedia('(prefers-reduced-motion: reduce)');
    motionPreference.addEventListener('change', update);
    observer = new ResizeObserver(update);
    observer.observe(viewport);
    observer.observe(content);
    if (host && typeof MutationObserver !== 'undefined') {
      classObserver = new MutationObserver(update);
      classObserver.observe(host, { attributes: true, attributeFilter: ['class'] });
    }
  }

  $effect(() => {
    const button = viewport.closest('button');
    if (!button) return;
    host = button;

    const enter = () => { hovered = true; engage(); update(); };
    const leave = () => { hovered = false; update(); };
    const focus = () => { focused = true; engage(); update(); };
    const blur = () => { focused = false; update(); };

    hovered = button.matches(':hover');
    focused = document.activeElement === button;
    if (hovered || focused) {
      engage();
      update();
    }

    button.addEventListener('mouseenter', enter);
    button.addEventListener('mouseleave', leave);
    button.addEventListener('focus', focus);
    button.addEventListener('blur', blur);

    return () => {
      reset();
      observer?.disconnect();
      observer = null;
      classObserver?.disconnect();
      classObserver = null;
      host = null;
      motionPreference?.removeEventListener('change', update);
      motionPreference = null;
      engaged = false;
      hovered = false;
      focused = false;
      button.removeEventListener('mouseenter', enter);
      button.removeEventListener('mouseleave', leave);
      button.removeEventListener('focus', focus);
      button.removeEventListener('blur', blur);
    };
  });

  // A retitle re-measures through the existing observers.
  $effect(() => {
    text;
    untrack(() => {
      if (!engaged) return;
      reset();
      update();
    });
  });
</script>

<span class="overflow-ticker" bind:this={viewport}><span class="overflow-ticker-text" bind:this={content}>{text}</span></span>

<style>
  .overflow-ticker {
    display: block;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .overflow-ticker-text { display: inline; }
  .overflow-ticker:global(.moving) { text-overflow: clip; }
  :global(.moving) .overflow-ticker-text {
    display: inline-block;
    width: max-content;
  }
</style>
