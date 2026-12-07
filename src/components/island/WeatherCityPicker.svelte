<script lang="ts">
  import { onMount, tick, untrack } from 'svelte';
  import { cityLabel, type Units } from '../../features/island/weatherModel';
  import { Button, IconButton, Input } from '../../ui';
  import WeatherGlyph from './WeatherGlyph.svelte';
  import type { WeatherCity, WeatherController } from './weatherController.svelte';
  import { cityRowView, filterByLabel, todaySpan } from './weatherView';

  // "Saved cities" slide-over of the Weather tab (V3): a modal dialog that slides in from the left edge under the
  // carousel header, with a client-side filter over the saved cities, one row button per city and "Manage cities…".
  // Opening asks for every saved city's forecast (the controller's cache answers a fresh one). Escape clears a typed
  // filter first, then closes; Tab stays inside. The tab owns open/close and returns focus to its city button.
  interface Props {
    controller: WeatherController;
    units: Units;
    onpick: (city: WeatherCity) => void;
    onclose: () => void;
    onmanage: () => void;
  }
  let { controller, units, onpick, onclose, onmanage }: Props = $props();

  const uid = $props.id();
  const headingId = `${uid}-heading`;
  const listId = `${uid}-list`;
  let sheet: HTMLElement | undefined = $state();
  let list: HTMLUListElement | undefined = $state();
  let filterInput: HTMLInputElement | null | undefined = $state();
  let query = $state('');

  const weather = $derived(controller.state);
  const shownId = $derived(controller.activeCity?.id ?? null);
  const span = $derived(todaySpan(weather.cities.map((city) => controller.entry(city.id)?.forecast ?? null)));
  const visible = $derived(filterByLabel(weather.cities, query, cityLabel));
  const rows = $derived(visible.map((city) => {
    const entry = controller.entry(city.id);
    return {
      city,
      isDefault: city.id === weather.defaultCityId,
      isCurrent: city.id === shownId,
      view: cityRowView({
        label: cityLabel(city),
        isDefault: city.id === weather.defaultCityId,
        isCurrent: city.id === shownId,
        forecast: entry?.forecast ?? null,
        failed: !!entry?.error && !entry.loading,
        nowMs: controller.now,
        units,
        span
      })
    };
  }));
  const emptyMessage = $derived(visible.length === 0 && query.trim() ? `No saved city matches “${query.trim()}”` : '');

  // Every saved city's forecast, including cities added while the picker is open (`ensure` skips fresh or pending ones).
  $effect(() => {
    const cities = weather.cities;
    untrack(() => {
      for (const city of cities) controller.ensure(city);
    });
  });

  // A focused row that disappears (its city removed elsewhere) hands focus to the filter, so it never drops to the body.
  let focusedRowId: string | null = null;
  $effect(() => {
    const ids = visible.map((city) => city.id);
    if (focusedRowId === null || ids.includes(focusedRowId)) return;
    focusedRowId = null;
    void tick().then(() => {
      if (!sheet?.contains(document.activeElement)) filterInput?.focus();
    });
  });

  const rowButtons = () => Array.from(list?.querySelectorAll<HTMLButtonElement>('button[data-city-row]') ?? []);

  function focusables(): HTMLElement[] {
    if (!sheet) return [];
    return Array.from(sheet.querySelectorAll<HTMLElement>('button:not(:disabled), input:not(:disabled), [tabindex]:not([tabindex="-1"])'))
      .filter((element) => element.tabIndex >= 0);
  }

  function handleKeydown(event: KeyboardEvent) {
    if (event.key === 'Escape') {
      // Handled here, so the panel's own Escape (hide the island panel) never sees it.
      event.preventDefault();
      event.stopPropagation();
      if (event.target === filterInput && query) {
        query = '';
        return;
      }
      onclose();
      return;
    }
    if (event.key !== 'Tab') return;
    const items = focusables();
    if (items.length === 0) return;
    const first = items[0];
    const last = items[items.length - 1];
    const active = document.activeElement;
    if (event.shiftKey && (active === first || !sheet?.contains(active))) {
      event.preventDefault();
      last.focus();
    } else if (!event.shiftKey && (active === last || !sheet?.contains(active))) {
      event.preventDefault();
      first.focus();
    }
  }

  function handleFilterKey(event: KeyboardEvent) {
    if (event.key === 'ArrowDown') {
      const first = rowButtons()[0];
      if (!first) return;
      event.preventDefault();
      first.focus();
    } else if (event.key === 'Enter') {
      event.preventDefault();
      // A blank filter picks nothing; a typed one picks its first match.
      if (query.trim() && visible[0]) onpick(visible[0]);
    }
  }

  function handleRowKey(event: KeyboardEvent) {
    const buttons = rowButtons();
    const index = buttons.indexOf(event.currentTarget as HTMLButtonElement);
    if (index < 0) return;
    if (event.key === 'ArrowUp' && index === 0) {
      event.preventDefault();
      filterInput?.focus();
      return;
    }
    const target = event.key === 'ArrowDown' ? Math.min(buttons.length - 1, index + 1)
      : event.key === 'ArrowUp' ? Math.max(0, index - 1)
      : event.key === 'Home' ? 0
      : event.key === 'End' ? buttons.length - 1
      : null;
    if (target === null) return;
    event.preventDefault();
    buttons[target].focus();
  }

  onMount(() => {
    void tick().then(() => (rowButtons().find((button) => button.getAttribute('aria-current') === 'true') ?? filterInput)?.focus());
  });
</script>

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions (pointer-only dismiss; Escape and Close cover the keyboard) -->
<div class="weather-picker-scrim" data-testid="weather-city-scrim" aria-hidden="true" onclick={onclose}></div>
<div
  class="weather-picker"
  role="dialog"
  aria-modal="true"
  aria-label="Saved cities"
  aria-labelledby={headingId}
  tabindex="-1"
  bind:this={sheet}
  onkeydown={handleKeydown}
>
  <div class="weather-picker-head">
    <h3 class="weather-picker-title" id={headingId}>Saved cities</h3>
    <span class="weather-picker-count">{weather.cities.length}<span class="weather-picker-sr">{' saved'}</span></span>
    <IconButton class="weather-picker-close" size="sm" label="Close saved cities" tooltip="" onclick={onclose}>
      <WeatherGlyph name="close" size={14} />
    </IconButton>
  </div>

  <div class="weather-picker-search">
    <span class="weather-picker-search-icon" aria-hidden="true"><WeatherGlyph name="search" size={14} /></span>
    <Input
      class="weather-picker-filter"
      type="search"
      size="sm"
      aria-label="Filter saved cities"
      placeholder="Filter cities"
      aria-controls={listId}
      autocomplete="off"
      spellcheck="false"
      bind:value={query}
      bind:element={filterInput}
      onkeydown={handleFilterKey}
    />
  </div>

  <p class="weather-picker-status" role="status">{emptyMessage}</p>

  <ul class="weather-picker-list" id={listId} aria-labelledby={headingId} hidden={rows.length === 0} bind:this={list}>
    {#each rows as row (row.city.id)}
      <li>
        <button
          type="button"
          class={['weather-picker-row', `is-${row.view.status}`]}
          data-city-row
          aria-current={row.isCurrent ? 'true' : undefined}
          aria-label={row.view.label}
          onclick={() => onpick(row.city)}
          onfocus={() => { focusedRowId = row.city.id; }}
          onblur={() => { if (focusedRowId === row.city.id) focusedRowId = null; }}
          onkeydown={handleRowKey}
        >
          <span class="weather-picker-glyph" aria-hidden="true">
            {#if row.view.glyph}<WeatherGlyph name={row.view.glyph} size={22} />{/if}
          </span>
          <span class="weather-picker-text">
            <span class="weather-picker-name">
              {#if row.isDefault}<span class="weather-picker-star" aria-hidden="true">★</span>{/if}
              <span class="weather-picker-city">{row.city.name}</span>
              {#if row.isCurrent}<span class="weather-picker-showing">Showing</span>{/if}
            </span>
            <span class="weather-picker-sub">{row.view.sub}</span>
          </span>
          <span class="weather-picker-range" aria-hidden="true">
            <span class="weather-picker-bar">
              {#if row.view.bar}<i style:left={`${row.view.bar.left}%`} style:width={`${row.view.bar.width}%`}></i>{/if}
              {#if row.view.now !== null}<em style:left={`${row.view.now}%`}></em>{/if}
            </span>
            <span class="weather-picker-lohi"><span>{row.view.low}</span><span>{row.view.high}</span></span>
          </span>
          <span class="weather-picker-temp" aria-hidden="true">{row.view.temp}</span>
        </button>
      </li>
    {/each}
  </ul>

  <Button class="weather-picker-manage" variant="ghost" size="sm" icon="settings" onclick={onmanage}>Manage cities…</Button>
</div>

<style>
  /* Covers the whole panel (the header too) behind the slide-over; the panel clips it at its own edge. It reaches up
     (no scroll overflow) and its shadow dims the panel's bottom padding, so the tab panel never gains a scroll height. */
  .weather-picker-scrim {
    background: rgb(5 7 12 / 0.5);
    bottom: 0;
    box-shadow: 0 var(--js-space-3) 0 0 rgb(5 7 12 / 0.5);
    left: 0;
    position: absolute;
    right: 0;
    top: -100vh;
    z-index: 19;
  }

  .weather-picker {
    background: var(--island-sheet-bg, var(--js-surface-raised));
    border: 1px solid var(--js-stroke-soft);
    border-left: 0;
    border-radius: 0 var(--js-radius-lg) var(--js-radius-lg) 0;
    bottom: 0;
    box-shadow: var(--js-elevation-3), var(--js-inset-highlight);
    box-sizing: border-box;
    color: var(--js-fg);
    display: flex;
    flex-direction: column;
    gap: var(--js-space-1-5);
    /* Over the panel's 1px border, so the sheet starts at the window edge. */
    left: -1px;
    min-height: 0;
    padding: var(--js-space-2) var(--js-space-3) var(--js-space-1-5);
    position: absolute;
    top: 0;
    width: min(320px, calc(100% - 48px));
    z-index: 20;
  }

  .weather-picker:focus {
    outline: none;
  }

  @media (prefers-reduced-motion: no-preference) {
    .weather-picker {
      animation: weather-picker-in calc(var(--js-duration-slow) * 1.1) var(--js-ease-decelerate);
    }

    .weather-picker-scrim {
      animation: weather-picker-fade var(--js-duration-normal) var(--js-ease-standard);
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .weather-picker,
    .weather-picker-scrim {
      animation: none;
    }
  }

  @keyframes weather-picker-in {
    from {
      opacity: 0.4;
      transform: translateX(calc(var(--js-space-8) * -1));
    }
  }

  @keyframes weather-picker-fade {
    from {
      opacity: 0;
    }
  }

  .weather-picker-sr {
    clip-path: inset(50%);
    height: 1px;
    overflow: hidden;
    position: absolute;
    white-space: nowrap;
    width: 1px;
  }

  .weather-picker-head {
    align-items: center;
    display: flex;
    gap: var(--js-space-1-5);
    min-height: var(--js-control-md);
    padding-inline-start: var(--js-space-0-5);
  }

  .weather-picker-title {
    color: var(--js-fg-strong);
    font: var(--js-type-body-strong);
    margin: 0;
  }

  .weather-picker-count {
    color: var(--js-fg-subtle);
    flex: 1 1 auto;
    font: var(--js-type-caption);
  }

  .weather-picker-head :global(.weather-picker-close) {
    color: var(--js-fg-muted);
  }

  .weather-picker-search {
    align-items: center;
    display: flex;
    position: relative;
  }

  .weather-picker-search-icon {
    color: var(--js-fg-muted);
    display: flex;
    left: var(--js-space-2);
    pointer-events: none;
    position: absolute;
  }

  .weather-picker-search :global(.weather-picker-filter) {
    min-height: var(--js-control-md);
    padding-inline-start: calc(var(--js-space-2) + 14px + var(--js-space-1-5));
  }

  .weather-picker-search :global(.weather-picker-filter::-webkit-search-cancel-button) {
    appearance: none;
  }

  .weather-picker-status {
    color: var(--js-fg-muted);
    font: var(--js-type-caption);
    margin: 0;
    padding: var(--js-space-2) var(--js-space-1);
    text-align: center;
  }

  .weather-picker-status:empty {
    padding: 0;
  }

  .weather-picker-list {
    align-content: start;
    display: grid;
    flex: 1 1 auto;
    gap: var(--js-space-0-5);
    list-style: none;
    margin: 0;
    min-height: 0;
    overflow: auto;
    overscroll-behavior: contain;
    padding: 2px;
  }

  .weather-picker-list[hidden] {
    display: none;
  }

  .weather-picker-row {
    align-items: center;
    background: var(--js-fill-subtle);
    border: 1px solid var(--js-stroke-soft);
    border-radius: var(--js-radius-md);
    box-sizing: border-box;
    color: var(--js-fg);
    column-gap: var(--js-space-2);
    cursor: pointer;
    display: grid;
    font: var(--js-type-caption);
    grid-template-columns: 22px minmax(0, 1fr) 4.5rem 2.25rem;
    min-height: 36px;
    padding: 2px var(--js-space-2);
    text-align: start;
    width: 100%;
  }

  .weather-picker-row:hover {
    background: var(--js-fill-hover);
  }

  .weather-picker-row[aria-current='true'] {
    background: var(--js-fill-pressed);
    border-color: var(--js-stroke-accent);
  }

  .weather-picker-row:focus-visible {
    outline: 2px solid var(--js-stroke-focus);
    outline-offset: 1px;
  }

  .weather-picker-glyph {
    display: flex;
    justify-content: center;
  }

  .weather-picker-text {
    display: grid;
    min-width: 0;
  }

  .weather-picker-name {
    align-items: baseline;
    color: var(--js-fg-strong);
    display: flex;
    font: var(--js-type-body-strong);
    gap: var(--js-space-1);
    line-height: 1.25;
    min-width: 0;
  }

  .weather-picker-city {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .weather-picker-star {
    color: #ffd54f;
    font: var(--js-type-caption);
  }

  .weather-picker-showing {
    color: var(--js-fg-subtle);
    flex: 0 0 auto;
    font: var(--js-type-caption);
    margin-inline-start: auto;
  }

  .weather-picker-sub {
    color: var(--js-fg-muted);
    line-height: 1.25;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .is-error .weather-picker-sub {
    color: var(--js-fg-danger);
  }

  .weather-picker-range {
    color: var(--js-fg-muted);
    display: grid;
    font-variant-numeric: tabular-nums;
    gap: 2px;
    line-height: 1.2;
  }

  .weather-picker-bar {
    background: var(--js-fill-control);
    border-radius: var(--js-radius-full);
    display: block;
    height: var(--js-space-1);
    position: relative;
  }

  .weather-picker-bar i {
    background: var(--island-curve);
    border-radius: var(--js-radius-full);
    bottom: 0;
    position: absolute;
    top: 0;
  }

  .weather-picker-bar em {
    background: var(--js-fg-strong);
    border-radius: var(--js-radius-full);
    height: var(--js-space-1-5);
    position: absolute;
    top: 50%;
    transform: translate(-50%, -50%);
    width: var(--js-space-1-5);
  }

  .weather-picker-lohi {
    display: flex;
    justify-content: space-between;
  }

  .weather-picker-temp {
    color: var(--js-fg-strong);
    font-size: calc(var(--js-text-display) * 0.9);
    font-variant-numeric: tabular-nums;
    font-weight: 300;
    line-height: 1;
    text-align: end;
  }

  .weather-picker :global(.weather-picker-manage) {
    border-top: 1px solid var(--js-stroke-soft);
    border-radius: 0 0 var(--js-radius-sm) var(--js-radius-sm);
    color: var(--js-fg-muted);
    flex: 0 0 auto;
    justify-content: center;
    /* Stays at the bottom when the filter hides every row. */
    margin-top: auto;
    width: 100%;
  }

  @media (forced-colors: active) {
    .weather-picker-scrim {
      background: Canvas;
      opacity: 0.85;
    }

    .weather-picker {
      border: 1px solid CanvasText;
    }

    .weather-picker-row {
      border-color: CanvasText;
      color: CanvasText;
    }

    /* The current row: a thicker Highlight border, its padding shrunk by the extra pixel so nothing shifts. */
    .weather-picker-row[aria-current='true'] {
      border: 2px solid Highlight;
      padding: 1px calc(var(--js-space-2) - 1px);
    }

    .weather-picker-row:focus-visible {
      outline: 2px solid Highlight;
      outline-offset: 2px;
    }

    .weather-picker-bar i,
    .weather-picker-bar em {
      background: CanvasText;
      forced-color-adjust: none;
    }
  }
</style>
