<script lang="ts">
  import type { Snippet } from 'svelte';
  import type { IslandTab } from '../../features/island/carousel';
  import { Button } from '../../ui';
  import WeatherGlyph, { type GlyphName } from './WeatherGlyph.svelte';

  // Direction G carousel header: "‹ Previous" · <h2> title (tab icon, name, and the weather peek) · "Next ›", then a dot
  // tablist of icon-only tabs. The carousel never wraps (no neighbour button at the ends). Arrow/Home/End move selection
  // and focus inside the tablist; a wheel gesture over the header steps once (the parent throttles). The header is also the
  // panel's move handle: the parent attaches the movable-panel handle to it (an attachment on this component lands on the
  // header) and fills `lead` (grab dots, first). The island shows no state chip; the header's outer tracks are equal so the
  // title sits on the same axis as the dot tablist below.
  interface Props {
    tabs: readonly IslandTab[];
    current: IslandTab;
    titleId: string;
    panelId: string;
    idPrefix: string;
    /** Weather peek, e.g. { temp: '20°', condition: 'Rain', glyph: 'rain' }; null before a forecast. */
    peek: { temp: string; condition: string; glyph: GlyphName } | null;
    inert?: boolean;
    onselect: (tab: IslandTab, focus?: boolean) => void;
    onstep: (delta: -1 | 1) => void;
    onwheel: (deltaY: number) => void;
    lead?: Snippet;
  }
  let { tabs, current, titleId, panelId, idPrefix, peek, inert = false, onselect, onstep, onwheel, lead, ...header }: Props = $props();

  const LABELS: Record<IslandTab, string> = { media: 'Media', weather: 'Weather', news: 'News' };
  const index = $derived(tabs.indexOf(current));
  const previous = $derived(index > 0 ? tabs[index - 1] : null);
  const next = $derived(index >= 0 && index < tabs.length - 1 ? tabs[index + 1] : null);
  const tabName = (tab: IslandTab) => (tab === 'weather' && peek ? `Weather, ${peek.temp}, ${peek.condition}` : LABELS[tab]);
  const tabId = (tab: IslandTab) => `${idPrefix}-tab-${tab}`;

  function handleTabKey(event: KeyboardEvent) {
    // Alt+arrows move / resize the panel (the movable-panel keyboard map); they never switch the tab.
    if (event.altKey || event.ctrlKey || event.metaKey) return;
    const last = tabs.length - 1;
    const target = event.key === 'ArrowRight' ? Math.min(last, index + 1)
      : event.key === 'ArrowLeft' ? Math.max(0, index - 1)
      : event.key === 'Home' ? 0
      : event.key === 'End' ? last
      : null;
    if (target === null) return;
    event.preventDefault();
    onselect(tabs[target], true);
  }
</script>

<div class="island-carousel" {inert}>
  <div {...header} class="island-carousel-header" data-testid="island-carousel-header" onwheel={(event) => onwheel(event.deltaY)}>
    {@render lead?.()}
    {#if previous}
      <Button class="island-carousel-neighbour is-previous" variant="ghost" size="sm" aria-label={`Previous: ${LABELS[previous]}`} onclick={() => onstep(-1)}>
        <WeatherGlyph name="chevron-left" size={14} />
        <span>{LABELS[previous]}</span>
      </Button>
    {:else}
      <span></span>
    {/if}
    <h2 class="island-carousel-title" id={titleId}>
      <WeatherGlyph name={current} size={16} />
      <span>{LABELS[current]}</span>
      {#if current === 'weather' && peek}
        <span class="island-carousel-peek"><WeatherGlyph name={peek.glyph} size={16} />{peek.temp}</span>
      {/if}
    </h2>
    {#if next}
      <Button class="island-carousel-neighbour is-next" variant="ghost" size="sm" aria-label={`Next: ${LABELS[next]}`} onclick={() => onstep(1)}>
        <span>{LABELS[next]}</span>
        <WeatherGlyph name="chevron-right" size={14} />
      </Button>
    {:else}
      <span></span>
    {/if}
  </div>

  <div class="island-carousel-dots" role="tablist" aria-label="Panel" tabindex="-1" onkeydown={handleTabKey}>
    {#each tabs as tab, position (tab)}
      <button
        type="button"
        class="island-carousel-dot"
        role="tab"
        id={tabId(tab)}
        aria-selected={tab === current}
        aria-controls={panelId}
        aria-label={tabName(tab)}
        title={`${LABELS[tab]} (${position + 1})`}
        tabindex={tab === current ? 0 : -1}
        onclick={() => onselect(tab)}
      >
        <WeatherGlyph name={tab} size={12} />
      </button>
    {/each}
  </div>
</div>

<style>
  .island-carousel {
    display: grid;
    gap: var(--js-space-0-5);
    padding-inline: var(--js-space-3);
    position: relative;
    z-index: 1;
  }

  .island-carousel-header {
    align-items: center;
    column-gap: var(--js-space-1-5);
    display: grid;
    /* grab dots · previous · title · next · empty mirror of the grab-dots track. The outer tracks share one width (the
       movable-panel kit's grab-dots width) so the two 1fr tracks are equal and the title centres on the header box, over
       the dot tablist. */
    grid-template-columns: var(--panel-grab-dots-width, 10px) minmax(0, 1fr) auto minmax(0, 1fr) var(--panel-grab-dots-width, 10px);
    min-height: var(--js-control-md);
    /* The move handle's hover tint is drawn on the header box; round it like the controls inside. */
    border-radius: var(--js-radius-md);
    padding-inline: var(--js-space-1);
    touch-action: none;
    user-select: none;
  }

  .island-carousel-header :global(.island-carousel-neighbour) {
    color: var(--js-fg-subtle);
    font: var(--js-type-caption);
    gap: var(--js-space-1);
    justify-self: start;
    max-width: 100%;
    overflow: hidden;
    padding-inline: var(--js-space-1-5);
  }

  .island-carousel-header :global(.island-carousel-neighbour.is-next) {
    justify-self: end;
  }

  .island-carousel-header :global(.island-carousel-neighbour:hover) {
    color: var(--js-fg);
  }

  .island-carousel-title {
    align-items: center;
    color: var(--js-fg-strong);
    display: inline-flex;
    font: var(--js-type-subtitle);
    gap: var(--js-space-1-5);
    margin: 0;
    white-space: nowrap;
  }

  .island-carousel-peek {
    align-items: center;
    color: var(--js-fg-muted);
    display: inline-flex;
    font: var(--js-type-caption);
    font-variant-numeric: tabular-nums;
    gap: var(--js-space-1);
    margin-inline-start: var(--js-space-1);
  }

  .island-carousel-dots {
    display: flex;
    gap: var(--js-space-1);
    justify-content: center;
  }

  .island-carousel-dots:focus {
    outline: none;
  }

  /* 24x18 icon dots; the selected one stretches to 40 on a soft fill. */
  .island-carousel-dot {
    align-items: center;
    background: transparent;
    border: 0;
    border-radius: var(--js-radius-full);
    color: var(--js-fg-subtle);
    cursor: pointer;
    display: inline-flex;
    height: calc(var(--js-space-4) + var(--js-space-0-5));
    justify-content: center;
    padding: 0;
    transition: width var(--js-duration-slow) var(--js-ease-decelerate), background var(--js-duration-normal) var(--js-ease-standard);
    width: var(--js-target-min);
  }

  .island-carousel-dot:hover {
    color: var(--js-fg);
  }

  .island-carousel-dot[aria-selected='true'] {
    background: var(--js-fill-pressed);
    color: var(--js-fg-strong);
    width: calc(var(--js-space-8) + var(--js-space-2));
  }

  @media (forced-colors: active) {
    .island-carousel-dot[aria-selected='true'] {
      background: Highlight;
      color: HighlightText;
      forced-color-adjust: none;
    }
  }
</style>
