<script lang="ts">
  import { onMount, tick } from 'svelte';
  import { IPC_COMMANDS } from '../../ipc/commands';
  import { invoke } from '../../ipc/invoke';
  import { MAX_CITIES, cityLabel } from '../../features/island/weatherModel';
  import { Button, IconButton, SearchField } from '../../ui';
  import WeatherGlyph from './WeatherGlyph.svelte';
  import { wireCity, type WeatherCity, type WeatherController } from './weatherController.svelte';

  // City manager sheet of the Weather tab: a modal dialog over the panel. Cities are found only by typed search
  // (`weather_search_cities`, debounced, at least two characters); there is no location control. Every change is one
  // `save_weather_state` through the controller. Escape clears a typed search first, then closes; Tab stays inside.
  let { controller, onclose }: { controller: WeatherController; onclose: () => void } = $props();

  const SEARCH_DELAY_MS = 300;
  const UNDO_MS = 6_000;
  let sheet: HTMLElement | undefined = $state();
  let searchInput: HTMLInputElement | null | undefined = $state();
  let query = $state('');
  let results = $state.raw<WeatherCity[]>([]);
  let searching = $state(false);
  let message = $state('');
  let undo = $state.raw<{ city: WeatherCity; index: number; wasDefault: boolean; wasActive: boolean } | null>(null);
  let searchTimer: ReturnType<typeof setTimeout> | undefined;
  let undoTimer: ReturnType<typeof setTimeout> | undefined;
  let searchSeq = 0;

  const weather = $derived(controller.state);
  type Row = { kind: 'city'; city: WeatherCity; index: number } | { kind: 'removed'; city: WeatherCity };
  const rows = $derived.by((): Row[] => {
    const list: Row[] = weather.cities.map((city, index) => ({ kind: 'city', city, index }));
    if (undo && !weather.cities.some((city) => city.id === undo?.city.id)) {
      list.splice(Math.min(undo.index, list.length), 0, { kind: 'removed', city: undo.city });
    }
    return list;
  });

  const isRecord = (value: unknown): value is Record<string, unknown> => typeof value === 'object' && value !== null;
  function readCities(value: unknown): WeatherCity[] {
    if (!Array.isArray(value)) return [];
    return value.filter((item): item is WeatherCity => isRecord(item) && typeof item.id === 'string' && typeof item.name === 'string'
      && typeof item.country === 'string' && Number.isFinite(item.latitude) && Number.isFinite(item.longitude)).map(wireCity);
  }

  function search(text: string) {
    clearTimeout(searchTimer);
    searchSeq += 1;
    const trimmed = text.trim();
    if (trimmed.length < 2) {
      results = [];
      searching = false;
      return;
    }
    const seq = searchSeq;
    searching = true;
    searchTimer = setTimeout(() => {
      invoke(IPC_COMMANDS.weatherSearchCities, { query: trimmed })
        .then((value: unknown) => {
          if (seq !== searchSeq) return;
          results = readCities(value);
          message = results.length ? `${results.length} ${results.length === 1 ? 'city' : 'cities'} found` : `No cities match "${trimmed}"`;
        })
        .catch((error: unknown) => {
          if (seq !== searchSeq) return;
          console.error('Island panel: city search failed', error);
          results = [];
          message = 'Search is unavailable right now. Try again in a moment.';
        })
        .finally(() => {
          if (seq === searchSeq) searching = false;
        });
    }, SEARCH_DELAY_MS);
  }

  function handleInput(event: Event) {
    const value = (event.currentTarget as HTMLInputElement).value;
    query = value;
    search(value);
  }

  async function add(city: WeatherCity) {
    const current = controller.state;
    if (current.cities.some((saved) => saved.id === city.id)) {
      message = `${city.name} is already in your cities.`;
      return;
    }
    if (current.cities.length >= MAX_CITIES) {
      message = `You can save up to ${MAX_CITIES} cities. Remove one to add another.`;
      return;
    }
    const saved = await controller.save((state) => (state.cities.some((saved) => saved.id === city.id) || state.cities.length >= MAX_CITIES
      ? null
      : { ...state, cities: [...state.cities, wireCity(city)] }));
    if (!saved) return;
    message = `Added ${city.name}.`;
    query = '';
    search('');
    searchInput?.focus();
  }

  function clearUndo() {
    clearTimeout(undoTimer);
    undo = null;
  }

  async function remove(city: WeatherCity, index: number) {
    const current = controller.state;
    clearUndo();
    undo = { city, index, wasDefault: current.defaultCityId === city.id, wasActive: current.activeCityId === city.id };
    undoTimer = setTimeout(clearUndo, UNDO_MS);
    message = '';
    const saved = await controller.save((state) => ({
      ...state,
      cities: state.cities.filter((saved) => saved.id !== city.id),
      defaultCityId: state.defaultCityId === city.id ? null : state.defaultCityId,
      activeCityId: state.activeCityId === city.id ? null : state.activeCityId
    }));
    if (!saved) {
      clearUndo();
      return;
    }
    await tick();
    sheet?.querySelector<HTMLElement>('[data-undo]')?.focus();
  }

  async function restore() {
    const offer = undo;
    if (!offer) return;
    clearUndo();
    await controller.save((state) => {
      if (state.cities.some((saved) => saved.id === offer.city.id) || state.cities.length >= MAX_CITIES) return null;
      const cities = [...state.cities];
      cities.splice(Math.min(offer.index, cities.length), 0, offer.city);
      return {
        ...state,
        cities,
        defaultCityId: offer.wasDefault && state.defaultCityId === null ? offer.city.id : state.defaultCityId,
        activeCityId: offer.wasActive && state.activeCityId === null ? offer.city.id : state.activeCityId
      };
    });
    await tick();
    const row = Array.from(sheet?.querySelectorAll<HTMLElement>('[data-city]') ?? []).find((element) => element.dataset.city === offer.city.id);
    (row?.querySelector<HTMLElement>('.weather-city-remove') ?? searchInput)?.focus();
  }

  function toggleDefault(city: WeatherCity) {
    void controller.save((state) => ({ ...state, defaultCityId: state.defaultCityId === city.id ? null : city.id }));
  }

  function move(city: WeatherCity, delta: -1 | 1) {
    void controller.save((state) => {
      const from = state.cities.findIndex((saved) => saved.id === city.id);
      const to = from + delta;
      if (from < 0 || to < 0 || to >= state.cities.length) return null;
      const cities = [...state.cities];
      [cities[from], cities[to]] = [cities[to], cities[from]];
      return { ...state, cities };
    });
  }

  function focusables(): HTMLElement[] {
    if (!sheet) return [];
    return Array.from(sheet.querySelectorAll<HTMLElement>('button:not(:disabled), input:not(:disabled), [tabindex]:not([tabindex="-1"])'))
      .filter((element) => element.tabIndex >= 0);
  }

  function handleKeydown(event: KeyboardEvent) {
    if (event.key === 'Escape') {
      event.preventDefault();
      event.stopPropagation();
      if (query) {
        query = '';
        search('');
        return;
      }
      onclose();
      return;
    }
    if (event.key === 'Tab') {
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
  }

  function handleSearchKey(event: KeyboardEvent) {
    if (event.key !== 'Enter') return;
    event.preventDefault();
    if (results[0]) void add(results[0]);
  }

  onMount(() => {
    void tick().then(() => searchInput?.focus());
    return () => {
      clearTimeout(searchTimer);
      clearTimeout(undoTimer);
      searchSeq += 1;
    };
  });
</script>

<div class="weather-sheet-scrim">
  <div class="weather-sheet" role="dialog" aria-modal="true" aria-label="Manage cities" tabindex="-1" bind:this={sheet} onkeydown={handleKeydown}>
    <div class="weather-sheet-head">
      <h3 class="weather-sheet-title">Cities</h3>
      <span class="weather-sheet-count">{weather.cities.length} of {MAX_CITIES} saved</span>
      <Button class="weather-sheet-done" variant="primary" size="sm" onclick={onclose}>Done</Button>
    </div>

    <SearchField
      class="weather-sheet-search"
      label="Search cities"
      placeholder="Type a city name"
      autocomplete="off"
      spellcheck="false"
      value={query}
      bind:element={searchInput}
      oninput={handleInput}
      onkeydown={handleSearchKey}
      onclear={() => { query = ''; search(''); }}
    />

    <p class="weather-sheet-message" role="status">{message}</p>

    {#if results.length}
      <ul class="weather-results" aria-label="Matching cities" aria-busy={searching || undefined}>
        {#each results as city (city.id)}
          <li>
            <button type="button" class="weather-result" aria-label={`Add ${cityLabel(city)}`} onclick={() => add(city)}>
              <span class="weather-result-name">{city.name}</span>
              <span class="weather-result-place">{[city.admin1, city.country].filter(Boolean).join(', ')}</span>
              <WeatherGlyph name="plus" size={14} />
            </button>
          </li>
        {/each}
      </ul>
    {:else if query.trim().length < 2}
      <p class="weather-sheet-hint">Type at least two letters. Each match shows its region and country.</p>
    {/if}

    <ol class="weather-saved" aria-label="Saved cities, in order">
      {#each rows as row (row.kind === 'city' ? row.city.id : `removed-${row.city.id}`)}
        {#if row.kind === 'city'}
          {@const city = row.city}
          {@const isDefault = weather.defaultCityId === city.id}
          <li class="weather-saved-row" data-testid="weather-saved-row" data-city={city.id}>
            <IconButton class={['weather-city-star', isDefault && 'is-default'].filter(Boolean).join(' ')} size="sm" label={`Set ${city.name} as default`} tooltip="" aria-pressed={isDefault} onclick={() => toggleDefault(city)}>
              <WeatherGlyph name={isDefault ? 'star' : 'star-outline'} size={14} />
            </IconButton>
            <span class="weather-saved-text">
              <span class="weather-saved-name">{city.name}</span>
              <span class="weather-saved-place">{[city.admin1, city.country].filter(Boolean).join(', ')}</span>
            </span>
            <IconButton size="sm" label={`Move ${city.name} up`} tooltip="" disabled={row.index === 0} onclick={() => move(city, -1)}>
              <WeatherGlyph name="up" size={14} />
            </IconButton>
            <IconButton size="sm" label={`Move ${city.name} down`} tooltip="" disabled={row.index === weather.cities.length - 1} onclick={() => move(city, 1)}>
              <WeatherGlyph name="down" size={14} />
            </IconButton>
            <IconButton class="weather-city-remove" size="sm" label={`Remove ${city.name}`} tooltip="" onclick={() => remove(city, row.index)}>
              <WeatherGlyph name="close" size={14} />
            </IconButton>
          </li>
        {:else}
          <li class="weather-removed-row">
            <span>Removed {row.city.name}</span>
            <Button size="sm" data-undo onclick={restore}>Undo</Button>
          </li>
        {/if}
      {/each}
    </ol>
    <p class="weather-sheet-fine">The star marks the city the panel opens on. Forecasts are fetched only for the cities you add.</p>
  </div>
</div>

<style>
  .weather-sheet-scrim {
    background: rgb(5 7 12 / 0.55);
    inset: 0;
    position: fixed;
    z-index: 20;
  }

  .weather-sheet {
    background: var(--island-sheet-bg, var(--js-surface-raised));
    border-top: 1px solid var(--js-stroke-soft);
    border-radius: var(--js-radius-lg) var(--js-radius-lg) 0 0;
    bottom: 0;
    box-shadow: var(--js-elevation-3), var(--js-inset-highlight);
    box-sizing: border-box;
    color: var(--js-fg);
    display: flex;
    flex-direction: column;
    gap: var(--js-space-2);
    left: 0;
    /* Capped in a large panel and centred under the pill. */
    margin-inline: auto;
    max-width: 480px;
    padding: var(--js-space-3) var(--js-space-4) var(--js-space-3);
    position: absolute;
    right: 0;
    top: var(--js-space-8);
    transform-origin: 50% 100%;
    animation: weather-sheet-in var(--js-duration-spring-enter) var(--js-ease-decelerate);
  }

  .weather-sheet:focus {
    outline: none;
  }

  /* Grows up from the panel's bottom edge: the sheet never leaves the panel, even in its first frame. */
  @keyframes weather-sheet-in {
    from {
      opacity: 0;
      transform: scale(0.97);
    }
  }

  .weather-sheet-head {
    align-items: center;
    display: flex;
    gap: var(--js-space-2);
  }

  .weather-sheet-title {
    color: var(--js-fg-strong);
    font: var(--js-type-body-strong);
    margin: 0;
  }

  .weather-sheet-count {
    color: var(--js-fg-subtle);
    font: var(--js-type-caption);
  }

  .weather-sheet-head :global(.weather-sheet-done) {
    margin-inline-start: auto;
  }

  .weather-sheet-message,
  .weather-sheet-hint,
  .weather-sheet-fine {
    color: var(--js-fg-muted);
    font: var(--js-type-caption);
    margin: 0;
  }

  .weather-sheet-message:empty {
    display: none;
  }

  .weather-sheet-fine {
    color: var(--js-fg-subtle);
    margin-top: auto;
  }

  .weather-results {
    background: var(--js-surface-sunken);
    border: 1px solid var(--js-stroke-soft);
    border-radius: var(--js-radius-md);
    display: grid;
    flex: 0 1 auto;
    gap: var(--js-space-0-5);
    list-style: none;
    margin: 0;
    max-height: 11rem;
    overflow: auto;
    padding: var(--js-space-1);
  }

  .weather-result {
    align-items: center;
    background: transparent;
    border: 0;
    border-radius: var(--js-radius-sm);
    color: var(--js-fg);
    cursor: pointer;
    display: grid;
    gap: 0 var(--js-space-2);
    grid-template-columns: minmax(0, 1fr) auto;
    min-height: var(--js-control-lg);
    padding: var(--js-space-1) var(--js-space-2);
    text-align: start;
    width: 100%;
  }

  .weather-result:hover {
    background: var(--js-fill-hover);
  }

  .weather-result :global(.weather-glyph) {
    color: var(--js-fg-accent);
    grid-column: 2;
    grid-row: 1 / 3;
  }

  .weather-result-name {
    color: var(--js-fg-strong);
    font: var(--js-type-body-strong);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .weather-result-place,
  .weather-saved-place {
    color: var(--js-fg-subtle);
    font: var(--js-type-caption);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .weather-saved {
    display: grid;
    flex: 1 1 auto;
    gap: var(--js-space-0-5);
    list-style: none;
    margin: 0;
    min-height: 0;
    overflow: auto;
    padding: 0;
    align-content: start;
  }

  .weather-saved-row,
  .weather-removed-row {
    align-items: center;
    border-radius: var(--js-radius-md);
    display: grid;
    gap: var(--js-space-0-5);
    min-height: var(--js-control-lg);
    padding: var(--js-space-0-5);
  }

  .weather-saved-row {
    grid-template-columns: auto minmax(0, 1fr) auto auto auto;
  }

  .weather-saved-row:hover,
  .weather-saved-row:focus-within {
    background: var(--js-fill-subtle);
  }

  .weather-saved-text {
    display: grid;
    min-width: 0;
    padding-inline: var(--js-space-1);
  }

  .weather-saved-name {
    color: var(--js-fg-strong);
    font: var(--js-type-body);
    font-weight: var(--js-weight-semibold);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .weather-saved-row :global(.weather-city-star) {
    color: var(--js-fg-subtle);
  }

  .weather-saved-row :global(.weather-city-star.is-default) {
    --island-glyph-sun: #ffd54f;
    color: #ffd54f;
  }

  .weather-removed-row {
    background: var(--js-fill-subtle);
    border: 1px dashed var(--js-stroke-soft);
    color: var(--js-fg-muted);
    font: var(--js-type-caption);
    grid-template-columns: minmax(0, 1fr) auto;
    padding-inline-start: var(--js-space-3);
  }

  @media (forced-colors: active) {
    .weather-sheet-scrim {
      background: Canvas;
    }

    .weather-sheet {
      border: 1px solid CanvasText;
    }
  }
</style>
