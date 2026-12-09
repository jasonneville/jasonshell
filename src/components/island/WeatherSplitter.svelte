<script lang="ts">
  import { SPLIT_PAGE_STEP, SPLIT_STEP, type SplitBounds } from './radarSplit';

  // Horizontal splitter (WAI-ARIA window splitter) between the 24 hour graph (above: the primary pane) and the radar card
  // (below, at the bottom of the column). Its value is the graph's share of the room the two split, in percent. Dragging
  // down or ArrowDown (16 px; Shift, Page Down 64 px) grows the graph and shrinks the radar; up / ArrowUp / Page Up the
  // reverse. Home = the value minimum (smallest graph, largest radar), End = the maximum (largest graph, smallest radar).
  // A double-click returns to the default split.
  interface Props {
    /** The graph's drawn height, px. */
    graph: number;
    /** The px the radar and the graph share (0 until measured). */
    room: number;
    bounds: SplitBounds;
    /** Ids of the graph and the radar slot (aria-controls). */
    controls: string;
    onresize: (graph: number) => void;
    /** A drag ended (the choice is final; the owner may persist it now). */
    oncommit?: () => void;
    onreset: () => void;
  }
  let { graph, room, bounds, controls, onresize, oncommit, onreset }: Props = $props();

  let drag = $state<{ id: number; y: number; graph: number; unscale: number } | null>(null);

  const percent = (graphPx: number) => (room > 0 ? Math.round((graphPx / room) * 100) : undefined);
  const valueNow = $derived(percent(graph));
  const valueMin = $derived(percent(bounds.min));
  const valueMax = $derived(percent(bounds.max));
  const valueText = $derived(valueNow === undefined ? undefined : `Graph ${valueNow}%, radar ${100 - valueNow}%`);

  function pointerdown(event: PointerEvent) {
    if (event.button !== 0) return;
    const handle = event.currentTarget as HTMLElement;
    // Rects are in transformed px while the panel springs in; offsetHeight is not, so the ratio undoes the scale.
    const box = handle.getBoundingClientRect();
    const unscale = box.height > 0 ? handle.offsetHeight / box.height : 1;
    handle.setPointerCapture?.(event.pointerId);
    drag = { id: event.pointerId, y: event.clientY, graph, unscale };
    event.preventDefault();
  }

  function pointermove(event: PointerEvent) {
    if (!drag || event.pointerId !== drag.id) return;
    // The graph sits above: dragging down grows it, and the radar below shrinks by the same amount.
    onresize(Math.round(drag.graph + (event.clientY - drag.y) * drag.unscale));
  }

  function end(event: PointerEvent) {
    if (!drag || event.pointerId !== drag.id) return;
    drag = null;
    oncommit?.();
  }

  function keydown(event: KeyboardEvent) {
    if (event.altKey || event.ctrlKey || event.metaKey) return;
    const step = event.shiftKey ? SPLIT_PAGE_STEP : SPLIT_STEP;
    let next: number | null = null;
    if (event.key === 'ArrowDown') next = graph + step;
    else if (event.key === 'ArrowUp') next = graph - step;
    else if (event.key === 'PageDown') next = graph + SPLIT_PAGE_STEP;
    else if (event.key === 'PageUp') next = graph - SPLIT_PAGE_STEP;
    else if (event.key === 'Home') next = bounds.min;
    else if (event.key === 'End') next = bounds.max;
    if (next === null) return;
    event.preventDefault();
    event.stopPropagation();
    onresize(next);
  }
</script>

<!-- A focusable separator is an interactive widget (WAI-ARIA window splitter); Svelte does not know that role. -->
<!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
<div
  class={['weather-splitter', drag && 'is-dragging']}
  data-testid="weather-radar-splitter"
  data-no-drag
  role="separator"
  aria-orientation="horizontal"
  aria-label="Resize radar and graph"
  aria-controls={controls}
  aria-valuenow={valueNow}
  aria-valuemin={valueMin}
  aria-valuemax={valueMax}
  aria-valuetext={valueText}
  title="Drag to resize the graph and the radar. Double-click to reset."
  tabindex="0"
  onpointerdown={pointerdown}
  onpointermove={pointermove}
  onpointerup={end}
  onpointercancel={end}
  onlostpointercapture={end}
  ondblclick={onreset}
  onkeydown={keydown}
>
  <span class="weather-splitter-grip" aria-hidden="true"></span>
</div>

<style>
  /* A 16 px hit band whose negative margins cancel the column gap around it, so the radar and the graph keep the
     spacing they had without the splitter; the visible grip is a short pill in the movable-panel rail colour. */
  .weather-splitter {
    align-items: center;
    border-radius: var(--js-radius-sm);
    cursor: row-resize;
    display: flex;
    flex: 0 0 auto;
    height: 16px;
    justify-content: center;
    margin-block: -10px;
    position: relative;
    touch-action: none;
    user-select: none;
    z-index: 1;
  }

  .weather-splitter-grip {
    background: var(--js-color-text-muted);
    border-radius: var(--js-radius-full);
    height: 3px;
    opacity: 0.45;
    width: 36px;
  }

  .weather-splitter:hover .weather-splitter-grip,
  .weather-splitter.is-dragging .weather-splitter-grip,
  .weather-splitter:focus-visible .weather-splitter-grip {
    opacity: 1;
    width: 48px;
  }

  .weather-splitter:focus-visible {
    outline: 2px solid var(--js-stroke-focus);
    outline-offset: -2px;
  }

  @media (prefers-reduced-motion: no-preference) {
    .weather-splitter-grip {
      transition: opacity var(--js-duration-fast) linear, width var(--js-duration-fast) linear;
    }
  }

  @media (forced-colors: active) {
    .weather-splitter-grip {
      background: CanvasText;
      forced-color-adjust: none;
      opacity: 1;
    }
  }
</style>
