<script lang="ts" module>
  import type { MetricId as Metric } from '../../features/island/weatherMetrics';
  /** What the graph slot shows: a metric's graph, or the radar card. */
  export type GraphView = Metric | 'radar';
</script>

<script lang="ts">
  import { tick } from 'svelte';
  import { metricInfo, type MetricId } from '../../features/island/weatherMetrics';
  import WeatherGlyph, { type GlyphName } from './WeatherGlyph.svelte';

  // Metric carousel of the Weather graph (V3 mockup): "‹ Previous" · <h3> icon + metric · "Next ›" (no wrap: the end has no
  // neighbour button), then a row of icon tabs ("Graph metric") with a roving tab stop. Arrow keys move and select, Home and
  // End jump. The choice is UI state only (the panel resets it to Temperature on every open). With `radar` the tablist ends
  // with a Radar tab that swaps the graph for the radar card (compact / medium, or a wide window too short for the card);
  // the step buttons stay on the graph metrics.
  interface Props {
    metrics: readonly MetricId[];
    metric: GraphView;
    radar?: boolean;
    /** Id of the graph block the tabs control. */
    controls: string;
    idPrefix: string;
  }
  let { metrics, metric = $bindable(), radar = false, controls, idPrefix }: Props = $props();

  const ICONS: Record<MetricId, GlyphName> = {
    temp: 'm-temp', precip: 'm-precip', wind: 'm-wind', uv: 'm-uv', hum: 'm-hum', aqi: 'm-aqi', cloud: 'm-cloud'
  };
  const radarShown = $derived(radar && metric === 'radar');
  const tabs = $derived<GraphView[]>(radar ? [...metrics, 'radar'] : [...metrics]);
  const index = $derived(Math.max(0, metric === 'radar' ? metrics.length : metrics.indexOf(metric)));
  const current = $derived(radarShown ? null : metricInfo(metrics[index] ?? (metric as MetricId)));
  const previous = $derived(index > 0 ? metricInfo(metrics[index - 1]) : null);
  const next = $derived(index < metrics.length - 1 ? metricInfo(metrics[index + 1]) : null);
  const tabId = (id: GraphView) => `${idPrefix}-metric-${id}`;
  const tabLabel = (id: GraphView) => (id === 'radar' ? 'Radar' : metricInfo(id).label);
  const tabIndex = $derived(Math.max(0, tabs.indexOf(radarShown ? 'radar' : (metrics[index] ?? 'temp'))));

  let previousButton: HTMLButtonElement | undefined = $state();
  let nextButton: HTMLButtonElement | undefined = $state();

  function select(id: GraphView, focus = false) {
    metric = id;
    if (focus) void tick().then(() => document.getElementById(tabId(id))?.focus());
  }

  /** A step button. Reaching an end removes the button that was pressed, so focus moves to the opposite step (or the tab). */
  function step(id: MetricId, event: MouseEvent) {
    const pressed = event.currentTarget as HTMLButtonElement;
    const hadFocus = document.activeElement === pressed;
    const wasPrevious = pressed === previousButton;
    select(id);
    if (!hadFocus) return;
    void tick().then(() => {
      if (pressed.isConnected) return;
      const opposite = wasPrevious ? nextButton : previousButton;
      (opposite?.isConnected ? opposite : document.getElementById(tabId(id)))?.focus();
    });
  }

  function keydown(event: KeyboardEvent) {
    const lastIndex = tabs.length - 1;
    const target = event.key === 'ArrowRight' ? Math.min(lastIndex, tabIndex + 1)
      : event.key === 'ArrowLeft' ? Math.max(0, tabIndex - 1)
      : event.key === 'Home' ? 0
      : event.key === 'End' ? lastIndex
      : null;
    if (target === null || event.altKey || event.ctrlKey || event.metaKey) return;
    event.preventDefault();
    select(tabs[target], true);
  }
</script>

<div class="weather-metrics">
  <div class="weather-metrics-head">
    {#if previous}
      <button type="button" class="weather-metrics-step" aria-label={`Previous metric: ${previous.label}`} bind:this={previousButton} onclick={(event) => step(previous.id, event)}>
        <WeatherGlyph name="chevron-left" size={14} /><span>{previous.short}</span>
      </button>
    {:else}
      <span></span>
    {/if}
    {#if current}
      <h3 class="weather-metrics-title"><WeatherGlyph name={ICONS[current.id]} size={14} />{current.label}</h3>
    {:else}
      <h3 class="weather-metrics-title"><WeatherGlyph name="m-radar" size={14} />Radar</h3>
    {/if}
    {#if next && !radarShown}
      <button type="button" class="weather-metrics-step is-next" aria-label={`Next metric: ${next.label}`} bind:this={nextButton} onclick={(event) => step(next.id, event)}>
        <span>{next.short}</span><WeatherGlyph name="chevron-right" size={14} />
      </button>
    {:else}
      <span></span>
    {/if}
  </div>
  <div class="weather-metrics-tabs" role="tablist" aria-label="Graph metric" tabindex="-1" onkeydown={keydown}>
    {#each tabs as id (id)}
      <button
        type="button"
        class="weather-metrics-tab"
        role="tab"
        id={tabId(id)}
        aria-selected={id === tabs[tabIndex]}
        aria-controls={controls}
        aria-label={tabLabel(id)}
        title={tabLabel(id)}
        tabindex={id === tabs[tabIndex] ? 0 : -1}
        onclick={() => select(id)}
      ><WeatherGlyph name={id === 'radar' ? 'm-radar' : ICONS[id]} size={12} /></button>
    {/each}
  </div>
</div>

<style>
  .weather-metrics {
    display: grid;
    gap: var(--js-space-0-5);
    min-width: 0;
  }

  .weather-metrics-head {
    align-items: center;
    column-gap: var(--js-space-1-5);
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto minmax(0, 1fr);
    min-height: var(--js-space-6);
  }

  .weather-metrics-step {
    align-items: center;
    background: transparent;
    border: 0;
    border-radius: var(--js-radius-sm);
    color: var(--js-fg-subtle);
    cursor: pointer;
    display: inline-flex;
    font: var(--js-type-caption);
    gap: var(--js-space-1);
    justify-self: start;
    max-width: 100%;
    min-height: var(--js-space-6);
    overflow: hidden;
    padding: 0 var(--js-space-1-5);
    white-space: nowrap;
  }

  .weather-metrics-step.is-next {
    justify-self: end;
  }

  .weather-metrics-step:hover {
    background: var(--js-fill-hover);
    color: var(--js-fg-strong);
  }

  .weather-metrics-step:focus-visible,
  .weather-metrics-tab:focus-visible {
    outline: 2px solid var(--js-stroke-focus);
    outline-offset: 1px;
  }

  .weather-metrics-title {
    align-items: center;
    color: var(--js-fg-strong);
    display: inline-flex;
    font: var(--js-type-body-strong);
    gap: var(--js-space-1-5);
    margin: 0;
    white-space: nowrap;
  }

  .weather-metrics-tabs {
    display: flex;
    gap: var(--js-space-1);
    justify-content: center;
  }

  .weather-metrics-tabs:focus {
    outline: none;
  }

  .weather-metrics-tab {
    align-items: center;
    background: transparent;
    border: 0;
    border-radius: var(--js-radius-full);
    color: var(--js-fg-subtle);
    cursor: pointer;
    display: inline-flex;
    flex: 0 0 auto;
    height: 18px;
    justify-content: center;
    padding: 0;
    width: var(--js-space-6);
  }

  .weather-metrics-tab:hover {
    color: var(--js-fg-strong);
  }

  .weather-metrics-tab[aria-selected='true'] {
    background: var(--js-fill-pressed);
    color: var(--js-fg-strong);
    width: calc(var(--js-space-8) + var(--js-space-2));
  }

  @media (prefers-reduced-motion: no-preference) {
    .weather-metrics-tab {
      transition: width var(--js-duration-fast) var(--js-ease-standard), background-color var(--js-duration-fast) var(--js-ease-standard);
    }
  }

  @media (forced-colors: active) {
    .weather-metrics-tab {
      border: 1px solid ButtonText;
      color: ButtonText;
    }

    .weather-metrics-tab[aria-selected='true'] {
      background: Highlight;
      color: HighlightText;
      forced-color-adjust: none;
    }
  }
</style>
