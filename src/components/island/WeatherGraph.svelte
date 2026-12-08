<script lang="ts">
  import type { Units } from '../../features/island/weatherModel';
  import {
    metricDomain, metricInfo, metricRead, metricSeries, metricSummary, windGustSeries, type MetricHour, type MetricId
  } from '../../features/island/weatherMetrics';
  import { areaPath, bandPath, chartGeometry, segments, smoothPath } from './weatherChart';
  import { dayLabel, hourLabel } from './weatherView';

  // The interactive 24 hour graph of the Weather tab (V3 mockup chart()): night bands, a midnight divider when there is
  // room, threshold rules, the metric's marks, sparse value labels and an hour axis, drawn at the measured box (viewBox =
  // width x height, so one unit is one CSS px). A readout line above names the hour under the cursor. The chart area is
  // one tab stop: Left / Right read each hour (Shift 3), Home / End jump, Escape clears; hovering previews an hour.
  interface Props {
    /** Id of the block the metric tabs control. */
    id: string;
    hours: readonly MetricHour[];
    metric: MetricId;
    units: Units;
    width: number;
    height: number;
    axisEvery: number;
    tickEvery: number;
    /** The keyboard cursor (hour index), kept by the panel so a re-layout or a metric change keeps the chosen hour. */
    cursor?: number | null;
  }
  let { id, hours, metric, units, width, height, axisEvery, tickEvery, cursor = $bindable(null) }: Props = $props();

  let hover = $state<number | null>(null);
  let live = $state('');
  let svg: SVGSVGElement | undefined = $state();
  let area: HTMLElement | undefined = $state();
  /** The pointer entered the chart: follow it across the window while it stays level with the chart. */
  let tracking = $state(false);

  const info = $derived(metricInfo(metric));
  const values = $derived(metricSeries(metric, hours, units));
  const domain = $derived(metricDomain(metric, hours, units));
  const g = $derived(chartGeometry({ w: width, h: height, values, domain, kind: info.kind }));
  const n = $derived(hours.length);
  const last = $derived(Math.max(0, n - 1));
  const summary = $derived(metricSummary(metric, hours, units));
  const label = $derived(`${info.label}, next 24 hours: ${summary}. Left and right arrow keys read each hour; Shift moves 3 hours.`);

  const clampIndex = (index: number) => Math.max(0, Math.min(last, index));
  const active = $derived.by(() => {
    const index = hover ?? cursor;
    return index === null || n === 0 ? null : clampIndex(index);
  });
  const shown = $derived(active ?? 0);
  const hourName = (index: number) => (index === 0 ? 'Now' : hourLabel(hours[index]?.time ?? '') || 'Later');
  const readLabel = $derived(hourName(shown));
  const readValue = $derived(metricRead(metric, hours, shown, units));

  const f1 = (value: number) => Math.round(value * 10) / 10;
  const MINUS = '−';
  const valueText = (value: number) => {
    const rounded = Math.round(value);
    const whole = rounded === 0 ? 0 : rounded;
    if (metric === 'temp') return `${whole < 0 ? MINUS : ''}${Math.abs(whole)}°`;
    if (metric === 'hum' || metric === 'cloud') return `${whole}%`;
    return String(whole);
  };

  /** Night hours as shaded bands (runs of consecutive hours with isDay false). */
  const nights = $derived.by(() => {
    const bands: { x: number; width: number }[] = [];
    let start = -1;
    for (let index = 0; index <= n; index += 1) {
      const night = index < n && hours[index]?.isDay === false;
      if (night && start < 0) start = index;
      if (!night && start >= 0) {
        const left = Math.max(0, g.x(start) - g.step / 2);
        const right = Math.min(width, g.x(index - 1) + g.step / 2);
        if (right > left) bands.push({ x: f1(left), width: f1(right - left) });
        start = -1;
      }
    }
    return bands;
  });

  /** The first midnight inside the window, with the next day's short name (only when the graph is wide enough). */
  const midnight = $derived.by(() => {
    if (width < 520) return null;
    for (let index = 1; index < n; index += 1) {
      const time = hours[index]?.time ?? '';
      if (time.slice(11, 13) === '00') return { x: f1(g.x(index) - g.step / 2), day: dayLabel(time.slice(0, 10), index) };
    }
    return null;
  });

  /** Threshold rules from the top down; a label only where it does not crowd the one above. */
  const thresholds = $derived.by(() => {
    const rules: { y: number; text: string | null }[] = [];
    let lastLabel = -99;
    for (const [at, text] of [...info.thresholds].reverse()) {
      if (at > domain[1]) continue;
      const y = g.y(at);
      const labelled = y - lastLabel >= 13;
      if (labelled) lastLabel = y;
      rules.push({ y: f1(y), text: labelled ? text : null });
    }
    return rules;
  });

  const runs = $derived(segments(g.points));
  const gustRuns = $derived.by(() => {
    if (info.kind !== 'wind') return [];
    const gusts = windGustSeries(hours, units);
    return segments(gusts.map((value, index) => (value === null || g.points[index] === null ? null : { x: g.x(index), y: g.y(value) })));
  });
  // Gusts are missing exactly where the wind is, so the gust and wind runs pair up one to one.
  const bands = $derived(gustRuns.map((upper, index) => bandPath(upper, runs[index] ?? [])));

  const barWidth = $derived(Math.max(2, Math.min(g.step * 0.7, 14)));
  const bars = $derived(info.kind !== 'bars' ? [] : values.flatMap((value, index) => {
    if (value === null) return [];
    const barHeight = Math.max(1.5, g.bottom - g.y(Math.max(domain[0], Math.min(domain[1], value))));
    return [{
      index,
      x: f1(g.x(index) - barWidth / 2),
      y: f1(g.bottom - barHeight),
      height: f1(barHeight),
      opacity: metric === 'precip' ? (0.4 + (0.6 * Math.max(0, Math.min(100, value))) / 100).toFixed(2) : '0.85'
    }];
  }));

  /** Value labels: every labelled hour on lines and areas, the local peaks of 50% or more on precipitation. */
  const labels = $derived.by(() => {
    const out: { key: number; x: number; y: number; dotY: number | null; text: string }[] = [];
    if (info.kind === 'bars') {
      if (metric !== 'precip') return out;
      values.forEach((value, index) => {
        if (value === null || value < 50) return;
        const before = values[index - 1] ?? 0;
        const after = values[index + 1] ?? 0;
        if (before <= value && after < value) out.push({ key: index, x: f1(g.x(index)), y: f1(g.y(value) - 4), dotY: null, text: `${Math.round(value)}%` });
      });
      return out;
    }
    for (let index = 0; index < n; index += axisEvery) {
      const value = values[index];
      if (value === null || value === undefined) continue;
      out.push({ key: index, x: f1(Math.max(14, Math.min(width - 14, g.x(index)))), y: f1(g.y(value) - 6), dotY: f1(g.y(value)), text: valueText(value) });
    }
    return out;
  });

  const arrows = $derived.by(() => {
    if (info.kind !== 'wind') return [];
    const out: { key: number; x: number; rotate: number }[] = [];
    for (let index = 0; index < n; index += 3) {
      const deg = hours[index]?.windDirDeg;
      out.push({ key: index, x: f1(g.x(index)), rotate: Number.isFinite(deg) ? Math.round(((deg as number) + 180) % 360) : 180 });
    }
    return out;
  });

  const ticks = $derived.by(() => {
    const out: { key: number; x: number; tick: boolean; text: string | null; anchor: 'start' | 'middle' }[] = [];
    for (let index = 0; index < n; index += 1) {
      const tick = index % tickEvery === 0;
      const text = index % axisEvery === 0 ? hourName(index) : null;
      if (tick || text) out.push({ key: index, x: f1(g.x(index)), tick, text, anchor: index === 0 ? 'start' : 'middle' });
    }
    return out;
  });

  const cursorMark = $derived.by(() => {
    if (active === null) return null;
    const value = values[active];
    if (info.kind === 'bars') return { x: f1(g.x(active)), dotY: null, bar: { x: f1(-barWidth / 2 - 2), width: f1(barWidth + 4) } };
    return { x: f1(g.x(active)), dotY: value === null || value === undefined ? null : f1(g.y(value)), bar: null };
  });

  /** Quiet time before a run of key moves is announced: held arrows read the hour they settle on, not every hour passed. */
  const SETTLE_MS = 150;
  let settle: ReturnType<typeof setTimeout> | null = null;
  let pending: string | null = null;

  /** Speaks the hour a run of moves settles on, once the keys have been quiet for SETTLE_MS (the readout updates at once). */
  function announce(text: string) {
    pending = text;
    if (settle !== null) clearTimeout(settle);
    settle = setTimeout(() => {
      settle = null;
      if (pending !== null) live = pending;
      pending = null;
    }, SETTLE_MS);
  }

  $effect(() => () => {
    if (settle !== null) clearTimeout(settle);
  });

  function move(index: number) {
    const next = clampIndex(index);
    // At either end a repeat key changes nothing, so nothing is said again.
    if (next === cursor) return;
    cursor = next;
    announce(`${hourName(next)} ${metricRead(metric, hours, next, units)}`);
  }

  function keydown(event: KeyboardEvent) {
    if (event.altKey || event.ctrlKey || event.metaKey || n === 0) return;
    const at = cursor ?? 0;
    const step = event.shiftKey ? 3 : 1;
    switch (event.key) {
      case 'ArrowRight': move(at + step); break;
      case 'ArrowLeft': move(at - step); break;
      case 'Home': move(0); break;
      case 'End': move(last); break;
      case 'Escape':
        // Only a cursor is cleared here; without one Escape keeps closing the panel.
        if (cursor === null) return;
        cursor = null;
        announce(`Now ${metricRead(metric, hours, 0, units)}`);
        break;
      default:
        return;
    }
    event.preventDefault();
  }

  /** Preview the hour nearest the pointer. Past either end it clamps; above or below the chart it ends. */
  function follow(event: PointerEvent) {
    if (!svg || !area || n === 0) return;
    const band = area.getBoundingClientRect();
    if (event.clientY < band.top || event.clientY > band.bottom) {
      hover = null;
      tracking = false;
      return;
    }
    const rect = svg.getBoundingClientRect();
    if (rect.width <= 0) return;
    hover = g.indexAt(((event.clientX - rect.left) / rect.width) * width);
    tracking = true;
  }

  $effect(() => {
    if (!tracking) return;
    // Leaving the window reports one last position (pointerout with no related target): past the side it clamps.
    const leave = (event: PointerEvent) => { if (!event.relatedTarget) follow(event); };
    window.addEventListener('pointermove', follow);
    window.addEventListener('pointerout', leave);
    return () => {
      window.removeEventListener('pointermove', follow);
      window.removeEventListener('pointerout', leave);
    };
  });
</script>

<div class="weather-graph-block" {id}>
  <div class="weather-graph-read" data-testid="weather-graph-readout" aria-hidden="true">
    <span class="weather-graph-hour">{readLabel}</span> <span class="weather-graph-value">{readValue}</span>
  </div>
  <!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
  <div
    class="weather-graph"
    role="group"
    tabindex="0"
    aria-roledescription="interactive chart"
    aria-label={label}
    bind:this={area}
    onkeydown={keydown}
    onpointermove={follow}
  >
    <svg bind:this={svg} viewBox={`0 0 ${width} ${height}`} data-kind={info.kind} aria-hidden="true" focusable="false">
      {#each nights as band (band.x)}
        <rect class="g-night" x={band.x} y={g.top - 12} width={band.width} height={g.bottom - g.top + 12} rx="3" />
      {/each}
      {#if midnight}
        <line class="g-grid is-dashed" x1={midnight.x} x2={midnight.x} y1={g.top - 14} y2={g.bottom} />
        <text class="g-small" x={midnight.x + 3} y={g.top - 4}>{midnight.day}</text>
      {/if}
      {#each thresholds as rule (rule.y)}
        <line class="g-grid is-dashed" x1={g.inset} x2={width - g.inset} y1={rule.y} y2={rule.y} />
        {#if rule.text}<text class="g-small" x={width - g.inset} y={rule.y - 3} text-anchor="end">{rule.text}</text>{/if}
      {/each}
      <line class="g-grid" x1={g.inset - 6} x2={width - g.inset + 6} y1={g.bottom} y2={g.bottom} />

      {#if info.kind === 'line' || info.kind === 'area'}
        {#each runs as run, index (index)}
          <path class={['g-area', info.kind === 'area' && 'is-strong']} d={areaPath(run, g.bottom)} />
          <path class="g-line" d={smoothPath(run)} />
        {/each}
      {:else if info.kind === 'wind'}
        {#each bands as band, index (index)}<path class="g-band" d={band} />{/each}
        {#each gustRuns as run, index (index)}<path class="g-line is-dashed" d={smoothPath(run)} />{/each}
        {#each runs as run, index (index)}<path class="g-line" d={smoothPath(run)} />{/each}
        {#each arrows as arrow (arrow.key)}
          <g class="g-arrow" data-wind-arrow transform={`translate(${arrow.x} 11) rotate(${arrow.rotate})`}>
            <path d="M0 -6 L4 2 L0 0 L-4 2Z" />
            <line x1="0" y1="0" x2="0" y2="6" />
          </g>
        {/each}
      {:else}
        {#each bars as bar (bar.index)}
          <rect class={['g-bar', metric !== 'precip' && 'is-scale']} x={bar.x} y={bar.y} width={f1(barWidth)} height={bar.height} rx="2" opacity={bar.opacity} />
        {/each}
      {/if}

      {#each labels as item (item.key)}
        {#if item.dotY !== null}<circle class="g-dot" cx={g.x(item.key)} cy={item.dotY} r="2.4" />{/if}
        <text class="g-value" x={item.x} y={item.y} text-anchor="middle">{item.text}</text>
      {/each}

      {#each ticks as tick (tick.key)}
        {#if tick.tick}<line class="g-tick" x1={tick.x} x2={tick.x} y1={g.bottom + 1} y2={g.bottom + 4} />{/if}
        {#if tick.text}<text class="g-hour" x={tick.x} y={g.axisY} text-anchor={tick.anchor}>{tick.text}</text>{/if}
      {/each}

      {#if cursorMark}
        <g class="g-cursor" data-testid="weather-graph-cursor" transform={`translate(${cursorMark.x} 0)`}>
          {#if cursorMark.bar}
            <rect class="g-cursor-bar" x={cursorMark.bar.x} y={g.top - 6} width={cursorMark.bar.width} height={g.bottom - g.top + 6} rx="3" />
          {/if}
          <line x1="0" x2="0" y1={g.top - 14} y2={g.bottom} />
          {#if cursorMark.dotY !== null}<circle cx="0" cy={cursorMark.dotY} r="4" />{/if}
        </g>
      {/if}
    </svg>
  </div>
  <span class="weather-graph-live" aria-live="polite" aria-atomic="true">{live}</span>
</div>

<style>
  .weather-graph-block {
    display: grid;
    gap: var(--js-space-0-5);
    grid-template-columns: minmax(0, 1fr);
    min-width: 0;
  }

  .weather-graph-read {
    align-items: center;
    color: var(--js-fg-muted);
    display: flex;
    font: var(--js-type-caption);
    font-variant-numeric: tabular-nums;
    gap: var(--js-space-2);
    min-height: var(--js-space-5);
    min-width: 0;
    overflow: hidden;
    white-space: nowrap;
  }

  .weather-graph-hour {
    color: var(--js-fg-strong);
    flex: 0 0 auto;
    font-weight: var(--js-weight-semibold);
  }

  .weather-graph-value {
    flex: 1 1 auto;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .weather-graph {
    border-radius: var(--js-radius-sm);
    cursor: crosshair;
    min-width: 0;
    position: relative;
    touch-action: pan-y;
  }

  .weather-graph:focus-visible {
    outline: 2px solid var(--js-stroke-focus);
    outline-offset: 2px;
  }

  .weather-graph svg {
    display: block;
    height: auto;
    overflow: visible;
    width: 100%;
  }

  .weather-graph-live {
    clip-path: inset(50%);
    height: 1px;
    overflow: hidden;
    position: absolute;
    white-space: nowrap;
    width: 1px;
  }

  .g-night {
    fill: rgb(0 0 0 / 0.2);
  }

  .g-grid {
    stroke: var(--js-stroke-soft);
    stroke-width: 1;
  }

  .g-grid.is-dashed {
    stroke-dasharray: 2 3;
  }

  .g-tick {
    stroke: var(--js-fg-subtle);
    stroke-width: 1;
    opacity: 0.45;
  }

  .g-area {
    fill: var(--island-curve);
    opacity: 0.12;
  }

  .g-area.is-strong {
    opacity: 0.24;
  }

  .g-band {
    fill: var(--island-curve);
    opacity: 0.16;
  }

  .g-line {
    fill: none;
    stroke: var(--island-curve);
    stroke-linecap: round;
    stroke-linejoin: round;
    stroke-width: 2;
  }

  .g-line.is-dashed {
    opacity: 0.85;
    stroke-dasharray: 4 3;
    stroke-width: 1.6;
  }

  .g-bar {
    fill: var(--island-rain);
  }

  .g-bar.is-scale {
    fill: var(--island-curve);
  }

  .g-arrow path {
    fill: var(--island-curve);
  }

  .g-arrow line {
    stroke: var(--island-curve);
    stroke-width: 1.6;
  }

  .g-dot {
    fill: var(--js-fg-strong);
  }

  .g-value,
  .g-hour,
  .g-small {
    font: var(--js-type-caption);
  }

  .g-value {
    fill: var(--js-fg);
  }

  .g-hour,
  .g-small {
    fill: var(--js-fg-subtle);
  }

  .g-cursor line {
    opacity: 0.75;
    stroke: var(--js-fg-strong);
    stroke-width: 1;
  }

  .g-cursor circle {
    fill: var(--js-fg-strong);
    stroke: var(--island-sky-base, var(--js-surface-flyout));
    stroke-width: 2;
  }

  .g-cursor-bar {
    fill: none;
    stroke: var(--js-fg-strong);
    stroke-width: 1.5;
  }

  @media (forced-colors: active) {
    .g-line,
    .g-arrow line,
    .g-cursor line,
    .g-cursor-bar,
    .g-grid,
    .g-tick {
      forced-color-adjust: none;
      stroke: CanvasText;
    }

    .g-bar,
    .g-arrow path,
    .g-dot,
    .g-value,
    .g-hour,
    .g-small,
    .g-cursor circle {
      fill: CanvasText;
      forced-color-adjust: none;
    }

    .g-area,
    .g-band,
    .g-night {
      display: none;
    }

    .weather-graph:focus-visible {
      outline-color: Highlight;
    }
  }
</style>
